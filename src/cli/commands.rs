//! The dispatch of the commands.

use super::{Args, Commands, ConfigArgs, LidarConfigArgs, ShapefilesArgs};
use crate::{
    config::{default_config, get_config},
    error::Result,
    pipeline::batch::{batch, BatchRequest, LidarStage},
    pipeline::options::{BatchOptions, RenderOptions, VegetationArgs},
    pipeline::steps::{
        process_single_tile, process_single_tile_lidar_step, process_single_tile_render_step,
        LidarRequest, ProcessRequest, RenderRequest,
    },
    ui, update,
};
use log::info;
use std::time::Instant;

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
            output_dir,
            config: ConfigArgs { config },
            shapefiles: ShapefilesArgs { shapefiles },
            render,
            ocad,
        } => {
            info!("Tile processing");
            let start = Instant::now();

            process_single_tile(&ProcessRequest {
                laz_path: file_path,
                dem_path: dem,
                vegetation_layers,
                output_dir,
                options: RenderOptions::new(&render, shapefiles, &ocad)?,
                config_path: config,
            })?;

            let duration = start.elapsed();
            info!("Tile generated in {:.1?}", duration);
        }

        Commands::Lidar {
            file_path,
            dem,
            vegetation: VegetationArgs { vegetation_layers },
            output_dir,
            config: LidarConfigArgs { config },
        } => {
            info!("LiDAR processing");
            let start = Instant::now();

            process_single_tile_lidar_step(&LidarRequest {
                laz_path: file_path,
                dem_path: dem,
                vegetation_layers,
                output_dir,
                config_path: config,
            })?;

            let duration = start.elapsed();
            info!("LiDAR file processed in {:.1?}", duration);
        }

        Commands::Render {
            input_dir,
            config: ConfigArgs { config },
            output_dir,
            neighbors,
            shapefiles: ShapefilesArgs { shapefiles },
            render,
            ocad,
        } => {
            info!("Map rendering");
            let start = Instant::now();

            process_single_tile_render_step(&RenderRequest {
                input_dir,
                output_dir,
                neighbors,
                options: RenderOptions::new(&render, shapefiles, &ocad)?,
                config_path: config,
            })?;

            let duration = start.elapsed();
            info!("Map rendered in {:.1?}", duration);
        }

        Commands::Batch {
            input_dir,
            config: ConfigArgs { config },
            output_dir,
            options:
                BatchOptions {
                    threads,
                    skip_lidar,
                    vegetation: VegetationArgs { vegetation_layers },
                    render,
                    ocad,
                },
        } => {
            info!("Batch processing");
            let start = Instant::now();

            let options = RenderOptions::new(&render, None, &ocad)?;
            batch(BatchRequest {
                input_dir,
                output_dir,
                threads,
                lidar_stage: if skip_lidar {
                    LidarStage::Reuse
                } else {
                    LidarStage::Run(vegetation_layers)
                },
                options,
                config: get_config(config.as_deref())?,
            })?;

            let duration = start.elapsed();
            info!("Tiles generated in {:.1?}", duration);
        }
    }

    if let Some(check) = update_check {
        check.print_notice();
    }

    Ok(())
}
