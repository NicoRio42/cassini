//! The vegetation layer: the vegetation densities classified into ISOM
//! areas, drawn on the map and vectorized for OCAD.

pub(crate) mod areas;
pub(crate) mod base_map;

use crate::{
    config::Config,
    constants::{BUFFER, VEGETATION_BLOCK_SIZE},
    error::{CassiniError, Result},
    geo::transform::RenderTransform,
    map::style::{GREEN_1, GREEN_2, GREEN_3, TRANSPARENT, WHITE, YELLOW},
    raster::grid::{Grid, GridExtent},
    raster::mosaic::create_tif_with_buffer,
    tile::{Artifact, Tile},
};
use image::{imageops, RgbaImage};
use imageproc::{
    drawing::{draw_filled_ellipse_mut, draw_filled_rect_mut},
    rect::Rect,
};
use log::info;
use std::{f32::consts::E, path::PathBuf, time::Instant};

/// Blur radii, in 1 m cells, of the medium and low vegetation densities.
pub(crate) const MEDIUM_DENSITY_BLUR_RADIUS: usize = 2;
pub(crate) const LOW_DENSITY_BLUR_RADIUS: usize = 4;

/// The radius, in 1 m cells, of the clearing of open land around high
/// vegetation.
pub(crate) const HIGH_VEGETATION_CLEARING_RADIUS: usize = 2;

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndergrowthMode {
    None,
    Merge,
    #[value(name = "406")]
    Symbol406,
    #[value(name = "409")]
    Symbol409,
}

/// The buffered 1 m vegetation density rasters of a tile.
pub struct VegetationRasters {
    /// Where the cells of the three rasters are.
    extent: GridExtent,
    high: TifImage,
    medium: TifImage,
    low: TifImage,
}

/// Value of the vegetation raster cells without LiDAR data.
const NO_DATA: u8 = 255;

/// How the density blurs count the cells without LiDAR data.
#[derive(Clone, Copy)]
pub(crate) enum NoDataHandling {
    /// As their raw value, the largest one, so as dense vegetation.
    AsDense,
    /// Left out, with a normalized convolution: the blur of the values over
    /// the blur of the data mask.
    Excluded,
}

/// The vegetation densities of a window of the buffered rasters, row-major.
pub(crate) struct VegetationDensities {
    /// Whether each cell has LiDAR data in the three rasters.
    pub valid: Vec<bool>,
    /// Whether each cell is high vegetation, which clears open land around it.
    pub high: Vec<bool>,
    /// The blurred medium vegetation density, plus the low one in merge
    /// mode, compared to the green thresholds.
    pub green: Vec<f32>,
    /// The blurred low vegetation density, in 406 and 409 modes.
    pub low: Option<Vec<f32>>,
}

impl VegetationRasters {
    /// Rasters of `width` x `height` pixels, row-major from the north-west
    /// corner.
    #[cfg(test)]
    pub(crate) fn from_pixels(
        width: u32,
        height: u32,
        high: Vec<u8>,
        medium: Vec<u8>,
        low: Vec<u8>,
    ) -> Self {
        let image = |pixels: Vec<u8>| TifImage {
            pixels,
            width,
            height,
        };
        Self {
            extent: GridExtent {
                min_x: 0.0,
                max_y: f64::from(height),
                resolution: VEGETATION_BLOCK_SIZE,
                width: width as usize,
                height: height as usize,
            },
            high: image(high),
            medium: image(medium),
            low: image(low),
        }
    }

    /// Where the cells of `window` are.
    fn window_extent(&self, window: RasterInterior) -> GridExtent {
        let resolution = self.extent.resolution;
        GridExtent {
            min_x: self.extent.min_x + window.x as f64 * resolution,
            max_y: self.extent.max_y - window.y as f64 * resolution,
            resolution,
            width: window.width,
            height: window.height,
        }
    }

    /// Whether the cell at `x` and `y` has LiDAR data in the three rasters.
    fn has_data(&self, x: usize, y: usize) -> bool {
        let index = y * self.high.width as usize + x;
        [&self.high, &self.medium, &self.low]
            .iter()
            .all(|image| image.pixels[index] != NO_DATA)
    }

    /// Whether the high vegetation of the cell at `x` and `y` clears the open
    /// land around it, the tile being `interior`: within the tile, and next
    /// to it where there is data. Without data next to the tile, nothing is
    /// known to clear.
    pub(crate) fn clears_open_land(&self, interior: RasterInterior, x: usize, y: usize) -> bool {
        interior.contains(x, y) || self.has_data(x, y)
    }

    /// Whether each cell of `window` is high vegetation, which clears open
    /// land around it: the minimum of its 3 x 3 cells is above the yellow
    /// threshold, the cells without data counting as `no_data` says.
    pub(crate) fn high_vegetation(
        &self,
        window: RasterInterior,
        config: &Config,
        no_data: NoDataHandling,
    ) -> Vec<bool> {
        let raster_width = self.high.width as usize;
        window
            .cells()
            .map(|(x, y)| {
                (matches!(no_data, NoDataHandling::AsDense) || self.has_data(x, y))
                    // No data is the largest value, so the minimum ignores it
                    // next to cells with data
                    && minimum_3_by_3(&self.high.pixels, raster_width, x, y)
                        > config.yellow_threshold as u8
            })
            .collect()
    }

    /// Computes the densities the vegetation is classified from, for both the
    /// PNG renderer and the OCAD export.
    pub(crate) fn densities(
        &self,
        window: RasterInterior,
        config: &Config,
        undergrowth_mode: &UndergrowthMode,
        no_data: NoDataHandling,
    ) -> VegetationDensities {
        let raster_width = self.high.width as usize;
        let raster_valid: Vec<u8> = self
            .high
            .pixels
            .iter()
            .zip(&self.medium.pixels)
            .zip(&self.low.pixels)
            .map(|((high, medium), low)| {
                u8::from(*high != NO_DATA && *medium != NO_DATA && *low != NO_DATA)
            })
            .collect();

        let counted = |pixels: &[u8]| -> Vec<u8> {
            match no_data {
                NoDataHandling::AsDense => pixels.to_vec(),
                NoDataHandling::Excluded => pixels
                    .iter()
                    .zip(&raster_valid)
                    .map(|(pixel, valid)| pixel * valid)
                    .collect(),
            }
        };
        let medium = counted(&self.medium.pixels);
        let low = counted(&self.low.pixels);

        let blur = |pixels: &[u8], secondary: Option<&[u8]>, radius: usize| -> Vec<f32> {
            let kernel = gaussian_kernel(radius);
            let sums = separable_gaussian_filter(pixels, secondary, raster_width, window, &kernel);
            match no_data {
                NoDataHandling::AsDense => sums,
                NoDataHandling::Excluded => {
                    let weights = separable_gaussian_filter(
                        &raster_valid,
                        None,
                        raster_width,
                        window,
                        &kernel,
                    );
                    sums.iter()
                        .zip(weights)
                        .map(|(sum, weight)| if weight > 0.0 { sum / weight } else { 0.0 })
                        .collect()
                }
            }
        };

        let merge_low = matches!(undergrowth_mode, UndergrowthMode::Merge).then_some(&low[..]);
        let green = blur(&medium, merge_low, MEDIUM_DENSITY_BLUR_RADIUS);
        let low_density = matches!(
            undergrowth_mode,
            UndergrowthMode::Symbol406 | UndergrowthMode::Symbol409
        )
        .then(|| blur(&low, None, LOW_DENSITY_BLUR_RADIUS));

        let valid: Vec<bool> = window
            .cells()
            .map(|(x, y)| raster_valid[y * raster_width + x] != 0)
            .collect();

        VegetationDensities {
            valid,
            high: self.high_vegetation(window, config, no_data),
            green,
            low: low_density,
        }
    }
}

/// The vegetation layers of the map.
pub struct VegetationImages {
    /// The vegetation, opaque, with the undergrowth in the 406 undergrowth
    /// mode.
    pub vegetation: RgbaImage,
    /// The undergrowth, in the 409 undergrowth mode.
    pub undergrowth: Option<RgbaImage>,
}

impl VegetationRasters {
    /// Mosaics the vegetation densities of `tile` with those of its
    /// `neighbor_tiles` into the rasters of the buffered tile, and returns
    /// them.
    pub fn read(tile: &Tile, neighbor_tiles: &[PathBuf]) -> Result<Self> {
        let buffered = |artifact: Artifact| {
            create_tif_with_buffer::<u8>(tile, neighbor_tiles, artifact, VEGETATION_BLOCK_SIZE)
        };
        let high = buffered(Artifact::HighVegetation)?;
        Ok(VegetationRasters {
            extent: high.extent(),
            high: high.into(),
            medium: buffered(Artifact::MediumVegetation)?.into(),
            low: buffered(Artifact::LowVegetation)?.into(),
        })
    }
}

/// Draws the vegetation layers of the map from `rasters`.
pub fn render_vegetation(
    tile: &Tile,
    rasters: &VegetationRasters,
    transform: &RenderTransform,
    config: &Config,
    undergrowth_mode: &UndergrowthMode,
) -> Result<VegetationImages> {
    info!("Tile {}. Rendering vegetation", tile);

    let start = Instant::now();

    let pixels_per_metre = transform.grid().pixels_per_metre();
    // The radius of the clearing of open land around high vegetation.
    let high_radius =
        (HIGH_VEGETATION_CLEARING_RADIUS as f64 * VEGETATION_BLOCK_SIZE * pixels_per_metre).ceil()
            as i32;

    let (image_width, image_height) = (transform.width(), transform.height());
    let mut base_vegetation_img = RgbaImage::from_pixel(image_width, image_height, YELLOW);
    let mut green_vegetation_img = RgbaImage::from_pixel(image_width, image_height, TRANSPARENT);
    let mut undergrowth_vegetation_img =
        RgbaImage::from_pixel(image_width, image_height, TRANSPARENT);

    let interior = vegetation_interior(tile, rasters)?;
    // The clearings around the high vegetation of the cells next to the tile
    // reach into the image, for the open land across tile edges to be whole
    // in the merged map. The blurs need cells beyond the margin.
    let margin =
        (((f64::from(high_radius) + 1.0) / pixels_per_metre / VEGETATION_BLOCK_SIZE).ceil()
            as usize)
            .min(BUFFER - LOW_DENSITY_BLUR_RADIUS.max(MEDIUM_DENSITY_BLUR_RADIUS) - 1);
    let window = interior.expanded(margin);
    let classification = classify_vegetation(rasters, window, config, undergrowth_mode);
    let window_extent = rasters.window_extent(window);

    // The cells cover each pixel of the image once, so the drawing order does
    // not matter.
    for y in 0..classification.height {
        for x in 0..classification.width {
            let index = y * classification.width + x;

            if classification.high[index] != 0
                && rasters.clears_open_land(interior, window.x + x, window.y + y)
            {
                draw_filled_ellipse_mut(
                    &mut base_vegetation_img,
                    transform.cell_center_pixel(&window_extent, x, y),
                    high_radius,
                    high_radius,
                    WHITE,
                );
            }

            let cell = transform.cell_rect(&window_extent, x, y);
            if cell.is_empty() {
                continue;
            }
            let cell = Rect::at(cell.left as i32, cell.top as i32)
                .of_size(cell.width() as u32, cell.height() as u32);

            if classification.undergrowth[index] != 0 {
                let color = match undergrowth_mode {
                    UndergrowthMode::Symbol406 => GREEN_1,
                    UndergrowthMode::Symbol409 => GREEN_3,
                    UndergrowthMode::None | UndergrowthMode::Merge => unreachable!(),
                };
                draw_filled_rect_mut(&mut undergrowth_vegetation_img, cell, color);
            }

            let color = match classification.green[index] {
                1 => GREEN_1,
                2 => GREEN_2,
                3 => GREEN_3,
                _ => continue,
            };
            draw_filled_rect_mut(&mut green_vegetation_img, cell, color);
        }
    }

    let undergrowth = match undergrowth_mode {
        UndergrowthMode::Symbol406 => {
            imageops::overlay(&mut base_vegetation_img, &undergrowth_vegetation_img, 0, 0);
            None
        }
        UndergrowthMode::Symbol409 => Some(undergrowth_vegetation_img),
        UndergrowthMode::None | UndergrowthMode::Merge => None,
    };

    imageops::overlay(&mut base_vegetation_img, &green_vegetation_img, 0, 0);

    let duration = start.elapsed();

    info!("Tile {}. Vegetation rendered in {:.1?}", tile, duration);

    Ok(VegetationImages {
        vegetation: base_vegetation_img,
        undergrowth,
    })
}

#[derive(Clone, Copy)]
pub(crate) struct RasterInterior {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

impl RasterInterior {
    /// The window extending this one by `margin` cells on each side, which
    /// must be at most `x` and `y`.
    pub(crate) fn expanded(self, margin: usize) -> Self {
        Self {
            x: self.x - margin,
            y: self.y - margin,
            width: self.width + 2 * margin,
            height: self.height + 2 * margin,
        }
    }

    /// Whether the raster cell at `x` and `y` is in the window.
    fn contains(self, x: usize, y: usize) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }

    /// The raster coordinates of the cells of the window, row by row.
    fn cells(self) -> impl Iterator<Item = (usize, usize)> + Clone {
        (0..self.height).flat_map(move |y| (0..self.width).map(move |x| (self.x + x, self.y + y)))
    }
}

struct VegetationClassification {
    width: usize,
    height: usize,
    high: Vec<u8>,
    green: Vec<u8>,
    undergrowth: Vec<u8>,
}

pub(crate) fn vegetation_interior(
    tile: &Tile,
    rasters: &VegetationRasters,
) -> Result<RasterInterior> {
    let images = [&rasters.high, &rasters.medium, &rasters.low];
    let width = tile
        .max_x
        .checked_sub(tile.min_x)
        .and_then(|width| usize::try_from(width).ok())
        .ok_or_else(|| CassiniError::InvalidArtifact {
            path: tile.render_dir_path.clone(),
            message: "tile width must be non-negative and addressable".to_owned(),
        })?;
    let height = tile
        .max_y
        .checked_sub(tile.min_y)
        .and_then(|height| usize::try_from(height).ok())
        .ok_or_else(|| CassiniError::InvalidArtifact {
            path: tile.render_dir_path.clone(),
            message: "tile height must be non-negative and addressable".to_owned(),
        })?;
    let required_width = BUFFER
        .checked_mul(2)
        .and_then(|buffer| width.checked_add(buffer))
        .ok_or_else(|| CassiniError::InvalidArtifact {
            path: tile.render_dir_path.clone(),
            message: "buffered vegetation width overflows addressable memory".to_owned(),
        })?;
    let required_height = BUFFER
        .checked_mul(2)
        .and_then(|buffer| height.checked_add(buffer))
        .ok_or_else(|| CassiniError::InvalidArtifact {
            path: tile.render_dir_path.clone(),
            message: "buffered vegetation height overflows addressable memory".to_owned(),
        })?;

    let dimensions = (images[0].width, images[0].height);
    if images
        .iter()
        .any(|image| (image.width, image.height) != dimensions)
    {
        return Err(CassiniError::InvalidArtifact {
            path: tile.render_dir_path.clone(),
            message: "buffered vegetation rasters must have identical dimensions".to_owned(),
        });
    }
    if (dimensions.0 as usize) < required_width || (dimensions.1 as usize) < required_height {
        return Err(CassiniError::InvalidArtifact {
            path: tile.render_dir_path.clone(),
            message: format!(
                "buffered vegetation rasters are {}x{} but at least {required_width}x{required_height} pixels are required",
                dimensions.0, dimensions.1
            ),
        });
    }

    Ok(RasterInterior {
        x: BUFFER,
        y: BUFFER,
        width,
        height,
    })
}

fn classify_vegetation(
    rasters: &VegetationRasters,
    interior: RasterInterior,
    config: &Config,
    undergrowth_mode: &UndergrowthMode,
) -> VegetationClassification {
    let densities = rasters.densities(interior, config, undergrowth_mode, NoDataHandling::AsDense);

    VegetationClassification {
        width: interior.width,
        height: interior.height,
        high: densities.high.iter().map(|high| u8::from(*high)).collect(),
        green: densities
            .green
            .iter()
            .map(|density| {
                if *density > config.green_threshold_3 {
                    3
                } else if *density > config.green_threshold_2 {
                    2
                } else if *density > config.green_threshold_1 {
                    1
                } else {
                    0
                }
            })
            .collect(),
        undergrowth: match &densities.low {
            Some(low) => low
                .iter()
                .map(|density| u8::from(*density > config.low_vegetation_density_threshold))
                .collect(),
            None => vec![0; interior.width * interior.height],
        },
    }
}

#[inline]
fn minimum_3_by_3(pixels: &[u8], width: usize, x: usize, y: usize) -> u8 {
    let mut minimum = u8::MAX;
    for row in (y - 1)..=(y + 1) {
        for &pixel in &pixels[(row * width + x - 1)..=(row * width + x + 1)] {
            minimum = minimum.min(pixel);
        }
    }
    minimum
}

fn gaussian_kernel(radius: usize) -> Vec<f32> {
    let size = 2 * radius + 1;
    let sigma = radius as f32 / 2.0_f32; // avoid sigma = 0
    let two_sigma_sq = 2.0 * sigma * sigma;
    let mut kernel = Vec::with_capacity(size);
    let mut sum = 0.0;
    let center = radius as isize;

    for x in 0..size {
        let dx = x as isize - center;
        let value = E.powf(-((dx * dx) as f32) / two_sigma_sq);
        kernel.push(value);
        sum += value;
    }
    for value in &mut kernel {
        *value /= sum;
    }

    kernel
}

fn separable_gaussian_filter(
    primary: &[u8],
    secondary: Option<&[u8]>,
    input_width: usize,
    interior: RasterInterior,
    kernel: &[f32],
) -> Vec<f32> {
    debug_assert!(kernel.len() > 1 && kernel.len() % 2 == 1);
    debug_assert!(secondary.is_none_or(|pixels| pixels.len() == primary.len()));
    let radius = kernel.len() / 2;
    let intermediate_height = interior.height + 2 * radius;
    let mut horizontal = vec![0.0f32; interior.width * intermediate_height];

    for intermediate_y in 0..intermediate_height {
        let source_y = interior.y + intermediate_y - radius;
        let source_row = source_y * input_width;
        let target_row = intermediate_y * interior.width;
        for output_x in 0..interior.width {
            let source_x = interior.x + output_x;
            let mut sum = 0.0f32;
            for (kernel_x, &weight) in kernel.iter().enumerate() {
                let source_index = source_row + source_x + kernel_x - radius;
                let value = match secondary {
                    Some(secondary) => {
                        primary[source_index] as u16 + secondary[source_index] as u16
                    }
                    None => primary[source_index] as u16,
                };
                sum += value as f32 * weight;
            }
            horizontal[target_row + output_x] = sum;
        }
    }

    let mut output = vec![0.0f32; interior.width * interior.height];
    for output_y in 0..interior.height {
        let output_row = output_y * interior.width;
        for output_x in 0..interior.width {
            let mut sum = 0.0f32;
            for (kernel_y, &weight) in kernel.iter().enumerate() {
                sum += horizontal[(output_y + kernel_y) * interior.width + output_x] * weight;
            }
            output[output_row + output_x] = sum;
        }
    }
    output
}

struct TifImage {
    pixels: Vec<u8>,
    width: u32,
    height: u32,
}

impl From<Grid<u8>> for TifImage {
    /// The grid's size must fit in `u32`, as for any grid written to a TIFF
    /// file.
    fn from(grid: Grid<u8>) -> Self {
        Self {
            width: grid.width as u32,
            height: grid.height as u32,
            pixels: grid.values,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{hint::black_box, time::Instant};

    fn synthetic_image(width: usize, height: usize, seed: u32) -> TifImage {
        let mut state = seed;
        let pixels = (0..width * height)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 24) as u8
            })
            .collect();
        TifImage {
            pixels,
            width: width as u32,
            height: height as u32,
        }
    }

    fn legacy_kernel(radius: usize) -> Vec<Vec<f32>> {
        let size = 2 * radius + 1;
        let sigma = radius as f32 / 2.0;
        let two_sigma_sq = 2.0 * sigma * sigma;
        let center = radius as isize;
        let mut kernel = vec![vec![0.0; size]; size];
        let mut sum = 0.0;
        for (y, row) in kernel.iter_mut().enumerate() {
            for (x, value) in row.iter_mut().enumerate() {
                let dx = x as isize - center;
                let dy = y as isize - center;
                *value = E.powf(-((dx * dx + dy * dy) as f32) / two_sigma_sq);
                sum += *value;
            }
        }
        for row in &mut kernel {
            for value in row {
                *value /= sum;
            }
        }
        kernel
    }

    fn legacy_filter(image: &TifImage, interior: RasterInterior, radius: usize) -> Vec<f32> {
        let kernel = legacy_kernel(radius);
        let input_width = image.width as usize;
        let input_height = image.height as usize;
        let mut output = vec![0.0; interior.width * interior.height];
        for output_x in 0..interior.width {
            for output_y in 0..interior.height {
                let source_x = interior.x + output_x;
                let source_y = interior.y + output_y;
                let mut weighted_sum = 0.0;
                let mut weight_total = 0.0;
                for (kernel_y, row) in kernel.iter().enumerate() {
                    for (kernel_x, &weight) in row.iter().enumerate() {
                        let x = source_x as isize + kernel_x as isize - radius as isize;
                        let y = source_y as isize + kernel_y as isize - radius as isize;
                        if x < 0 || y < 0 || x >= input_width as isize || y >= input_height as isize
                        {
                            continue;
                        }
                        weighted_sum +=
                            image.pixels[y as usize * input_width + x as usize] as f32 * weight;
                        weight_total += weight;
                    }
                }
                output[output_y * interior.width + output_x] = weighted_sum / weight_total;
            }
        }
        output
    }

    fn legacy_minimum(image: &TifImage, x: usize, y: usize) -> u8 {
        let mut minimum = u8::MAX;
        let width = image.width as usize;
        let height = image.height as usize;
        for matrix_y in 0..5 {
            for matrix_x in 0..5 {
                if x + matrix_x < 2
                    || y + matrix_y < 2
                    || matrix_y == 0
                    || matrix_x == 0
                    || matrix_y == 4
                    || matrix_x == 4
                {
                    continue;
                }
                let sample_x = x + matrix_x - 2;
                let sample_y = y + matrix_y - 2;
                if sample_x < width && sample_y < height {
                    minimum = minimum.min(image.pixels[sample_y * width + sample_x]);
                }
            }
        }
        minimum
    }

    fn legacy_classify(
        high: &TifImage,
        medium: &TifImage,
        low: &TifImage,
        interior: RasterInterior,
        config: &Config,
        undergrowth_mode: &UndergrowthMode,
    ) -> VegetationClassification {
        let mut medium_density = legacy_filter(medium, interior, 2);
        if matches!(undergrowth_mode, UndergrowthMode::Merge) {
            let low_medium_density = legacy_filter(low, interior, 2);
            for (medium, low) in medium_density.iter_mut().zip(low_medium_density) {
                *medium += low;
            }
        }
        let low_density = matches!(
            undergrowth_mode,
            UndergrowthMode::Symbol406 | UndergrowthMode::Symbol409
        )
        .then(|| legacy_filter(low, interior, 4));
        let output_len = interior.width * interior.height;
        let mut result = VegetationClassification {
            width: interior.width,
            height: interior.height,
            high: vec![0; output_len],
            green: vec![0; output_len],
            undergrowth: vec![0; output_len],
        };
        for output_x in 0..interior.width {
            for output_y in 0..interior.height {
                let source_x = interior.x + output_x;
                let source_y = interior.y + output_y;
                let output_index = output_y * interior.width + output_x;
                result.high[output_index] = u8::from(
                    legacy_minimum(high, source_x, source_y) > config.yellow_threshold as u8,
                );
                let density = medium_density[output_index];
                result.green[output_index] = if density > config.green_threshold_3 {
                    3
                } else if density > config.green_threshold_2 {
                    2
                } else if density > config.green_threshold_1 {
                    1
                } else {
                    0
                };
                if let Some(low_density) = &low_density {
                    result.undergrowth[output_index] = u8::from(
                        low_density[output_index] > config.low_vegetation_density_threshold,
                    );
                }
            }
        }
        result
    }

    fn assert_same_classification(
        actual: &VegetationClassification,
        expected: &VegetationClassification,
    ) {
        assert_eq!(actual.high, expected.high);
        assert_eq!(actual.green, expected.green);
        assert_eq!(actual.undergrowth, expected.undergrowth);
    }

    #[test]
    fn separable_filter_stays_within_float_tolerance_of_legacy_filter() {
        let width = 40;
        let height = 38;
        let primary = synthetic_image(width, height, 1);
        let secondary = synthetic_image(width, height, 2);
        let interior = RasterInterior {
            x: 6,
            y: 6,
            width: 27,
            height: 25,
        };

        for (radius, second) in [(2, None), (2, Some(&secondary)), (4, None)] {
            let optimized = separable_gaussian_filter(
                &primary.pixels,
                second.map(|image| &image.pixels[..]),
                width,
                interior,
                &gaussian_kernel(radius),
            );
            let mut legacy = legacy_filter(&primary, interior, radius);
            if let Some(second) = second {
                let legacy_second = legacy_filter(second, interior, radius);
                for (primary, secondary) in legacy.iter_mut().zip(legacy_second) {
                    *primary += secondary;
                }
            }
            let max_difference = optimized
                .iter()
                .zip(legacy.iter())
                .map(|(optimized, legacy)| (optimized - legacy).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_difference < 0.0002,
                "maximum filter difference was {max_difference}"
            );
        }
    }

    #[test]
    fn classification_has_strict_threshold_boundaries() {
        let width = 15;
        let height = 15;
        let interior = RasterInterior {
            x: 5,
            y: 5,
            width: 5,
            height: 5,
        };
        let config = Config::default();
        // Covers every class with the default thresholds, of each mode
        for value in 0..=7 {
            let image = || vec![value; width * height];
            let rasters = VegetationRasters::from_pixels(
                width as u32,
                height as u32,
                image(),
                image(),
                image(),
            );
            for mode in [
                UndergrowthMode::None,
                UndergrowthMode::Merge,
                UndergrowthMode::Symbol406,
                UndergrowthMode::Symbol409,
            ] {
                let optimized = classify_vegetation(&rasters, interior, &config, &mode);
                let expected_high = u8::from(value as f32 > config.yellow_threshold);
                let density = if matches!(mode, UndergrowthMode::Merge) {
                    value * 2
                } else {
                    value
                } as f32;
                let expected_green = if density > config.green_threshold_3 {
                    3
                } else if density > config.green_threshold_2 {
                    2
                } else if density > config.green_threshold_1 {
                    1
                } else {
                    0
                };
                let expected_undergrowth = u8::from(
                    matches!(
                        mode,
                        UndergrowthMode::Symbol406 | UndergrowthMode::Symbol409
                    ) && value as f32 > config.low_vegetation_density_threshold,
                );
                assert!(optimized.high.iter().all(|&class| class == expected_high));
                assert!(
                    optimized.green.iter().all(|&class| class == expected_green),
                    "unexpected green class for value={value}, mode={mode:?}"
                );
                assert!(
                    optimized
                        .undergrowth
                        .iter()
                        .all(|&class| class == expected_undergrowth),
                    "unexpected undergrowth class for value={value}, mode={mode:?}"
                );
            }
        }
    }

    fn benchmark_strategy(
        optimized: bool,
        rasters: &VegetationRasters,
        interior: RasterInterior,
        config: &Config,
        mode: &UndergrowthMode,
    ) -> (f64, VegetationClassification) {
        let started = Instant::now();
        let result = if optimized {
            classify_vegetation(rasters, interior, config, mode)
        } else {
            legacy_classify(
                &rasters.high,
                &rasters.medium,
                &rasters.low,
                interior,
                config,
                mode,
            )
        };
        let elapsed = started.elapsed().as_secs_f64();
        black_box(&result);
        (elapsed, result)
    }

    #[test]
    #[ignore = "performance benchmark; run explicitly with --ignored"]
    fn benchmark_vegetation_classification() {
        let size = std::env::var("CASSINI_VEGETATION_BENCHMARK_SIZE")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(1_000);
        let repetitions = std::env::var("CASSINI_BENCHMARK_REPETITIONS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(5);
        let input_size = size + 2 * BUFFER;
        let rasters = VegetationRasters::from_pixels(
            input_size as u32,
            input_size as u32,
            synthetic_image(input_size, input_size, 11).pixels,
            synthetic_image(input_size, input_size, 22).pixels,
            synthetic_image(input_size, input_size, 33).pixels,
        );
        let interior = RasterInterior {
            x: BUFFER,
            y: BUFFER,
            width: size,
            height: size,
        };
        let config = Config::default();

        for mode in [UndergrowthMode::Merge, UndergrowthMode::Symbol409] {
            let mut legacy_timings = Vec::with_capacity(repetitions);
            let mut optimized_timings = Vec::with_capacity(repetitions);
            for repetition in 0..repetitions {
                let mut expected = None;
                for optimized in [repetition % 2 != 0, repetition % 2 == 0] {
                    let (elapsed, result) =
                        benchmark_strategy(optimized, &rasters, interior, &config, &mode);
                    if let Some(expected) = &expected {
                        assert_same_classification(&result, expected);
                    } else {
                        expected = Some(result);
                    }
                    if optimized {
                        optimized_timings.push(elapsed);
                    } else {
                        legacy_timings.push(elapsed);
                    }
                }
            }

            let legacy_mean = legacy_timings.iter().sum::<f64>() / repetitions as f64;
            let optimized_mean = optimized_timings.iter().sum::<f64>() / repetitions as f64;
            let improvement = 100.0 * (legacy_mean - optimized_mean) / legacy_mean;
            println!(
                "vegetation benchmark: mode={mode:?}, cells={}, repetitions={repetitions}, legacy_mean={legacy_mean:.6}s, optimized_mean={optimized_mean:.6}s, improvement={improvement:.2}%",
                size * size
            );
        }
    }
}
