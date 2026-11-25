//! The filled DEM of the buffered tile, `dem_with_buffer.tif`, from which the
//! vegetation heights, the contours and the cliffs are computed.

use crate::{
    error::{CassiniError, Result, TileId},
    map::style::DEM_BLOCK_SIZE,
    raster::fill_nodata::{fill_nodata, DEFAULT_MAX_SEARCH_DISTANCE},
    raster::grid::{Compression, Grid, GridExtent},
    raster::mosaic::{buffered_extent, mosaic_with_buffer},
    tile::Tile,
};
use log::info;
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

/// The name of the filled DEM of the buffered tile, in the tile's render
/// directory. The LiDAR stage of `process` and `batch` writes it, and the
/// `render` command from the neighbours it is given. The render step reads
/// it.
pub const DEM_WITH_BUFFER_FILE_NAME: &str = "dem_with_buffer.tif";

/// Writes the filled DEM of the buffered tile (`dem_with_buffer.tif`): the
/// `dem.tif` rasters of the tile and its neighbours, mosaicked and filled.
/// Returns it.
pub fn create_dem_with_buffer(tile: &Tile, neighbor_tiles: &[PathBuf]) -> Result<Grid<f32>> {
    info!("Tile {}. Generating dem with buffer", tile);

    let start = Instant::now();

    let mut dem_with_buffer =
        mosaic_with_buffer::<f32>(tile, neighbor_tiles, "dem", DEM_BLOCK_SIZE)?;
    fill_dem_with_buffer(&mut dem_with_buffer, &TileId::from(tile));
    write_dem_with_buffer(&tile.render_dir_path, &dem_with_buffer)?;

    let duration = start.elapsed();

    info!(
        "Tile {}. Dem with buffer generated in {:.1?}",
        tile, duration
    );

    Ok(dem_with_buffer)
}

/// Writes `dem_with_buffer`, the filled DEM of a buffered tile, to
/// `dem_with_buffer.tif` in `dir_path`.
pub fn write_dem_with_buffer(dir_path: &Path, dem_with_buffer: &Grid<f32>) -> Result<()> {
    dem_with_buffer.write_geotiff(&dir_path.join(DEM_WITH_BUFFER_FILE_NAME), Compression::None)
}

/// Fills the holes of the buffered DEM of `tile`.
pub fn fill_dem_with_buffer(dem_with_buffer: &mut Grid<f32>, tile: &TileId) {
    let fill_start = Instant::now();
    let (nodata_cells, tile_cells) = count_tile_nodata(dem_with_buffer, tile);
    fill_nodata(dem_with_buffer, DEFAULT_MAX_SEARCH_DISTANCE);
    info!(
        "Tile {}. Filled {} of the {} DEM cells of the tile without data, out of {}, in {:.1?}",
        tile,
        nodata_cells - count_tile_nodata(dem_with_buffer, tile).0,
        nodata_cells,
        tile_cells,
        fill_start.elapsed()
    );
}

/// Reads the `dem_with_buffer.tif` of the tile, failing unless it is on the
/// grid of the buffered tile.
pub fn read_dem_with_buffer(tile: &Tile) -> Result<Grid<f32>> {
    let path = existing_dem_with_buffer_path(tile)?;
    let dem = Grid::read_geotiff(&path)?;
    let extent = GridExtent {
        min_x: dem.min_x,
        max_y: dem.max_y,
        resolution: dem.resolution,
        width: dem.width,
        height: dem.height,
    };
    check_dem_with_buffer_extent(tile, &path, extent)?;
    Ok(dem)
}

/// Fails unless the tile has a `dem_with_buffer.tif` on the grid of the
/// buffered tile, reading its header only.
pub fn check_dem_with_buffer(tile: &Tile) -> Result<()> {
    let path = existing_dem_with_buffer_path(tile)?;
    check_dem_with_buffer_extent(tile, &path, GridExtent::read_geotiff(&path)?)
}

fn existing_dem_with_buffer_path(tile: &Tile) -> Result<PathBuf> {
    let path = tile.render_dir_path.join(DEM_WITH_BUFFER_FILE_NAME);
    if !path.exists() {
        return Err(CassiniError::InvalidArtifact {
            path,
            message: "the filled DEM of the buffered tile does not exist".to_owned(),
        });
    }
    Ok(path)
}

/// Fails unless `extent`, that of the `dem_with_buffer.tif` at `path`, is
/// the grid of the buffered tile.
fn check_dem_with_buffer_extent(tile: &Tile, path: &Path, extent: GridExtent) -> Result<()> {
    let expected = buffered_extent(&TileId::from(tile), DEM_BLOCK_SIZE);
    if extent != expected {
        return Err(CassiniError::InvalidArtifact {
            path: path.to_path_buf(),
            message: format!(
                "expected {} x {} cells of {} m from ({}, {}), found {} x {} cells of {} m from \
                 ({}, {}): it is not the filled DEM of tile {}",
                expected.width,
                expected.height,
                expected.resolution,
                expected.min_x,
                expected.max_y,
                extent.width,
                extent.height,
                extent.resolution,
                extent.min_x,
                extent.max_y,
                TileId::from(tile)
            ),
        });
    }
    Ok(())
}

/// The number of nodata cells of `grid` whose centre is in `tile`, and the
/// number of its cells there. The buffer is left out: on the edge of a batch,
/// it is mostly cells that no tile covers.
fn count_tile_nodata(grid: &Grid<f32>, tile: &TileId) -> (usize, usize) {
    let (mut nodata, mut cells) = (0, 0);
    for row in 0..grid.height {
        for col in 0..grid.width {
            let (x, y) = grid.cell_center(col, row);
            if (tile.min_x as f64..tile.max_x as f64).contains(&x)
                && (tile.min_y as f64..tile.max_y as f64).contains(&y)
            {
                cells += 1;
                if !grid.has_data(grid.get(col, row)) {
                    nodata += 1;
                }
            }
        }
    }
    (nodata, cells)
}
