//! The dispatch of the commands, and the steps of the single tile commands.

use super::{Args, Commands, OcadArgs, VegetationArgs};
use crate::{
    config::{default_config, get_config, Config},
    error::{CassiniError, Result, ResultContext},
    files::check_not_an_artifact,
    lidar::dem_with_buffer::create_dem_with_buffer,
    lidar::{generate_dem_and_vegetation_density_tiff_images_from_laz_file, VegetationLayers},
    net::overpass::download_osm_file,
    ocad::export::{check_template, write_ocd_file},
    ocad::ocd::OcdTemplate,
    pipeline::batch::batch,
    pipeline::render::{render_tile_map, OcadOptions, RenderOptions, RENDER_STEP_FILES},
    tile::{get_extent_from_lidar_dir_path, Tile},
    ui, update,
};
use log::info;
use std::{
    fs::create_dir_all,
    num::NonZeroUsize,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

fn process_single_tile(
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

fn process_single_tile_lidar_step(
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

fn process_single_tile_render_step(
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
fn load_ocad_options(args: &OcadArgs) -> Result<Option<OcadOptions>> {
    if !args.ocad {
        return Ok(None);
    }

    let template = OcdTemplate::load(args.ocad_template.as_deref())?;
    check_template(&template)?;
    Ok(Some(OcadOptions {
        template: Arc::new(template),
        simplify_tolerance: args.ocad_simplify,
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

fn batch_process_tiles(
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

/// Runs the command of `args`.
pub fn run(args: Args) -> Result<()> {
    update::remove_previous_executable();

    let mut update_check = match args.command {
        Commands::Upgrade => None,
        _ => update::start_update_check(),
    };

    match args.command {
        Commands::Config => {
            default_config()?;
        }

        Commands::Ui { port, no_open } => {
            if let Some(check) = update_check.take() {
                check.print_notice_when_done();
            }
            ui::run_ui(port, !no_open)?;
        }

        Commands::Upgrade => {
            update::upgrade()?;
        }

        Commands::Process {
            file_path,
            dem,
            vegetation: VegetationArgs { vegetation_layers },
            output_dir: maybe_output_dir,
            skip_vector,
            skip_520,
            shapefiles,
            undergrowth,
            ocad,
        } => {
            info!("Tile processing");
            let start = Instant::now();

            let options = RenderOptions {
                skip_vector,
                skip_520,
                undergrowth_mode: undergrowth,
                shapefiles_dir: shapefiles.map(PathBuf::from),
                ocad: load_ocad_options(&ocad)?,
            };

            let output_dir = maybe_output_dir.unwrap_or("tile".to_owned());
            let laz_path = Path::new(&file_path).to_path_buf();
            let dir_path = Path::new(&output_dir).to_path_buf();
            process_single_tile(
                &laz_path,
                dem.as_deref(),
                vegetation_layers,
                &dir_path,
                options,
            )?;

            let duration = start.elapsed();
            info!("Tile generated in {:.1?}", duration);
        }

        Commands::Lidar {
            file_path,
            dem,
            vegetation: VegetationArgs { vegetation_layers },
            output_dir: maybe_output_dir,
            config,
        } => {
            info!("LiDAR processing");
            let start = Instant::now();

            let output_dir = maybe_output_dir.unwrap_or("lidar".to_owned());
            let laz_path = Path::new(&file_path).to_path_buf();
            let dir_path = Path::new(&output_dir).to_path_buf();
            process_single_tile_lidar_step(
                &laz_path,
                dem.as_deref(),
                vegetation_layers,
                &dir_path,
                config.as_deref(),
            )?;

            let duration = start.elapsed();
            info!("LiDAR file processed in {:.1?}", duration);
        }

        Commands::Render {
            input_dir,
            config,
            output_dir: maybe_output_dir,
            neighbors,
            skip_vector,
            skip_520,
            shapefiles,
            undergrowth,
            ocad,
        } => {
            info!("Map rendering");
            let start = Instant::now();

            let options = RenderOptions {
                skip_vector,
                skip_520,
                undergrowth_mode: undergrowth,
                shapefiles_dir: shapefiles.map(PathBuf::from),
                ocad: load_ocad_options(&ocad)?,
            };

            let output_dir = maybe_output_dir.unwrap_or("tile".to_owned());
            let input_dir_path = Path::new(&input_dir).to_path_buf();
            let output_dir_path = Path::new(&output_dir).to_path_buf();

            let mut neighbor_tiles: Vec<PathBuf> = vec![];

            for neighbor in neighbors {
                let neighbor_path = Path::new(&neighbor).to_path_buf();

                if !neighbor_path.exists() {
                    return Err(CassiniError::InvalidInput {
                        message: format!("neighbor directory `{neighbor}` does not exist"),
                    });
                }

                neighbor_tiles.push(neighbor_path);
            }

            process_single_tile_render_step(
                &input_dir_path,
                &output_dir_path,
                neighbor_tiles,
                options,
                config.as_deref(),
            )?;

            let duration = start.elapsed();
            info!("Map rendered in {:.1?}", duration);
        }

        Commands::Batch {
            input_dir: maybe_input_dir,
            config,
            output_dir: maybe_output_dir,
            threads: maybe_threads,
            skip_lidar,
            vegetation: VegetationArgs { vegetation_layers },
            skip_vector,
            skip_520,
            undergrowth,
            ocad,
        } => {
            info!("Batch processing");
            let start = Instant::now();

            let options = RenderOptions {
                skip_vector,
                skip_520,
                undergrowth_mode: undergrowth,
                shapefiles_dir: None,
                ocad: load_ocad_options(&ocad)?,
            };

            let input_dir = maybe_input_dir.unwrap_or("in".to_owned());
            let output_dir = maybe_output_dir.unwrap_or("out".to_owned());
            let threads = maybe_threads.map(NonZeroUsize::get).unwrap_or(3);

            batch_process_tiles(
                &input_dir,
                &output_dir,
                threads,
                skip_lidar,
                vegetation_layers,
                options,
                config.as_deref(),
            )?;

            let duration = start.elapsed();
            info!("Tiles generated in {:.1?}", duration);
        }
    }

    if let Some(check) = update_check {
        check.print_notice();
    }

    Ok(())
}
