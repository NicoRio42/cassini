//! The contours extracted from the filled DEM of the buffered tile.

use crate::{
    constants::DEM_BLOCK_SIZE,
    contours::shapefile::write_contour_shapefile,
    error::{Result, ResultContext},
    raster::{
        grid::{Compression, Grid},
        marching_squares::{contour_lines, ContourLine},
    },
    tile::{ShapefileArtifact, Tile},
};
use log::info;
use std::{fs::create_dir_all, time::Instant};

/// The elevation interval between contours, in metres.
const CONTOUR_INTERVAL: f64 = 2.5;

/// The cell size of the DEM contours are extracted from, in metres.
const CONTOUR_DEM_RESOLUTION: f64 = 2.0;

/// How many DEM cells wide a cell of the contour DEM is.
const CONTOUR_DEM_FACTOR: usize = (CONTOUR_DEM_RESOLUTION / DEM_BLOCK_SIZE) as usize;
const _: () = assert!(
    CONTOUR_DEM_FACTOR as f64 * DEM_BLOCK_SIZE == CONTOUR_DEM_RESOLUTION,
    "the contour DEM resolution must be a multiple of the DEM resolution"
);

/// Writes the 2 m version of the filled DEM of the buffered tile
/// (`dem_2m_with_buffer.tif`) and the contours extracted from it
/// (`contours-raw/contours-raw.shp`), and returns the contours.
pub fn create_raw_contours(tile: &Tile, dem_with_buffer: &Grid<f32>) -> Result<Vec<ContourLine>> {
    info!("Tile {}. Generating contours shapefiles", tile);

    let start = Instant::now();

    let artifacts = tile.artifacts();
    let contours_raw_dir = artifacts.shapefile_dir(ShapefileArtifact::RawContours);
    create_dir_all(&contours_raw_dir).context(format!(
        "could not create contour directory `{}`",
        contours_raw_dir.display()
    ))?;
    let contours_raw_path = artifacts.shapefile(ShapefileArtifact::RawContours);
    let dem_2m_with_buffer_path = artifacts.dem_2m_with_buffer();

    let dem_2m_with_buffer = downsample_average(dem_with_buffer, CONTOUR_DEM_FACTOR);
    dem_2m_with_buffer.write_geotiff(&dem_2m_with_buffer_path, Compression::None)?;

    let contours = contour_lines(&dem_2m_with_buffer, CONTOUR_INTERVAL);
    write_contour_shapefile(&contours_raw_path, &contours)?;

    let duration = start.elapsed();

    info!(
        "Tile {}. Contours shapefiles generated in {:.1?}",
        tile, duration
    );

    Ok(contours)
}

/// `grid` with cells `factor` times larger, each the mean of the data cells of
/// its `factor` x `factor` block, or nodata if the block has none, as
/// `gdal_translate -tr … -r average` computes it.
///
/// As with GDAL, a size that is not a multiple of `factor` is rounded to the
/// nearest number of cells: a remainder of less than half a block is dropped,
/// and a last block partly outside the grid repeats its last row or column
/// in place of the missing cells.
pub(super) fn downsample_average(grid: &Grid<f32>, factor: usize) -> Grid<f32> {
    let downsampled_size = |size: usize| (size as f64 / factor as f64).round() as usize;
    let nodata = grid.nodata.unwrap_or(f32::NAN);
    let mut downsampled = Grid::new(
        grid.min_x,
        grid.max_y,
        grid.resolution * factor as f64,
        downsampled_size(grid.width),
        downsampled_size(grid.height),
        grid.nodata,
        nodata,
    );
    for row in 0..downsampled.height {
        for col in 0..downsampled.width {
            let mut sum = 0.0f64;
            let mut count = 0usize;
            for source_row in row * factor..(row + 1) * factor {
                for source_col in col * factor..(col + 1) * factor {
                    let value = grid.get(
                        source_col.min(grid.width - 1),
                        source_row.min(grid.height - 1),
                    );
                    if grid.has_data(value) {
                        sum += value as f64;
                        count += 1;
                    }
                }
            }
            if count > 0 {
                downsampled.set(col, row, (sum / count as f64) as f32);
            }
        }
    }
    downsampled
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
    fn averages_blocks_ignoring_nodata() {
        #[rustfmt::skip]
        let dem = grid(4, 2, vec![
            1.0, 2.0, -9999.0, -9999.0,
            3.0, -9999.0, -9999.0, -9999.0,
        ]);
        let downsampled = downsample_average(&dem, 2);
        assert_eq!((downsampled.width, downsampled.height), (2, 1));
        assert_eq!(downsampled.resolution, 1.0);
        assert_eq!((downsampled.min_x, downsampled.max_y), (1000.0, 2000.0));
        assert_eq!(downsampled.values, [2.0, -9999.0]);
    }

    /// A `width` x `height` DEM whose cell `i` is `1.25 * i`, or nodata every
    /// 7 cells.
    fn ramp(width: usize, height: usize) -> Grid<f32> {
        let values = (0..width * height)
            .map(|i| if i % 7 == 3 { -9999.0 } else { i as f32 * 1.25 })
            .collect();
        grid(width, height, values)
    }

    #[test]
    fn averages_partial_blocks_like_gdal() {
        // Expected values from `gdal_translate -tr 2 2 -r average` (GDAL 3.12)
        // on `ramp` written as a Float32 GeoTIFF of 0.5 m cells.
        let check = |width, height, size, expected: &[f32]| {
            let downsampled = downsample_average(&ramp(width, height), 4);
            assert_eq!((downsampled.width, downsampled.height), size);
            assert_eq!(downsampled.values, expected, "{width} x {height}");
        };
        // 1.25 blocks: the remainder is dropped.
        check(5, 5, (1, 1), &[10.961538]);
        // 2.25 x 1.5 blocks.
        check(9, 6, (2, 2), &[20.267857, 22.232143, 55.729168, 59.23077]);
        // 2.5 x 1.75 blocks: the last block of each row and column is partly
        // outside.
        #[rustfmt::skip]
        check(10, 7, (3, 2), &[21.153847, 25.625, 28.5, 67.666664, 72.21154, 77.21154]);
    }
}
