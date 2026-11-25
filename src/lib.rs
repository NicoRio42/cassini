//! Cassini generates topographic maps from LiDAR and vector data.
//!
//! The `cassini` binary only parses the command line and runs
//! [`cli::run`]. The other public modules are those the development tools in
//! `examples/` use.

pub mod cli;
pub mod error;
pub mod grid;
pub mod osm_import;
pub mod projection;
pub mod shapefile_output;

pub(crate) mod batch;
pub(crate) mod buffer;
pub(crate) mod canvas;
pub(crate) mod cliff_features;
pub(crate) mod cliffs;
pub(crate) mod coastlines;
pub(crate) mod config;
pub(crate) mod constants;
pub(crate) mod contour_shapefile;
pub(crate) mod contours;
pub(crate) mod dem;
pub(crate) mod download;
pub(crate) mod external_dem;
pub(crate) mod files;
pub(crate) mod fill_nodata;
pub(crate) mod helpers;
pub(crate) mod lidar;
pub(crate) mod map_features;
pub(crate) mod map_renderer;
pub(crate) mod marching_squares;
pub(crate) mod merge;
pub(crate) mod ocad_export;
pub(crate) mod ocad_merge;
pub(crate) mod ocd;
pub(crate) mod point_reader;
pub(crate) mod pullautin_contours_render;
pub(crate) mod pullautin_smooth_contours;
pub(crate) mod render;
pub(crate) mod render_transform;
pub(crate) mod tile;
pub(crate) mod ui;
pub(crate) mod update;
pub(crate) mod vectorization;
pub(crate) mod vectors;
pub(crate) mod vegetation;
pub(crate) mod vegetation_areas;
pub(crate) mod world_file;
