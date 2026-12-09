//! Cassini generates topographic maps from LiDAR and vector data.
//!
//! The `cassini` binary only parses the command line and runs
//! [`cli::run`]. The other public modules are those the development tools in
//! `examples/` use.
//!
//! The modules depend on each other in one direction, checked by the tests
//! of `dependency_rules.rs`: the foundation (`error`, `config`, `tile`,
//! `constants`, `files`, `geo`, `raster`, `formats`, `net`), the LiDAR stage
//! (`lidar`), the map symbols (`map::features`, `map::style`, `map::trace`),
//! the layers (`contours`, `cliffs`, `vegetation`, `vectors`), the outputs
//! (`map::renderer`, `map::canvas`, `ocad`), the `pipeline`, and the
//! applications (`cli`, `ui`, `update`).

pub mod cli;
pub mod error;
pub mod formats;
pub mod geo;
pub mod raster;

pub(crate) mod cliffs;
pub(crate) mod config;
pub(crate) mod constants;
pub(crate) mod contours;
pub(crate) mod files;
pub(crate) mod lidar;
pub(crate) mod map;
pub(crate) mod net;
pub(crate) mod ocad;
pub(crate) mod pipeline;
pub(crate) mod tile;
pub(crate) mod ui;
pub(crate) mod update;
pub(crate) mod vectors;
pub(crate) mod vegetation;

#[cfg(test)]
mod dependency_rules;
