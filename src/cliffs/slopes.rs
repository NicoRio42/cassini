//! The slopes of the filled DEM of the buffered tile, which the cliffs are
//! drawn from, and the slope image of the base map exported to OCAD.

use crate::{
    error::{Result, ResultContext},
    geo::world_file::WorldFile,
    raster::grid::{Compression, Grid},
    tile::{BaseMapImage, Tile},
};
use image::{GrayImage, Luma};
use log::info;
use std::time::Instant;

/// The nodata value of `slopes.tif`, as `gdaldem slope` writes it.
const SLOPE_NODATA: f32 = -9999.0;

/// The slope from which the slope image is black, in degrees.
const SLOPE_IMAGE_MAX_DEGREES: f32 = 45.0;

/// Writes the slopes of the filled DEM of the buffered tile (`slopes.tif`).
pub fn create_slopes(tile: &Tile, dem_with_buffer: &Grid<f32>) -> Result<()> {
    info!("Tile {}. Generating slopes tif image", tile);

    let start = Instant::now();

    let slopes_path = tile.artifacts().slopes();

    slopes_in_degrees(dem_with_buffer).write_geotiff(&slopes_path, Compression::None)?;

    let duration = start.elapsed();

    info!(
        "Tile {}. Slopes tif image generated in {:.1?}",
        tile, duration
    );

    Ok(())
}

/// Writes the slope image of the tile (`slopes.png`) and its world file
/// (`slopes.pgw`), from `slopes`, the slopes of the buffered tile: a pixel
/// per cell, white on flat ground and darker on steeper ground, black from
/// 45°, and white where the slope is unknown.
pub fn write_slope_image(tile: &Tile, slopes: &Grid<f32>) -> Result<()> {
    let image = slope_image(tile, slopes);
    let png_path = tile.artifacts().base_map_png(BaseMapImage::Slopes);
    image
        .save(&png_path)
        .context(format!("could not save `{}`", png_path.display()))?;

    let world_file = WorldFile {
        pixel_size: slopes.resolution,
        center_x: tile.min_x as f64 + slopes.resolution / 2.0,
        center_y: tile.max_y as f64 - slopes.resolution / 2.0,
    };
    let pgw_path = tile.artifacts().base_map_pgw(BaseMapImage::Slopes);
    world_file
        .write(&pgw_path)
        .context(format!("could not create `{}`", pgw_path.display()))
}

/// The slope image of `tile`, cropped from `slopes`.
fn slope_image(tile: &Tile, slopes: &Grid<f32>) -> GrayImage {
    let cells = |meters: f64| (meters / slopes.resolution).round() as u32;
    let first_col = cells(tile.min_x as f64 - slopes.min_x);
    let first_row = cells(slopes.max_y - tile.max_y as f64);
    GrayImage::from_fn(
        cells((tile.max_x - tile.min_x) as f64),
        cells((tile.max_y - tile.min_y) as f64),
        |col, row| {
            let slope = slopes.get((first_col + col) as usize, (first_row + row) as usize);
            let steepness = if slopes.has_data(slope) {
                (slope / SLOPE_IMAGE_MAX_DEGREES).clamp(0.0, 1.0)
            } else {
                0.0
            };
            Luma([(255.0 * (1.0 - steepness)).round() as u8])
        },
    )
}

/// The slope of `dem` in degrees, with Horn's method, as `gdaldem slope`
/// computes it: the edge cells and the cells next to a nodata cell are
/// nodata.
fn slopes_in_degrees(dem: &Grid<f32>) -> Grid<f32> {
    let mut slopes = Grid::new(
        dem.min_x,
        dem.max_y,
        dem.resolution,
        dem.width,
        dem.height,
        Some(SLOPE_NODATA),
        SLOPE_NODATA,
    );
    let ew_scale = 1.0 / dem.resolution;
    let ns_scale = -1.0 / dem.resolution;
    for row in 1..dem.height.saturating_sub(1) {
        for col in 1..dem.width.saturating_sub(1) {
            // The 3 x 3 window, row-major from the north-west.
            let mut window = [0.0f32; 9];
            let mut has_nodata = false;
            for (index, value) in window.iter_mut().enumerate() {
                *value = dem.get(col + index % 3 - 1, row + index / 3 - 1);
                has_nodata |= !dem.has_data(*value);
            }
            if has_nodata {
                continue;
            }
            let [z0, z1, z2, z3, _, z5, z6, z7, z8] = window;
            // Summed as `f32`, as GDAL does for a `Float32` DEM.
            let dx = ((z0 + z3 + z3 + z6) - (z2 + z5 + z5 + z8)) as f64 * ew_scale;
            let dy = ((z6 + z7 + z7 + z8) - (z0 + z1 + z1 + z2)) as f64 * ns_scale;
            let slope = ((dx * dx + dy * dy).sqrt() / 8.0).atan().to_degrees();
            slopes.set(col, row, slope as f32);
        }
    }
    slopes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(width: usize, height: usize, values: Vec<f32>) -> Grid<f32> {
        Grid {
            min_x: 1000.0,
            max_y: 2000.0,
            resolution: 0.5,
            width,
            height,
            nodata: Some(-9999.0),
            values,
        }
    }

    #[test]
    fn computes_slopes_with_horn_method() {
        // A plane rising 1 m every 0.5 m to the east: 63.43°.
        let mut dem = grid(4, 3, (0..12).map(|i| (i % 4) as f32 * 1.0).collect());
        let slopes = slopes_in_degrees(&dem);
        let expected = 2.0f64.atan().to_degrees() as f32;
        #[rustfmt::skip]
        assert_eq!(slopes.values, [
            -9999.0, -9999.0, -9999.0, -9999.0,
            -9999.0, expected, expected, -9999.0,
            -9999.0, -9999.0, -9999.0, -9999.0,
        ]);

        dem.set(3, 0, -9999.0);
        let slopes = slopes_in_degrees(&dem);
        assert_eq!(slopes.get(2, 1), SLOPE_NODATA);
        assert_eq!(slopes.get(1, 1), expected);
    }

    #[test]
    fn draws_the_slopes_of_the_tile_darker_where_steeper() {
        let tile = Tile {
            lidar_dir_path: "lidar".into(),
            render_dir_path: "render".into(),
            min_x: 1001,
            min_y: 1997,
            max_x: 1002,
            max_y: 1999,
        };
        // The 2 x 4 cells of the tile, 2 cells from the north-west corner of
        // the 6 x 8 cells of the grid.
        let mut slopes = grid(6, 8, vec![90.0; 48]);
        let tile_slopes = [0.0, 9.0, 22.5, 45.0, 60.0, -9999.0, 30.0, 1.0];
        for (index, slope) in tile_slopes.into_iter().enumerate() {
            slopes.set(2 + index % 2, 2 + index / 2, slope);
        }

        let image = slope_image(&tile, &slopes);

        assert_eq!(image.dimensions(), (2, 4));
        assert_eq!(image.into_raw(), [255, 204, 128, 0, 0, 255, 85, 249]);
    }
}
