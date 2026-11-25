//! The dispatch of the commands.

use super::{Args, Commands, VegetationArgs};
use crate::{
    config::default_config,
    error::{CassiniError, Result},
    pipeline::render::RenderOptions,
    pipeline::steps::{
        batch_process_tiles, load_ocad_options, process_single_tile,
        process_single_tile_lidar_step, process_single_tile_render_step,
    },
    ui, update,
};
use log::info;
use std::{
    num::NonZeroUsize,
    path::{Path, PathBuf},
    time::Instant,
};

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
                ocad: load_ocad_options(
                    ocad.ocad,
                    ocad.ocad_template.as_deref(),
                    ocad.ocad_simplify,
                )?,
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
                ocad: load_ocad_options(
                    ocad.ocad,
                    ocad.ocad_template.as_deref(),
                    ocad.ocad_simplify,
                )?,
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
                ocad: load_ocad_options(
                    ocad.ocad,
                    ocad.ocad_template.as_deref(),
                    ocad.ocad_simplify,
                )?,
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
