//! Rasters: the grids and their GeoTIFF files, their mosaics with buffer,
//! the filling of their holes and their contour lines.

pub(crate) mod fill_nodata;
pub mod grid;
pub(crate) mod marching_squares;
pub(crate) mod mosaic;
