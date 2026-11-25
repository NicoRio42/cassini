//! The command line: its arguments, and the dispatch of its commands.

mod commands;

pub use commands::run;

use crate::{lidar::VegetationLayers, vegetation::UndergrowthMode};
use clap::{Parser, Subcommand};
use std::{num::NonZeroUsize, path::PathBuf};

// Update the docs when modifying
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
        file_path: String,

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
            default_value = "tile"
        )]
        output_dir: Option<String>,

        #[arg(long, help = "Skip the vector processing stage of the pipeline")]
        skip_vector: bool,

        #[arg(
            long,
            help = "Prevent the vector renderer to draw the 520 (area that shall not be entered) symbol"
        )]
        skip_520: bool,

        #[arg(
            long,
            help = "Path to a directory containing shapefiles to use instead of downloading from OpenStreetMap"
        )]
        shapefiles: Option<String>,

        #[arg(
            long,
            value_enum,
            help = "Undergrowth rendering mode",
            default_value = "merge"
        )]
        undergrowth: UndergrowthMode,

        #[command(flatten)]
        ocad: OcadArgs,
    },

    /// Run only the LiDAR processing step for a single tile
    Lidar {
        #[arg(help = "The path to the LiDAR file to process")]
        file_path: String,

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
            default_value = "lidar"
        )]
        output_dir: Option<String>,

        #[arg(long, short = 'C', help = "The path to the configuration file to use")]
        config: Option<PathBuf>,
    },

    /// Run only the map generation step for a single tile
    Render {
        #[arg(
            help = "The path to the directory containing the output of the LiDAR processing step"
        )]
        input_dir: String,

        #[arg(long, short = 'C', help = "The path to the configuration file to use")]
        config: Option<PathBuf>,

        #[arg(
            long,
            short,
            help = "The output directory for the processed LiDAR file",
            default_value = "tile"
        )]
        output_dir: Option<String>,

        #[arg(
            long,
            short,
            help = "A list of directories containing the output of the LiDAR processing step for neighboring tiles"
        )]
        neighbors: Vec<String>,

        #[arg(long, help = "Skip the vector processing stage of the pipeline")]
        skip_vector: bool,

        #[arg(
            long,
            help = "Prevent the vector renderer to draw the 520 (area that shall not be entered) symbol"
        )]
        skip_520: bool,

        #[arg(
            long,
            help = "Path to a directory containing shapefiles to use instead of downloading from OpenStreetMap"
        )]
        shapefiles: Option<String>,

        #[arg(
            long,
            value_enum,
            help = "Undergrowth rendering mode",
            default_value = "merge"
        )]
        undergrowth: UndergrowthMode,

        #[command(flatten)]
        ocad: OcadArgs,
    },

    /// Process multiple LiDAR files at once
    Batch {
        #[arg(
            help = "The path to the directory containing the LiDAR files to process",
            default_value = "in"
        )]
        input_dir: Option<String>,

        #[arg(long, short = 'C', help = "The path to the configuration file to use")]
        config: Option<PathBuf>,

        #[arg(
            long,
            short,
            help = "The output directory for the processed LiDAR files",
            default_value = "out"
        )]
        output_dir: Option<String>,

        #[arg(
            long,
            short,
            help = "Number of tiles processed in parallel in batch mode. LiDAR decompression also uses every CPU core, whatever this number",
            default_value = "3"
        )]
        threads: Option<NonZeroUsize>,

        #[arg(
            long,
            conflicts_with = "vegetation_layers",
            help = "Skip the LiDAR processing stage of the pipeline (only if you already ran cassini once with the same input files). The vegetation layers are those of that run"
        )]
        skip_lidar: bool,

        #[command(flatten)]
        vegetation: VegetationArgs,

        #[arg(long, help = "Skip the vector processing stage of the pipeline")]
        skip_vector: bool,

        #[arg(
            long,
            help = "Prevent the vector renderer to draw the 520 (area that shall not be entered) symbol"
        )]
        skip_520: bool,

        #[arg(
            long,
            value_enum,
            help = "Undergrowth rendering mode",
            default_value = "merge"
        )]
        undergrowth: UndergrowthMode,

        #[command(flatten)]
        ocad: OcadArgs,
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
struct VegetationArgs {
    #[arg(
        long,
        value_enum,
        help = "How the vegetation points are sorted into the low, medium and high vegetation layers: by height above the ground, or by LiDAR classification",
        default_value = "height"
    )]
    vegetation_layers: VegetationLayers,
}

#[derive(clap::Args, Debug)]
struct OcadArgs {
    #[arg(
        long,
        help = "Also export the map as an OCAD 12 file (full-map.ocd, or merged-map.ocd for a batch)"
    )]
    ocad: bool,

    #[arg(
        long,
        requires = "ocad",
        help = "Path to an OCAD 12 file whose symbols to use for the OCAD export, instead of the built-in ISOM 2017-2 symbol set"
    )]
    ocad_template: Option<PathBuf>,

    #[arg(
        long,
        requires = "ocad",
        default_value_t = DEFAULT_OCAD_SIMPLIFY_TOLERANCE,
        value_parser = parse_simplify_tolerance,
        help = "Tolerance in meters for simplifying the vegetation areas and cliffs of the OCAD export, 0 to keep every traced vertex"
    )]
    ocad_simplify: f64,
}

pub(crate) const DEFAULT_OCAD_SIMPLIFY_TOLERANCE: f64 = 0.5; // Update the docs when modifying

fn parse_simplify_tolerance(value: &str) -> std::result::Result<f64, String> {
    match value.parse::<f64>() {
        Ok(tolerance) if tolerance.is_finite() && tolerance >= 0.0 => Ok(tolerance),
        _ => Err("must be a finite, non-negative number of meters".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::{Args, Commands, VegetationLayers, DEFAULT_OCAD_SIMPLIFY_TOLERANCE};
    use clap::Parser;
    use std::path::PathBuf;

    fn parsed_config(command: &str, option: &str) -> Option<PathBuf> {
        let args = Args::try_parse_from(["cassini", command, "input", option, "custom.json"])
            .expect("command should accept a config path");

        match args.command {
            Commands::Lidar { config, .. }
            | Commands::Render { config, .. }
            | Commands::Batch { config, .. } => config,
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
        for command in ["lidar", "render", "batch"] {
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
                Commands::Lidar { vegetation, .. }
                | Commands::Process { vegetation, .. }
                | Commands::Batch { vegetation, .. } => vegetation.vegetation_layers,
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
}
