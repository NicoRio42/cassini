//! The command line: its arguments, and the dispatch of its commands.

mod commands;
#[cfg(test)]
mod reference;

pub use commands::run;

use crate::pipeline::options::{
    BatchOptions, OcadArgs, RenderArgs, VegetationArgs, DEFAULT_BATCH_INPUT_DIR,
    DEFAULT_BATCH_OUTPUT_DIR, DEFAULT_LIDAR_OUTPUT_DIR, DEFAULT_TILE_OUTPUT_DIR,
};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

/// The command line. The reference documentation is generated from it (see
/// `reference.rs`).
#[derive(Parser, Debug)]
#[command(
    version,
    about = "A software that generates highly accurate topographic maps from LiDAR data. See documentation: https://cassini-map.com.",
    long_about = "Cassini is a software that generates highly accurate topographic maps from LiDAR data and shapefile vector data in record times.",
    arg_required_else_help = true
)]
pub struct Args {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Generate a map from a single LiDAR file
    Process {
        #[arg(help = "The path to the LiDAR file to process")]
        file_path: PathBuf,

        #[arg(
            long,
            value_name = "FILE",
            help = "A GeoTIFF DEM in Lambert-93 to use instead of computing the DEM from the ground points, such as an IGN MNT LiDAR HD tile"
        )]
        dem: Option<PathBuf>,

        #[command(flatten)]
        vegetation: VegetationArgs,

        #[arg(
            long,
            short,
            help = "The output directory for the processed LiDAR file",
            default_value = DEFAULT_TILE_OUTPUT_DIR
        )]
        output_dir: PathBuf,

        #[command(flatten)]
        config: ConfigArgs,

        #[command(flatten)]
        shapefiles: ShapefilesArgs,

        #[command(flatten)]
        render: RenderArgs,

        #[command(flatten)]
        ocad: OcadArgs,
    },

    /// Run only the LiDAR processing step for a single tile
    Lidar {
        #[arg(help = "The path to the LiDAR file to process")]
        file_path: PathBuf,

        #[arg(
            long,
            value_name = "FILE",
            help = "A GeoTIFF DEM in Lambert-93 to use instead of computing the DEM from the ground points, such as an IGN MNT LiDAR HD tile. The LiDAR file is then read for the vegetation only"
        )]
        dem: Option<PathBuf>,

        #[command(flatten)]
        vegetation: VegetationArgs,

        #[arg(
            long,
            short,
            help = "The output directory for the processed LiDAR file",
            default_value = DEFAULT_LIDAR_OUTPUT_DIR
        )]
        output_dir: PathBuf,

        #[command(flatten)]
        config: LidarConfigArgs,
    },

    /// Run only the map generation step for a single tile
    Render {
        #[arg(
            help = "The path to the directory containing the output of the LiDAR processing step"
        )]
        input_dir: PathBuf,

        #[command(flatten)]
        config: ConfigArgs,

        #[arg(
            long,
            short,
            help = "The output directory for the processed LiDAR file",
            default_value = DEFAULT_TILE_OUTPUT_DIR
        )]
        output_dir: PathBuf,

        #[arg(
            long,
            short,
            help = "A list of directories containing the output of the LiDAR processing step for neighboring tiles"
        )]
        neighbors: Vec<PathBuf>,

        #[command(flatten)]
        shapefiles: ShapefilesArgs,

        #[command(flatten)]
        render: RenderArgs,

        #[command(flatten)]
        ocad: OcadArgs,
    },

    /// Process multiple LiDAR files at once
    Batch {
        #[arg(
            help = "The path to the directory containing the LiDAR files to process",
            default_value = DEFAULT_BATCH_INPUT_DIR
        )]
        input_dir: PathBuf,

        #[command(flatten)]
        config: ConfigArgs,

        #[arg(
            long,
            short,
            help = "The output directory for the processed LiDAR files",
            default_value = DEFAULT_BATCH_OUTPUT_DIR
        )]
        output_dir: PathBuf,

        #[command(flatten)]
        options: BatchOptions,
    },

    /// Output a default config.json file.
    Config,

    /// Open a web page to select IGN LiDAR HD tiles on a map, download them
    /// with their DEMs into `in`, and process them into `out`
    Ui {
        #[arg(
            long,
            help = "The port of the local web server, 0 for any free port",
            default_value_t = 0
        )]
        port: u16,

        #[arg(long, help = "Don't open the web page in the default browser")]
        no_open: bool,
    },

    /// Upgrade Cassini to the latest version
    #[command(alias = "update")]
    Upgrade,
}

#[derive(clap::Args, Debug)]
struct ConfigArgs {
    #[arg(long, short = 'C', help = "The path to the configuration file to use")]
    config: Option<PathBuf>,
}

/// The LiDAR step uses no configuration, but takes the option of the other
/// steps, so that a script can pass the same options to every step.
#[derive(clap::Args, Debug)]
struct LidarConfigArgs {
    #[arg(
        long,
        short = 'C',
        help = "The path to a configuration file to check. The LiDAR processing step uses no configuration: the file only has to be valid"
    )]
    config: Option<PathBuf>,
}

#[derive(clap::Args, Debug)]
struct ShapefilesArgs {
    #[arg(
        long,
        help = "Path to a directory containing shapefiles to use instead of downloading from OpenStreetMap"
    )]
    shapefiles: Option<PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::{Args, Commands};
    use crate::pipeline::options::{
        BatchOptions, RenderArgs, UndergrowthMode, VegetationLayers,
        DEFAULT_OCAD_SIMPLIFY_TOLERANCE,
    };
    use clap::Parser;
    use std::{num::NonZeroUsize, path::PathBuf};

    fn parsed_config(command: &str, option: &str) -> Option<PathBuf> {
        let args = Args::try_parse_from(["cassini", command, "input", option, "custom.json"])
            .expect("command should accept a config path");

        match args.command {
            Commands::Lidar { config, .. } => config.config,
            Commands::Process { config, .. }
            | Commands::Render { config, .. }
            | Commands::Batch { config, .. } => config.config,
            _ => panic!("unexpected command"),
        }
    }

    #[test]
    fn prints_the_help_without_arguments() {
        let error = Args::try_parse_from(["cassini"]).unwrap_err();
        assert_eq!(
            error.kind(),
            clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        );
    }

    #[test]
    fn config_option_is_available_on_processing_commands() {
        for command in ["process", "lidar", "render", "batch"] {
            assert_eq!(
                parsed_config(command, "--config"),
                Some(PathBuf::from("custom.json"))
            );
            assert_eq!(
                parsed_config(command, "-C"),
                Some(PathBuf::from("custom.json"))
            );
        }
    }

    #[test]
    fn dem_option_is_optional_for_lidar_and_process() {
        let dem = |command: &str, options: &[&str]| {
            let args = ["cassini", command, "input"]
                .into_iter()
                .chain(options.iter().copied());
            match Args::try_parse_from(args).unwrap().command {
                Commands::Lidar { dem, .. } | Commands::Process { dem, .. } => dem,
                _ => panic!("unexpected command"),
            }
        };
        let dem_file = Some(PathBuf::from("dem.tif"));
        assert_eq!(dem("lidar", &["--dem", "dem.tif"]), dem_file);
        assert_eq!(dem("process", &["--dem", "dem.tif"]), dem_file);
        assert_eq!(dem("lidar", &[]), None);
        assert_eq!(dem("process", &[]), None);
        assert!(Args::try_parse_from(["cassini", "render", "input", "--dem", "dem.tif"]).is_err());
    }

    #[test]
    fn vegetation_layers_option_defaults_to_height() {
        let vegetation_layers = |command: &str, options: &[&str]| {
            let args = ["cassini", command, "input"]
                .into_iter()
                .chain(options.iter().copied());
            match Args::try_parse_from(args).unwrap().command {
                Commands::Lidar { vegetation, .. } | Commands::Process { vegetation, .. } => {
                    vegetation.vegetation_layers
                }
                Commands::Batch { options, .. } => options.vegetation.vegetation_layers,
                _ => panic!("unexpected command"),
            }
        };
        for command in ["lidar", "process", "batch"] {
            assert_eq!(vegetation_layers(command, &[]), VegetationLayers::Height);
            assert_eq!(
                vegetation_layers(command, &["--vegetation-layers", "lidar-class"]),
                VegetationLayers::LidarClass
            );
            assert!(Args::try_parse_from([
                "cassini",
                command,
                "input",
                "--vegetation-layers",
                "class"
            ])
            .is_err());
        }
        assert!(Args::try_parse_from([
            "cassini",
            "render",
            "input",
            "--vegetation-layers",
            "height"
        ])
        .is_err());
    }

    #[test]
    fn skip_lidar_reuses_the_vegetation_layers_of_the_previous_run() {
        assert!(Args::try_parse_from(["cassini", "batch", "--skip-lidar"]).is_ok());
        for layers in ["height", "lidar-class"] {
            assert!(Args::try_parse_from([
                "cassini",
                "batch",
                "--skip-lidar",
                "--vegetation-layers",
                layers
            ])
            .is_err());
        }
    }

    #[test]
    fn vegetation_layers_names_are_the_command_line_values() {
        use clap::ValueEnum;
        for layers in VegetationLayers::value_variants() {
            assert_eq!(
                VegetationLayers::from_str(layers.name(), false),
                Ok(*layers)
            );
        }
    }

    #[test]
    fn ocad_template_option_requires_ocad() {
        for command in ["process", "render", "batch"] {
            assert!(Args::try_parse_from(["cassini", command, "input", "--ocad"]).is_ok());
            assert!(Args::try_parse_from([
                "cassini",
                command,
                "input",
                "--ocad",
                "--ocad-template",
                "symbols.ocd"
            ])
            .is_ok());
            assert!(Args::try_parse_from([
                "cassini",
                command,
                "input",
                "--ocad-template",
                "symbols.ocd"
            ])
            .is_err());
            assert!(Args::try_parse_from([
                "cassini",
                command,
                "input",
                "--ocad",
                "--ocad-base-map"
            ])
            .is_ok());
            assert!(
                Args::try_parse_from(["cassini", command, "input", "--ocad-base-map"]).is_err()
            );
        }
    }

    fn parsed_ocad_simplify(options: &[&str]) -> Result<f64, clap::Error> {
        let args = Args::try_parse_from(["cassini", "render", "input"].iter().chain(options))?;

        match args.command {
            Commands::Render { ocad, .. } => Ok(ocad.ocad_simplify),
            _ => panic!("unexpected command"),
        }
    }

    #[test]
    fn ocad_simplify_option_defaults_and_validates() {
        assert_eq!(
            parsed_ocad_simplify(&["--ocad"]).unwrap(),
            DEFAULT_OCAD_SIMPLIFY_TOLERANCE
        );
        assert_eq!(
            parsed_ocad_simplify(&["--ocad", "--ocad-simplify", "1.5"]).unwrap(),
            1.5
        );
        assert_eq!(
            parsed_ocad_simplify(&["--ocad", "--ocad-simplify", "0"]).unwrap(),
            0.0
        );
        assert!(parsed_ocad_simplify(&["--ocad-simplify", "1"]).is_err());
        assert!(parsed_ocad_simplify(&["--ocad", "--ocad-simplify=-1"]).is_err());
        assert!(parsed_ocad_simplify(&["--ocad", "--ocad-simplify", "NaN"]).is_err());
    }

    #[test]
    fn lossy_option_is_rejected() {
        for command in ["process", "render", "batch"] {
            assert!(Args::try_parse_from(["cassini", command, "input", "--lossy"]).is_err());
        }
    }

    fn parsed_batch(args: &[std::ffi::OsString]) -> (PathBuf, PathBuf, BatchOptions) {
        let args = ["cassini".into(), "batch".into()]
            .into_iter()
            .chain(args.iter().cloned());
        match Args::try_parse_from(args).unwrap().command {
            Commands::Batch {
                input_dir,
                output_dir,
                options,
                ..
            } => (input_dir, output_dir, options),
            _ => panic!("unexpected command"),
        }
    }

    #[test]
    fn batch_options_default_to_the_shared_defaults() {
        assert_eq!(
            parsed_batch(&[]),
            (
                PathBuf::from("in"),
                PathBuf::from("out"),
                BatchOptions::default()
            )
        );
    }

    #[test]
    fn the_batch_arguments_of_the_web_interface_parse_back_to_its_options() {
        let mut options = BatchOptions::default();
        assert!(options.to_args().is_empty());
        options.threads = NonZeroUsize::new(6).unwrap();
        options.vegetation.vegetation_layers = VegetationLayers::LidarClass;
        options.render = RenderArgs {
            skip_vector: true,
            skip_520: true,
            undergrowth: UndergrowthMode::Symbol409,
            debug_layers: false,
        };
        options.ocad.ocad = true;
        options.ocad.ocad_template = Some(PathBuf::from("-symbols.ocd"));
        options.ocad.ocad_simplify = 0.1;
        options.ocad.ocad_base_map = true;
        let args: Vec<std::ffi::OsString> = ["input".into()]
            .into_iter()
            .chain(options.to_args())
            .collect();
        assert_eq!(parsed_batch(&args).2, options);
    }
}
