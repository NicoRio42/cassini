//! The steps that the commands run.

use crate::{
    config::{get_config, Config},
    error::{Result, ResultContext},
    files::check_not_an_artifact,
    lidar::dem_with_buffer::create_dem_with_buffer,
    lidar::{generate_dem_and_vegetation_density_tiff_images_from_laz_file, VegetationLayers},
    net::overpass::download_osm_file,
    ocad::export::{check_template, write_ocd_file},
    ocad::ocd::OcdTemplate,
    pipeline::batch::batch,
    pipeline::render::{render_tile_map, OcadOptions, RenderOptions, RENDER_STEP_FILES},
    tile::{get_extent_from_lidar_dir_path, Tile},
};
use std::{
    fs::create_dir_all,
    path::{Path, PathBuf},
    sync::Arc,
};

pub fn process_single_tile(
    file_path: &Path,
    dem_path: Option<&Path>,
    vegetation_layers: VegetationLayers,
    output_dir_path: &Path,
    options: RenderOptions,
) -> Result<()> {
    let config = get_config(None)?;

    // The render step replaces its own output, which must not be an input.
    for input in [Some(file_path), dem_path].into_iter().flatten() {
        check_not_an_artifact(input, output_dir_path, &RENDER_STEP_FILES)?;
    }
    let extent = generate_dem_and_vegetation_density_tiff_images_from_laz_file(
        file_path,
        dem_path,
        output_dir_path,
        vegetation_layers,
        true,
    )?;
    let tile = Tile {
        lidar_dir_path: output_dir_path.to_path_buf(),
        render_dir_path: output_dir_path.to_path_buf(),
        min_x: extent.min_x,
        min_y: extent.min_y,
        max_x: extent.max_x,
        max_y: extent.max_y,
    };

    if options.shapefiles_dir.is_none() && !options.skip_vector {
        download_osm_file_if_needed(&tile)?;
    }

    render_and_export_tile(tile, vec![], &options, &config)
}

pub fn process_single_tile_lidar_step(
    file_path: &Path,
    dem_path: Option<&Path>,
    vegetation_layers: VegetationLayers,
    output_dir_path: &Path,
    config_path: Option<&Path>,
) -> Result<()> {
    if config_path.is_some() {
        get_config(config_path)?;
    }

    generate_dem_and_vegetation_density_tiff_images_from_laz_file(
        file_path,
        dem_path,
        output_dir_path,
        vegetation_layers,
        false,
    )
    .map(|_| ())
}

pub fn process_single_tile_render_step(
    input_dir_path: &Path,
    output_dir_path: &Path,
    neighbor_tiles: Vec<PathBuf>,
    options: RenderOptions,
    config_path: Option<&Path>,
) -> Result<()> {
    let config = get_config(config_path)?;
    create_dir_all(output_dir_path).context(format!(
        "could not create render output directory `{}`",
        output_dir_path.display()
    ))?;

    let (min_x, min_y, max_x, max_y) = get_extent_from_lidar_dir_path(input_dir_path)?;

    let tile = Tile {
        lidar_dir_path: input_dir_path.to_path_buf(),
        render_dir_path: output_dir_path.to_path_buf(),
        min_x,
        min_y,
        max_x,
        max_y,
    };

    if options.shapefiles_dir.is_none() && !options.skip_vector {
        download_osm_file_if_needed(&tile)?;
    }

    create_dem_with_buffer(&tile, &neighbor_tiles)?;
    render_and_export_tile(tile, neighbor_tiles, &options, &config)
}

/// Renders a single tile from its `dem_with_buffer.tif`, and exports it to
/// `full-map.ocd` when requested.
fn render_and_export_tile(
    tile: Tile,
    neighbor_tiles: Vec<PathBuf>,
    options: &RenderOptions,
    config: &Config,
) -> Result<()> {
    let features = render_tile_map(tile.clone(), neighbor_tiles, options, config)?;

    match (&options.ocad, features) {
        (Some(ocad), Some(features)) => write_ocd_file(&tile, &ocad.template, &features),
        _ => Ok(()),
    }
}

/// Loads the OCAD template when the export is requested, before any
/// processing, so that a template lacking symbols fails fast.
pub fn load_ocad_options(
    ocad: bool,
    template_path: Option<&Path>,
    simplify_tolerance: f64,
) -> Result<Option<OcadOptions>> {
    if !ocad {
        return Ok(None);
    }

    let template = OcdTemplate::load(template_path)?;
    check_template(&template)?;
    Ok(Some(OcadOptions {
        template: Arc::new(template),
        simplify_tolerance,
    }))
}

fn download_osm_file_if_needed(tile: &Tile) -> Result<()> {
    let osm_path = tile
        .render_dir_path
        .join(format!("{:0>7}_{:0>7}.osm", tile.min_x, tile.max_y));

    if !osm_path.exists() {
        download_osm_file(
            tile.min_x,
            tile.min_y,
            tile.max_x,
            tile.max_y,
            &tile.render_dir_path,
        )?;
    }
    Ok(())
}

pub fn batch_process_tiles(
    input_dir: &str,
    output_dir: &str,
    number_of_threads: usize,
    skip_lidar: bool,
    vegetation_layers: VegetationLayers,
    options: RenderOptions,
    config_path: Option<&Path>,
) -> Result<()> {
    let config = get_config(config_path)?;
    batch(
        input_dir,
        output_dir,
        number_of_threads,
        skip_lidar,
        vegetation_layers,
        options,
        config,
    )
}
