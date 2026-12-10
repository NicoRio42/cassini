//! The sizes of the grids the rasters of a tile are computed on.

/// The DEM cell size, in metres.
pub const DEM_BLOCK_SIZE: f64 = 0.5;
/// The vegetation density cell size, in metres.
pub const VEGETATION_BLOCK_SIZE: f64 = 1.0;
pub const BUFFER: usize = 200;
