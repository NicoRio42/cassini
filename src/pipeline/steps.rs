//! The steps that the single tile commands run: `process`, `lidar` and
//! `render`.

use crate::{
    config::{get_config, Config},
    error::{CassiniError, Result, ResultContext},
    files::check_not_an_artifact,
    lidar::dem_with_buffer::create_dem_with_buffer,
    lidar::{
        generate_dem_and_vegetation_density_tiff_images_from_laz_file, read_tile_id, FilledDem,
    },
    map::features::Extent,
    net::overpass::download_osm_file_if_missing,
    ocad::export::{get_background_map, write_ocd_file},
    pipeline::options::{RenderOptions, VegetationLayers},
    pipeline::render::{render_step_files, render_tile_map},
    tile::{get_extent_from_lidar_dir_path, BaseMapImage, Tile, TileArtifacts},
};
use std::{fs::create_dir_all, path::PathBuf};

/// A LiDAR file to process into a map, with `process`.
pub struct ProcessRequest {
    pub laz_path: PathBuf,
    /// The DEM to use instead of computing it from the ground points.
    pub dem_path: Option<PathBuf>,
    pub vegetation_layers: VegetationLayers,
    pub output_dir: PathBuf,
    pub options: RenderOptions,
    pub config_path: Option<PathBuf>,
}

/// A LiDAR file to process into rasters, with `lidar`.
pub struct LidarRequest {
    pub laz_path: PathBuf,
    /// The DEM to use instead of computing it from the ground points.
    pub dem_path: Option<PathBuf>,
    pub vegetation_layers: VegetationLayers,
    pub output_dir: PathBuf,
    /// A configuration to check, although the LiDAR step uses none, so that
    /// the same options work for `lidar` and `render`.
    pub config_path: Option<PathBuf>,
}

/// The LiDAR output of a tile to render, with `render`.
pub struct RenderRequest {
    pub input_dir: PathBuf,
    pub output_dir: PathBuf,
    /// The LiDAR output of the neighbouring tiles.
    pub neighbors: Vec<PathBuf>,
    pub options: RenderOptions,
    pub config_path: Option<PathBuf>,
}

/// Processes a LiDAR file into a map, as a tile alone.
pub fn process_single_tile(request: &ProcessRequest) -> Result<()> {
    let ProcessRequest {
        laz_path,
        dem_path,
        vegetation_layers,
        output_dir,
        options,
        config_path,
    } = request;
    let config = get_config(config_path.as_deref())?;

    // The render step replaces its own output, which must not be an input.
    let render_files =
        render_step_files(&TileArtifacts::in_dir(output_dir, read_tile_id(laz_path)?));
    for input in [Some(laz_path), dem_path.as_ref()].into_iter().flatten() {
        check_not_an_artifact(input, &render_files)?;
    }
    let extent = generate_dem_and_vegetation_density_tiff_images_from_laz_file(
        laz_path,
        dem_path.as_deref(),
        output_dir,
        *vegetation_layers,
        FilledDem::Write,
    )?;
    let tile = Tile {
        lidar_dir_path: output_dir.clone(),
        render_dir_path: output_dir.clone(),
        min_x: extent.min_x,
        min_y: extent.min_y,
        max_x: extent.max_x,
        max_y: extent.max_y,
    };

    if options.needs_osm_file() {
        download_osm_file_if_missing(&tile)?;
    }

    render_and_export_tile(&tile, &[], options, &config)
}

/// Processes a LiDAR file into the rasters the render step reads.
pub fn process_single_tile_lidar_step(request: &LidarRequest) -> Result<()> {
    if let Some(config_path) = &request.config_path {
        get_config(Some(config_path))?;
    }

    generate_dem_and_vegetation_density_tiff_images_from_laz_file(
        &request.laz_path,
        request.dem_path.as_deref(),
        &request.output_dir,
        request.vegetation_layers,
        FilledDem::Skip,
    )
    .map(|_| ())
}

/// Renders the LiDAR output of a tile into a map.
pub fn process_single_tile_render_step(request: &RenderRequest) -> Result<()> {
    let RenderRequest {
        input_dir,
        output_dir,
        neighbors,
        options,
        config_path,
    } = request;
    for neighbor in neighbors {
        if !neighbor.exists() {
            return Err(CassiniError::InvalidInput {
                message: format!("neighbor directory `{}` does not exist", neighbor.display()),
            });
        }
    }

    let config = get_config(config_path.as_deref())?;
    create_dir_all(output_dir).context(format!(
        "could not create render output directory `{}`",
        output_dir.display()
    ))?;

    let (min_x, min_y, max_x, max_y) = get_extent_from_lidar_dir_path(input_dir)?;

    let tile = Tile {
        lidar_dir_path: input_dir.clone(),
        render_dir_path: output_dir.clone(),
        min_x,
        min_y,
        max_x,
        max_y,
    };

    if options.needs_osm_file() {
        download_osm_file_if_missing(&tile)?;
    }

    create_dem_with_buffer(&tile, neighbors)?;
    render_and_export_tile(&tile, neighbors, options, &config)
}

/// Renders a single tile from its `dem_with_buffer.tif`, and exports it to
/// `full-map.ocd` when requested, with its slope and vegetation images as
/// background maps for the base map.
fn render_and_export_tile(
    tile: &Tile,
    neighbor_tiles: &[PathBuf],
    options: &RenderOptions,
    config: &Config,
) -> Result<()> {
    let features = render_tile_map(tile, neighbor_tiles, options, config)?;

    match (&options.ocad, features) {
        (Some(ocad), Some(features)) => {
            let backgrounds = if ocad.base_map {
                let extent = Extent {
                    min_x: tile.min_x as f64,
                    min_y: tile.min_y as f64,
                    max_x: tile.max_x as f64,
                    max_y: tile.max_y as f64,
                };
                // OCAD draws the first one on top.
                BaseMapImage::ALL
                    .iter()
                    .rev()
                    .map(|image| {
                        get_background_map(&tile.artifacts().base_map_png(*image), &extent)
                    })
                    .collect::<Result<Vec<_>>>()?
            } else {
                vec![]
            };
            write_ocd_file(tile, &ocad.template, &backgrounds, &features)
        }
        _ => Ok(()),
    }
}
