//! The vegetation images of the base map exported to OCAD, for mappers to
//! redraw the vegetation from: the open land, and the medium and low
//! vegetation densities.

use super::{
    vegetation_interior, NoDataHandling, RasterInterior, UndergrowthMode, VegetationRasters,
    HIGH_VEGETATION_CLEARING_RADIUS,
};
use crate::{
    config::Config,
    constants::VEGETATION_BLOCK_SIZE,
    error::{Result, ResultContext},
    geo::world_file::WorldFile,
    map::style::{GREEN_3, PURPLE, TRANSPARENT, YELLOW},
    tile::{BaseMapImage, Tile},
};
use image::{Rgba, RgbaImage};
use log::info;
use std::time::Instant;

/// The cells without LiDAR data in the high vegetation image: a half
/// transparent grey, which neither claims open land nor hides the slope image.
const NO_DATA_GREY: Rgba<u8> = Rgba([128, 128, 128, 128]);

/// The low vegetation density from which the low vegetation image is opaque,
/// as a multiple of the density of the undergrowth on the map.
const LOW_DENSITY_OPAQUE_FACTOR: f32 = 3.0;

/// Writes the high, medium and low vegetation images of the tile
/// (`high_vegetation.png`, `medium_vegetation.png` and
/// `low_vegetation.png`) and their world files, from `rasters`, the
/// vegetation densities of the buffered tile.
pub fn write_vegetation_images(
    tile: &Tile,
    rasters: &VegetationRasters,
    config: &Config,
) -> Result<()> {
    info!(
        "Tile {}. Rendering the vegetation images of the base map",
        tile
    );
    let start = Instant::now();

    let interior = vegetation_interior(tile, rasters)?;
    let images = vegetation_images(rasters, interior, config);
    let world_file = WorldFile {
        pixel_size: VEGETATION_BLOCK_SIZE,
        center_x: tile.min_x as f64 + VEGETATION_BLOCK_SIZE / 2.0,
        center_y: tile.max_y as f64 - VEGETATION_BLOCK_SIZE / 2.0,
    };
    let artifacts = tile.artifacts();
    let kinds = [
        BaseMapImage::HighVegetation,
        BaseMapImage::MediumVegetation,
        BaseMapImage::LowVegetation,
    ];
    for (image, kind) in images.iter().zip(kinds) {
        let png_path = artifacts.base_map_png(kind);
        image
            .save(&png_path)
            .context(format!("could not save `{}`", png_path.display()))?;
        let pgw_path = artifacts.base_map_pgw(kind);
        world_file
            .write(&pgw_path)
            .context(format!("could not create `{}`", pgw_path.display()))?;
    }

    info!(
        "Tile {}. Vegetation images of the base map rendered in {:.1?}",
        tile,
        start.elapsed()
    );
    Ok(())
}

/// The high, medium and low vegetation images of the `interior` cells of
/// `rasters`, a pixel per cell, transparent but:
/// - the open land yellow, where the map draws it, and the cells without
///   LiDAR data grey,
/// - the medium vegetation green, ever more opaque up to the density of the
///   darkest green of the map,
/// - the low vegetation purple, ever more opaque up to
///   [`LOW_DENSITY_OPAQUE_FACTOR`] times the density of the undergrowth.
fn vegetation_images(
    rasters: &VegetationRasters,
    interior: RasterInterior,
    config: &Config,
) -> [RgbaImage; 3] {
    let (width, height) = (interior.width, interior.height);

    // The high vegetation clears the open land around it, the cells without
    // data counting as dense, as on the map.
    let radius = HIGH_VEGETATION_CLEARING_RADIUS;
    let window = interior.expanded(radius);
    let high = rasters
        .densities(
            window,
            config,
            &UndergrowthMode::None,
            NoDataHandling::AsDense,
        )
        .high;
    let mut open = vec![true; width * height];
    for y in 0..window.height {
        for x in 0..window.width {
            let is_in_tile =
                (radius..radius + width).contains(&x) && (radius..radius + height).contains(&y);
            // Without data next to the tile, nothing is known to clear.
            if !high[y * window.width + x]
                || !(is_in_tile || rasters.has_data(window.x + x, window.y + y))
            {
                continue;
            }
            // The window cell is the interior cell `radius` cells north-west.
            let r = radius as isize;
            for dy in -r..=r {
                for dx in -r..=r {
                    let cleared_x = x as isize - r + dx;
                    let cleared_y = y as isize - r + dy;
                    if dx * dx + dy * dy <= r * r
                        && (0..width as isize).contains(&cleared_x)
                        && (0..height as isize).contains(&cleared_y)
                    {
                        open[cleared_y as usize * width + cleared_x as usize] = false;
                    }
                }
            }
        }
    }

    // The densities, the cells without data left out.
    let densities = rasters.densities(
        interior,
        config,
        &UndergrowthMode::Symbol406,
        NoDataHandling::Excluded,
    );
    let low = densities
        .low
        .expect("the 406 undergrowth mode blurs the low vegetation density");

    let image = |pixel: &dyn Fn(usize) -> Rgba<u8>| {
        RgbaImage::from_fn(width as u32, height as u32, |x, y| {
            pixel(y as usize * width + x as usize)
        })
    };
    let gradient = |color: Rgba<u8>, density: f32, opaque_density: f32| {
        let Rgba([red, green, blue, _]) = color;
        let opacity = (density / opaque_density).clamp(0.0, 1.0);
        Rgba([red, green, blue, (255.0 * opacity).round() as u8])
    };
    let low_opaque_density = LOW_DENSITY_OPAQUE_FACTOR * config.low_vegetation_density_threshold;
    [
        image(&|index| match (densities.valid[index], open[index]) {
            (false, _) => NO_DATA_GREY,
            (true, true) => YELLOW,
            (true, false) => TRANSPARENT,
        }),
        image(&|index| match densities.valid[index] {
            true => gradient(GREEN_3, densities.green[index], config.green_threshold_3),
            false => TRANSPARENT,
        }),
        image(&|index| match densities.valid[index] {
            true => gradient(PURPLE, low[index], low_opaque_density),
            false => TRANSPARENT,
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 20 x 20 cells of high, medium and low vegetation densities, with the
    /// 4 x 4 interior 8 cells from the north-west corner.
    fn rasters(
        high: Vec<u8>,
        medium: Vec<u8>,
        low: Vec<u8>,
    ) -> (VegetationRasters, RasterInterior) {
        let interior = RasterInterior {
            x: 8,
            y: 8,
            width: 4,
            height: 4,
        };
        (
            VegetationRasters::from_pixels(20, 20, high, medium, low),
            interior,
        )
    }

    #[test]
    fn draws_the_open_land_yellow_but_around_high_vegetation() {
        // High vegetation at the interior cell (1, 1) only: the minimum of
        // its 3 x 3 cells is dense.
        let mut high = vec![0; 400];
        for (x, y) in (8..11).flat_map(|x| (8..11).map(move |y| (x, y))) {
            high[y * 20 + x] = 5;
        }
        let (rasters, interior) = rasters(high, vec![0; 400], vec![0; 400]);

        let [high, _, _] = vegetation_images(&rasters, interior, &Config::default());

        // Cleared within 2 m.
        for (x, y) in [(1, 1), (0, 0), (3, 1), (1, 3), (2, 2)] {
            assert_eq!(*high.get_pixel(x, y), TRANSPARENT, "({x}, {y})");
        }
        for (x, y) in [(3, 2), (2, 3), (3, 3)] {
            assert_eq!(*high.get_pixel(x, y), YELLOW, "({x}, {y})");
        }
    }

    #[test]
    fn draws_the_vegetation_densities_ever_more_opaque() {
        let mut medium = vec![2; 400];
        // No data at the interior cell (3, 0).
        medium[8 * 20 + 11] = 255;
        let (rasters, interior) = rasters(vec![0; 400], medium, vec![2; 400]);

        let [high, medium, low] = vegetation_images(&rasters, interior, &Config::default());

        // A third of the darkest green density of 6, and two thirds of 3 times
        // the undergrowth density of 1.
        let Rgba([red, green, blue, _]) = GREEN_3;
        assert_eq!(*medium.get_pixel(0, 0), Rgba([red, green, blue, 85]));
        let Rgba([red, green, blue, _]) = PURPLE;
        assert_eq!(*low.get_pixel(0, 0), Rgba([red, green, blue, 170]));
        // Without data, grey with the open land and transparent with the
        // densities.
        assert_eq!(*high.get_pixel(3, 0), NO_DATA_GREY);
        assert_eq!(*high.get_pixel(2, 0), YELLOW);
        assert_eq!(*medium.get_pixel(3, 0), TRANSPARENT);
        assert_eq!(*low.get_pixel(3, 0), TRANSPARENT);
    }
}
