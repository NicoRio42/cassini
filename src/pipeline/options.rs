//! The options of the pipeline and their defaults, shared by the command
//! line and the web interface.
//!
//! The clap definitions of the options are the single source of their names,
//! help and defaults: the web interface (de)serializes [`BatchOptions`], and
//! passes them on to `cassini batch` with [`BatchOptions::to_args`].

use clap::{Args, CommandFactory, FromArgMatches};
use serde::{Deserialize, Serialize};
use std::{ffi::OsString, num::NonZeroUsize, path::PathBuf, sync::Arc};

use crate::{
    error::{CassiniError, Result},
    ocad::{
        export::{check_template, hide_raw_contours},
        ocd::OcdTemplate,
    },
};

pub use crate::{lidar::VegetationLayers, vegetation::UndergrowthMode};

/// The input directory of `batch`.
pub const DEFAULT_BATCH_INPUT_DIR: &str = "in";
/// The output directory of `batch`.
pub const DEFAULT_BATCH_OUTPUT_DIR: &str = "out";
/// The output directory of `process` and `render`.
pub const DEFAULT_TILE_OUTPUT_DIR: &str = "tile";
/// The output directory of `lidar`.
pub const DEFAULT_LIDAR_OUTPUT_DIR: &str = "lidar";
/// The tiles `batch` processes in parallel.
pub const DEFAULT_THREADS: NonZeroUsize = NonZeroUsize::new(3).unwrap();
pub const DEFAULT_VEGETATION_LAYERS: VegetationLayers = VegetationLayers::Height;
pub const DEFAULT_UNDERGROWTH: UndergrowthMode = UndergrowthMode::Merge;
/// The tolerance of the simplification of the OCAD export, in metres.
pub const DEFAULT_OCAD_SIMPLIFY_TOLERANCE: f64 = 0.5;

/// How the vegetation points are sorted into layers, for the commands that
/// run the LiDAR step.
#[derive(Args, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VegetationArgs {
    #[arg(
        long,
        value_enum,
        default_value_t = DEFAULT_VEGETATION_LAYERS,
        help = "How the vegetation points are sorted into the low, medium and high vegetation layers: by height above the ground, or by LiDAR classification"
    )]
    #[serde(with = "value_enum")]
    pub vegetation_layers: VegetationLayers,
}

/// The options of the render step, for the `process`, `render` and `batch`
/// commands.
#[derive(Args, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RenderArgs {
    #[arg(long, help = "Skip the vector processing stage of the pipeline")]
    pub skip_vector: bool,

    #[arg(
        long,
        help = "Prevent the vector renderer to draw the 520 (area that shall not be entered) symbol"
    )]
    pub skip_520: bool,

    #[arg(
        long,
        value_enum,
        default_value_t = DEFAULT_UNDERGROWTH,
        help = "Undergrowth rendering mode"
    )]
    #[serde(with = "value_enum")]
    pub undergrowth: UndergrowthMode,

    /// Not offered by the web interface.
    #[arg(
        long,
        help = "Also write the raster layers of the map to PNG files next to the map: vegetation.png, undergrowth.png in the 409 undergrowth mode, contours.png and cliffs.png"
    )]
    #[serde(skip)]
    pub debug_layers: bool,
}

/// The options of the OCAD export, for the `process`, `render` and `batch`
/// commands.
#[derive(Args, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OcadArgs {
    #[arg(
        long,
        help = "Also export the map as an OCAD 12 file (full-map.ocd, or merged-map.ocd for a batch)"
    )]
    pub ocad: bool,

    #[arg(
        long,
        requires = "ocad",
        help = "Path to an OCAD 12 file whose symbols to use for the OCAD export, instead of the built-in ISOM 2017-2 symbol set"
    )]
    pub ocad_template: Option<PathBuf>,

    #[arg(
        long,
        requires = "ocad",
        default_value_t = DEFAULT_OCAD_SIMPLIFY_TOLERANCE,
        value_parser = parse_simplify_tolerance,
        help = "Tolerance in meters for simplifying the vegetation areas, cliffs and base map contours of the OCAD export, 0 to keep every traced vertex"
    )]
    pub ocad_simplify: f64,

    #[arg(
        long,
        requires = "ocad",
        help = "Export a base map for mappers to the OCAD file: the form lines whole on symbol 103.002, the contours every meter on symbol 101.002, hidden, no cliffs, boulders nor vegetation areas, and slope, high, medium and low vegetation images (slopes.png, high_vegetation.png, medium_vegetation.png and low_vegetation.png, or merged-map-slopes.png, merged-map-high-vegetation.png... for a batch) as background maps"
    )]
    pub ocad_base_map: bool,
}

fn parse_simplify_tolerance(value: &str) -> std::result::Result<f64, String> {
    match value.parse::<f64>() {
        Ok(tolerance) if is_valid_simplify_tolerance(tolerance) => Ok(tolerance),
        _ => Err(SIMPLIFY_TOLERANCE_ERROR.to_owned()),
    }
}

fn is_valid_simplify_tolerance(tolerance: f64) -> bool {
    tolerance.is_finite() && tolerance >= 0.0
}

const SIMPLIFY_TOLERANCE_ERROR: &str = "must be a finite, non-negative number of meters";

/// The options of `batch`, which the web interface sets too, with the same
/// names and defaults.
#[derive(Args, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BatchOptions {
    #[arg(
        long,
        short,
        default_value_t = DEFAULT_THREADS,
        help = "Number of tiles processed in parallel in batch mode. LiDAR decompression also uses every CPU core, whatever this number"
    )]
    pub threads: NonZeroUsize,

    /// Not offered by the web interface, which always runs the LiDAR stage.
    #[arg(
        long,
        conflicts_with = "vegetation_layers",
        help = "Skip the LiDAR processing stage of the pipeline (only if you already ran cassini once with the same input files). The vegetation layers are those of that run"
    )]
    #[serde(skip)]
    pub skip_lidar: bool,

    #[command(flatten)]
    #[serde(flatten)]
    pub vegetation: VegetationArgs,

    #[command(flatten)]
    #[serde(flatten)]
    pub render: RenderArgs,

    #[command(flatten)]
    #[serde(flatten)]
    pub ocad: OcadArgs,
}

impl Default for BatchOptions {
    /// The defaults of the command line.
    fn default() -> Self {
        let matches = Self::command()
            .try_get_matches_from(["batch"])
            .expect("the batch options have defaults");
        Self::from_arg_matches(&matches).expect("the batch options have defaults")
    }
}

impl CommandFactory for BatchOptions {
    fn command() -> clap::Command {
        Self::augment_args(clap::Command::new("batch"))
    }

    fn command_for_update() -> clap::Command {
        Self::augment_args_for_update(clap::Command::new("batch"))
    }
}

impl BatchOptions {
    /// The values the web interface offers for the options taking one of a
    /// list.
    pub fn choices() -> serde_json::Value {
        let choices: serde_json::Map<String, serde_json::Value> = Self::command()
            .get_arguments()
            .filter(|arg| arg.get_action().takes_values())
            .filter_map(|arg| {
                let values: Vec<serde_json::Value> = arg
                    .get_possible_values()
                    .iter()
                    .filter(|value| !value.is_hide_set())
                    .map(|value| value.get_name().into())
                    .collect();
                (!values.is_empty()).then(|| (arg.get_id().to_string(), values.into()))
            })
            .collect();
        choices.into()
    }

    /// Checks the options the web interface sent, which do not go through
    /// the command line parser, and drops the OCAD options without the
    /// OCAD export.
    pub fn validate(&mut self) -> Result<()> {
        let invalid = |message: String| CassiniError::InvalidInput { message };
        if !is_valid_simplify_tolerance(self.ocad.ocad_simplify) {
            return Err(invalid(format!(
                "the OCAD simplification tolerance {SIMPLIFY_TOLERANCE_ERROR}"
            )));
        }
        if !self.ocad.ocad {
            self.ocad.ocad_template = None;
            self.ocad.ocad_simplify = DEFAULT_OCAD_SIMPLIFY_TOLERANCE;
            self.ocad.ocad_base_map = false;
        }
        let template = self
            .ocad
            .ocad_template
            .take()
            .map(|template| PathBuf::from(template.to_string_lossy().trim()))
            .filter(|template| !template.as_os_str().is_empty());
        if let Some(template) = &template {
            if !template.is_file() {
                return Err(invalid(format!(
                    "OCAD template `{}` not found",
                    template.display()
                )));
            }
        }
        self.ocad.ocad_template = template;
        Ok(())
    }

    /// The `batch` arguments that set these options, after the input
    /// directory: those of the options without their default value.
    pub fn to_args(&self) -> Vec<OsString> {
        let values = serde_json::to_value(self).expect("the batch options serialize");
        let mut args: Vec<OsString> = vec![];
        for arg in Self::command().get_arguments() {
            let (Some(long), Some(value)) = (arg.get_long(), values.get(arg.get_id().as_str()))
            else {
                continue;
            };
            let value = match value {
                serde_json::Value::Bool(true) => {
                    args.push(format!("--{long}").into());
                    continue;
                }
                serde_json::Value::String(value) => value.clone(),
                serde_json::Value::Number(value) => value.to_string(),
                _ => continue,
            };
            let defaults = arg.get_default_values();
            if defaults.len() == 1 && defaults[0] == value.as_str() {
                continue;
            }
            // In one argument, for a value that starts with `-`.
            let mut arg = OsString::from(format!("--{long}="));
            arg.push(value);
            args.push(arg);
        }
        args
    }
}

/// The options of the render step, shared by the `process`, `render` and
/// `batch` commands.
#[derive(Clone)]
pub struct RenderOptions {
    pub skip_vector: bool,
    pub skip_520: bool,
    pub undergrowth_mode: UndergrowthMode,
    /// Also write the raster layers of the map to PNG files.
    pub debug_layers: bool,
    /// Shapefiles to use instead of the tile's OpenStreetMap data.
    pub shapefiles_dir: Option<PathBuf>,
    /// Also export the map to OCAD.
    pub ocad: Option<OcadOptions>,
}

impl RenderOptions {
    /// The options of `render` and `ocad`, loading the OCAD template if the
    /// export is requested.
    pub fn new(
        render: &RenderArgs,
        shapefiles_dir: Option<PathBuf>,
        ocad: &OcadArgs,
    ) -> Result<Self> {
        Ok(Self {
            skip_vector: render.skip_vector,
            skip_520: render.skip_520,
            undergrowth_mode: render.undergrowth,
            debug_layers: render.debug_layers,
            shapefiles_dir,
            ocad: OcadOptions::load(ocad)?,
        })
    }

    /// Whether the OpenStreetMap data of the tiles is needed.
    pub fn needs_osm_file(&self) -> bool {
        self.shapefiles_dir.is_none() && !self.skip_vector
    }
}

#[derive(Clone)]
pub struct OcadOptions {
    pub template: Arc<OcdTemplate>,
    /// Douglas–Peucker tolerance in metres for the vegetation areas, the
    /// cliffs and the contours of the base map, 0 to keep every traced vertex.
    pub simplify_tolerance: f64,
    /// Export a base map for mappers: the form lines whole, the contours
    /// every metre, no cliffs, boulders nor vegetation areas, and the slope and
    /// vegetation images as background maps.
    pub base_map: bool,
}

impl OcadOptions {
    /// Loads the OCAD template when the export is requested, before any
    /// processing, so that a template lacking symbols fails fast.
    pub fn load(args: &OcadArgs) -> Result<Option<Self>> {
        if !args.ocad {
            return Ok(None);
        }

        let mut template = OcdTemplate::load(args.ocad_template.as_deref())?;
        check_template(&template, args.ocad_base_map)?;
        if args.ocad_base_map {
            hide_raw_contours(&mut template);
        }
        Ok(Some(Self {
            template: Arc::new(template),
            simplify_tolerance: args.ocad_simplify,
            base_map: args.ocad_base_map,
        }))
    }
}

/// (De)serializes a [`ValueEnum`] as its value on the command line.
mod value_enum {
    use clap::ValueEnum;
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    pub fn serialize<T: ValueEnum, S: Serializer>(
        value: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let value = value
            .to_possible_value()
            .expect("the value has a name on the command line");
        serializer.serialize_str(value.get_name())
    }

    pub fn deserialize<'de, T: ValueEnum, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<T, D::Error> {
        let name = String::deserialize(deserializer)?;
        T::from_str(&name, false).map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_those_of_the_command_line() {
        let options = BatchOptions::default();
        assert_eq!(options.threads, DEFAULT_THREADS);
        assert!(!options.skip_lidar);
        assert_eq!(
            options.vegetation.vegetation_layers,
            DEFAULT_VEGETATION_LAYERS
        );
        assert_eq!(options.render.undergrowth, DEFAULT_UNDERGROWTH);
        assert_eq!(options.ocad.ocad_simplify, DEFAULT_OCAD_SIMPLIFY_TOLERANCE);
        assert!(options.to_args().is_empty());
    }

    #[test]
    fn serializes_the_options_flat_with_their_command_line_values() {
        let value = serde_json::to_value(BatchOptions::default()).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "threads": 3,
                "vegetation_layers": "height",
                "skip_vector": false,
                "skip_520": false,
                "undergrowth": "merge",
                "ocad": false,
                "ocad_template": null,
                "ocad_simplify": 0.5,
                "ocad_base_map": false,
            })
        );
        let mut value = value;
        value["undergrowth"] = "406".into();
        let options: BatchOptions = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(options.render.undergrowth, UndergrowthMode::Symbol406);
        value["undergrowth"] = "symbol406".into();
        assert!(serde_json::from_value::<BatchOptions>(value.clone()).is_err());
        value["undergrowth"] = "409".into();
        value["threads"] = 0.into();
        assert!(serde_json::from_value::<BatchOptions>(value).is_err());
    }

    #[test]
    fn lists_the_choices_of_the_options_taking_one_of_a_list() {
        assert_eq!(
            BatchOptions::choices(),
            serde_json::json!({
                "vegetation_layers": ["height", "lidar-class"],
                "undergrowth": ["none", "merge", "406", "409"],
            })
        );
    }

    #[test]
    fn validation_drops_the_ocad_options_without_the_ocad_export() {
        let mut options = BatchOptions::default();
        options.ocad.ocad_template = Some(PathBuf::from("missing.ocd"));
        options.ocad.ocad_simplify = 2.0;
        options.ocad.ocad_base_map = true;
        options.validate().unwrap();
        assert_eq!(options, BatchOptions::default());

        options.ocad.ocad = true;
        options.ocad.ocad_template = Some(PathBuf::from("  "));
        options.validate().unwrap();
        assert_eq!(options.ocad.ocad_template, None);
        options.ocad.ocad_template = Some(PathBuf::from("missing.ocd"));
        assert!(options.validate().is_err());
        options.ocad.ocad_template = None;
        options.ocad.ocad_simplify = f64::NAN;
        assert!(options.validate().is_err());
    }
}
