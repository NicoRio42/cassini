//! The tiles, and the files the stages of the pipeline write in their
//! directories.

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::{CassiniError, Result, ResultContext};

/// A stage of the pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Lidar,
    Render,
}

impl fmt::Display for Stage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Lidar => "LiDAR processing",
            Self::Render => "map rendering",
        })
    }
}

/// The extent of a tile, in Lambert-93 metres. Tiles are ordered west to
/// east, then south to north.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileId {
    pub min_x: i64,
    pub min_y: i64,
    pub max_x: i64,
    pub max_y: i64,
}

impl TileId {
    /// The name of the directory of the tile in the output directory of
    /// `batch`, such as `907000_6454000_908000_6455000`.
    pub fn dir_name(&self) -> String {
        format!(
            "{}_{}_{}_{}",
            self.min_x, self.min_y, self.max_x, self.max_y
        )
    }

    /// The tile whose [`TileId::dir_name`] is `name`.
    pub fn from_dir_name(name: &str) -> Option<Self> {
        let values: Vec<i64> = name
            .split('_')
            .map(|value| value.parse().ok())
            .collect::<Option<_>>()?;
        let [min_x, min_y, max_x, max_y] = values.try_into().ok()?;
        Some(Self {
            min_x,
            min_y,
            max_x,
            max_y,
        })
    }
}

impl fmt::Display for TileId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "({}, {})-({}, {})",
            self.min_x, self.min_y, self.max_x, self.max_y
        )
    }
}

/// The directory of a tile that an artifact is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileDir {
    /// The output of the LiDAR stage, which the render stage reads.
    Lidar,
    /// The output of the render stage.
    Render,
}

/// Declares [`Artifact`] from a table of its variants, each with its file
/// name, its [`TileDir`] and the [`Stage`] that removes it before running
/// again, so that [`Artifact::ALL`] lists every variant.
macro_rules! artifacts {
    ($(
        $(#[doc = $doc:literal])*
        $variant:ident => $file_name:literal, dir: $dir:ident, stage: $stage:ident;
    )*) => {
        /// A file that a stage of the pipeline writes in a tile directory,
        /// read by the next stage or by a later run (`batch --skip-lidar`).
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Artifact {
            $($(#[doc = $doc])* $variant,)*
        }

        impl Artifact {
            pub const ALL: &[Self] = &[$(Self::$variant),*];

            pub const fn file_name(self) -> &'static str {
                match self {
                    $(Self::$variant => $file_name,)*
                }
            }

            /// The directory of the tile it is in.
            pub const fn dir(self) -> TileDir {
                match self {
                    $(Self::$variant => TileDir::$dir,)*
                }
            }

            /// The stage that removes it before running, so that none of its
            /// previous output is left.
            pub const fn stage(self) -> Stage {
                match self {
                    $(Self::$variant => Stage::$stage,)*
                }
            }
        }
    };
}

artifacts! {
    /// The extent of the tile, written last by the LiDAR stage.
    Extent => "extent.txt", dir: Lidar, stage: Lidar;
    /// The DEM of the tile, without buffer.
    Dem => "dem.tif", dir: Lidar, stage: Lidar;
    /// The low vegetation density of the tile.
    LowVegetation => "low_vegetation.tif", dir: Lidar, stage: Lidar;
    /// The medium vegetation density of the tile.
    MediumVegetation => "medium_vegetation.tif", dir: Lidar, stage: Lidar;
    /// The high vegetation density of the tile.
    HighVegetation => "high_vegetation.tif", dir: Lidar, stage: Lidar;
    /// How the vegetation densities were sorted into layers, with the
    /// `VegetationLayers` value name. The versions before 0.19.0 do not
    /// write it.
    VegetationLayers => "vegetation_layers.txt", dir: Lidar, stage: Lidar;
    /// The filled DEM of the buffered tile. The LiDAR stage of `process` and
    /// `batch` writes it, and the `render` command from the neighbours it is
    /// given. The render step reads it, and `--skip-lidar` reuses it, so the
    /// LiDAR stage removes it rather than the render step.
    DemWithBuffer => "dem_with_buffer.tif", dir: Render, stage: Lidar;
    /// The 2 m DEM of the buffered tile that the contours are extracted from.
    Dem2mWithBuffer => "dem_2m_with_buffer.tif", dir: Render, stage: Render;
    /// The slopes of the filled DEM of the buffered tile, in degrees.
    Slopes => "slopes.tif", dir: Render, stage: Render;
    /// The slope image of the tile, a background map of the base map exported
    /// to OCAD.
    SlopesPng => "slopes.png", dir: Render, stage: Render;
    /// The world file of the slope image of the tile.
    SlopesPgw => "slopes.pgw", dir: Render, stage: Render;
    /// The high vegetation image of the tile, a background map of the base
    /// map exported to OCAD.
    HighVegetationPng => "high_vegetation.png", dir: Render, stage: Render;
    /// The world file of the high vegetation image of the tile.
    HighVegetationPgw => "high_vegetation.pgw", dir: Render, stage: Render;
    /// The medium vegetation image of the tile, a background map of the base
    /// map exported to OCAD.
    MediumVegetationPng => "medium_vegetation.png", dir: Render, stage: Render;
    /// The world file of the medium vegetation image of the tile.
    MediumVegetationPgw => "medium_vegetation.pgw", dir: Render, stage: Render;
    /// The low vegetation image of the tile, a background map of the base map
    /// exported to OCAD.
    LowVegetationPng => "low_vegetation.png", dir: Render, stage: Render;
    /// The world file of the low vegetation image of the tile.
    LowVegetationPgw => "low_vegetation.pgw", dir: Render, stage: Render;
    /// The low vegetation density of the buffered tile.
    LowVegetationWithBuffer => "low_vegetation_with_buffer.tif", dir: Render, stage: Render;
    /// The medium vegetation density of the buffered tile.
    MediumVegetationWithBuffer => "medium_vegetation_with_buffer.tif", dir: Render, stage: Render;
    /// The high vegetation density of the buffered tile.
    HighVegetationWithBuffer => "high_vegetation_with_buffer.tif", dir: Render, stage: Render;
    /// The vegetation layer of the map, written with `--debug-layers`.
    VegetationPng => "vegetation.png", dir: Render, stage: Render;
    /// The undergrowth layer of the map, in the 409 undergrowth mode, written
    /// with `--debug-layers`.
    UndergrowthPng => "undergrowth.png", dir: Render, stage: Render;
    /// The contour layer of the map, written with `--debug-layers`.
    ContoursPng => "contours.png", dir: Render, stage: Render;
    /// The cliff layer of the map, written with `--debug-layers`.
    CliffsPng => "cliffs.png", dir: Render, stage: Render;
    /// The map of the tile.
    FullMapPng => "full-map.png", dir: Render, stage: Render;
    /// The world file of the map of the tile.
    FullMapPgw => "full-map.pgw", dir: Render, stage: Render;
    /// The OCAD export of a tile processed alone.
    FullMapOcd => "full-map.ocd", dir: Render, stage: Render;
    /// The objects of a tile of a batch that merging leaves unchanged, until
    /// the merged OCAD file is written.
    OcadObjects => "ocad-objects.bin", dir: Render, stage: Render;
}

impl Artifact {
    /// The raster of the buffered tile mosaicked from this raster of the tile
    /// and of its neighbours, if there is one.
    pub const fn with_buffer(self) -> Option<Self> {
        match self {
            Self::Dem => Some(Self::DemWithBuffer),
            Self::LowVegetation => Some(Self::LowVegetationWithBuffer),
            Self::MediumVegetation => Some(Self::MediumVegetationWithBuffer),
            Self::HighVegetation => Some(Self::HighVegetationWithBuffer),
            _ => None,
        }
    }

    /// The artifacts that `stage` removes.
    pub fn of_stage(stage: Stage) -> impl Iterator<Item = Self> {
        Self::ALL
            .iter()
            .copied()
            .filter(move |artifact| artifact.stage() == stage)
    }

    /// Its path in `lidar_dir`, the LiDAR directory of a tile whose extent
    /// is not known yet, such as a neighbour.
    pub fn in_lidar_dir(self, lidar_dir: &Path) -> PathBuf {
        debug_assert_eq!(self.dir(), TileDir::Lidar, "{self:?}");
        lidar_dir.join(self.file_name())
    }
}

/// A shapefile that the render stage writes in a directory of the tile's
/// render directory, named as the shapefile. The directory can hold other
/// files, which are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapefileArtifact {
    /// The contours extracted from the 2 m DEM.
    RawContours,
    /// The smoothed contours.
    Contours,
    /// The contours and form lines of the map.
    Formlines,
}

impl ShapefileArtifact {
    pub const ALL: [Self; 3] = [Self::RawContours, Self::Contours, Self::Formlines];

    /// The name of the shapefile and of its directory.
    pub const fn name(self) -> &'static str {
        match self {
            Self::RawContours => "contours-raw",
            Self::Contours => "contours",
            Self::Formlines => "formlines",
        }
    }
}

/// An image of the base map exported to OCAD, one of the background maps of
/// the OCD file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BaseMapImage {
    Slopes,
    HighVegetation,
    MediumVegetation,
    LowVegetation,
}

impl BaseMapImage {
    /// From the bottom one up, in the order OCAD draws them.
    pub const ALL: [Self; 4] = [
        Self::Slopes,
        Self::HighVegetation,
        Self::MediumVegetation,
        Self::LowVegetation,
    ];

    /// The image of the tile.
    pub const fn png(self) -> Artifact {
        match self {
            Self::Slopes => Artifact::SlopesPng,
            Self::HighVegetation => Artifact::HighVegetationPng,
            Self::MediumVegetation => Artifact::MediumVegetationPng,
            Self::LowVegetation => Artifact::LowVegetationPng,
        }
    }

    /// The world file of the image of the tile.
    pub const fn pgw(self) -> Artifact {
        match self {
            Self::Slopes => Artifact::SlopesPgw,
            Self::HighVegetation => Artifact::HighVegetationPgw,
            Self::MediumVegetation => Artifact::MediumVegetationPgw,
            Self::LowVegetation => Artifact::LowVegetationPgw,
        }
    }

    /// The end of the names of the merged images of a batch, such as
    /// `merged-map-slopes.png`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Slopes => "slopes",
            Self::HighVegetation => "high-vegetation",
            Self::MediumVegetation => "medium-vegetation",
            Self::LowVegetation => "low-vegetation",
        }
    }
}

/// The OpenStreetMap data of the tile, which only depends on its extent and
/// is kept between runs, being slow to download.
pub fn osm_file_name(tile: &TileId) -> String {
    format!("{:0>7}_{:0>7}.osm", tile.min_x, tile.max_y)
}

#[derive(Debug, Clone)]
pub struct TileWithNeighbors {
    pub laz_path: PathBuf,
    /// The DEM file to use instead of computing the DEM from the ground
    /// points.
    pub dem_path: Option<PathBuf>,
    pub tile: Tile,
    pub neighbors: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct Tile {
    pub lidar_dir_path: PathBuf,
    pub render_dir_path: PathBuf,
    pub min_x: i64,
    pub min_y: i64,
    pub max_x: i64,
    pub max_y: i64,
}

impl Tile {
    /// The paths of the files of the tile.
    pub fn artifacts(&self) -> TileArtifacts<'_> {
        TileArtifacts {
            id: TileId::from(self),
            lidar_dir: &self.lidar_dir_path,
            render_dir: &self.render_dir_path,
        }
    }
}

/// The paths of the files of a tile, in its LiDAR and render directories.
#[derive(Clone, Copy)]
pub struct TileArtifacts<'a> {
    id: TileId,
    lidar_dir: &'a Path,
    render_dir: &'a Path,
}

impl<'a> TileArtifacts<'a> {
    /// The files of the tile `id` whose LiDAR and render directories are both
    /// `dir`, as for the LiDAR stage, which writes to one directory.
    pub fn in_dir(dir: &'a Path, id: TileId) -> Self {
        Self {
            id,
            lidar_dir: dir,
            render_dir: dir,
        }
    }

    /// The tile whose files these are.
    pub fn id(&self) -> TileId {
        self.id
    }

    pub fn path(&self, artifact: Artifact) -> PathBuf {
        let dir = match artifact.dir() {
            TileDir::Lidar => self.lidar_dir,
            TileDir::Render => self.render_dir,
        };
        dir.join(artifact.file_name())
    }

    /// The paths of the artifacts that `stage` removes before running.
    pub fn paths(&self, stage: Stage) -> Vec<PathBuf> {
        Artifact::of_stage(stage)
            .map(|artifact| self.path(artifact))
            .collect()
    }

    pub fn extent(&self) -> PathBuf {
        self.path(Artifact::Extent)
    }

    pub fn dem(&self) -> PathBuf {
        self.path(Artifact::Dem)
    }

    pub fn vegetation_layers(&self) -> PathBuf {
        self.path(Artifact::VegetationLayers)
    }

    pub fn dem_with_buffer(&self) -> PathBuf {
        self.path(Artifact::DemWithBuffer)
    }

    pub fn dem_2m_with_buffer(&self) -> PathBuf {
        self.path(Artifact::Dem2mWithBuffer)
    }

    pub fn slopes(&self) -> PathBuf {
        self.path(Artifact::Slopes)
    }

    pub fn base_map_png(&self, image: BaseMapImage) -> PathBuf {
        self.path(image.png())
    }

    pub fn base_map_pgw(&self, image: BaseMapImage) -> PathBuf {
        self.path(image.pgw())
    }

    pub fn vegetation_png(&self) -> PathBuf {
        self.path(Artifact::VegetationPng)
    }

    pub fn undergrowth_png(&self) -> PathBuf {
        self.path(Artifact::UndergrowthPng)
    }

    pub fn contours_png(&self) -> PathBuf {
        self.path(Artifact::ContoursPng)
    }

    pub fn cliffs_png(&self) -> PathBuf {
        self.path(Artifact::CliffsPng)
    }

    pub fn full_map_png(&self) -> PathBuf {
        self.path(Artifact::FullMapPng)
    }

    pub fn full_map_pgw(&self) -> PathBuf {
        self.path(Artifact::FullMapPgw)
    }

    pub fn full_map_ocd(&self) -> PathBuf {
        self.path(Artifact::FullMapOcd)
    }

    pub fn ocad_objects(&self) -> PathBuf {
        self.path(Artifact::OcadObjects)
    }

    /// The OpenStreetMap data of the tile, in its render directory.
    pub fn osm(&self) -> PathBuf {
        self.render_dir.join(osm_file_name(&self.id))
    }

    /// The directory of the shapefile, in the render directory, created by
    /// the stage that writes it.
    pub fn shapefile_dir(&self, shapefile: ShapefileArtifact) -> PathBuf {
        self.render_dir.join(shapefile.name())
    }

    /// The `.shp` file of the shapefile.
    pub fn shapefile(&self, shapefile: ShapefileArtifact) -> PathBuf {
        self.shapefile_dir(shapefile)
            .join(format!("{}.shp", shapefile.name()))
    }
}

impl std::fmt::Display for Tile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        TileId::from(self).fmt(formatter)
    }
}

impl From<&Tile> for TileId {
    fn from(tile: &Tile) -> Self {
        Self {
            min_x: tile.min_x,
            min_y: tile.min_y,
            max_x: tile.max_x,
            max_y: tile.max_y,
        }
    }
}

pub fn get_extent_from_lidar_dir_path(lidar_dir_path: &Path) -> Result<(i64, i64, i64, i64)> {
    let extent_file_path = Artifact::Extent.in_lidar_dir(lidar_dir_path);
    let mut file = File::open(&extent_file_path)
        .context(format!("could not open `{}`", extent_file_path.display()))?;

    let mut extent_content = String::new();
    file.read_to_string(&mut extent_content)
        .context(format!("could not read `{}`", extent_file_path.display()))?;

    let parts: Vec<i64> = extent_content
        .trim()
        .split('|')
        .map(|s| s.parse::<i64>())
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|source| CassiniError::InvalidArtifact {
            path: extent_file_path.clone(),
            message: format!("extent contains a non-integer value: {source}"),
        })?;

    if parts.len() != 4 {
        return Err(CassiniError::InvalidArtifact {
            path: extent_file_path,
            message: format!("expected four coordinates, found {}", parts.len()),
        });
    }

    if parts[0] >= parts[2] || parts[1] >= parts[3] {
        return Err(CassiniError::InvalidArtifact {
            path: extent_file_path,
            message: "extent minimums must be smaller than maximums".to_owned(),
        });
    }

    Ok((parts[0], parts[1], parts[2], parts[3]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_artifact_has_its_own_file_name() {
        let names: HashSet<&str> = Artifact::ALL.iter().map(|a| a.file_name()).collect();
        assert_eq!(names.len(), Artifact::ALL.len());
        let shapefiles: HashSet<&str> = ShapefileArtifact::ALL
            .into_iter()
            .map(ShapefileArtifact::name)
            .collect();
        assert_eq!(shapefiles.len(), ShapefileArtifact::ALL.len());
    }

    #[test]
    fn the_stages_split_the_artifacts() {
        let lidar: Vec<Artifact> = Artifact::of_stage(Stage::Lidar).collect();
        let render: Vec<Artifact> = Artifact::of_stage(Stage::Render).collect();
        assert_eq!(lidar.len() + render.len(), Artifact::ALL.len());
        assert!(lidar.contains(&Artifact::DemWithBuffer));
        assert!(render.contains(&Artifact::FullMapPng));
    }

    #[test]
    fn the_artifacts_are_in_the_lidar_or_render_directory() {
        let tile = Tile {
            lidar_dir_path: PathBuf::from("lidar"),
            render_dir_path: PathBuf::from("render"),
            min_x: 907000,
            min_y: 6454000,
            max_x: 908000,
            max_y: 6455000,
        };
        let artifacts = tile.artifacts();
        assert_eq!(artifacts.dem(), Path::new("lidar/dem.tif"));
        assert_eq!(
            artifacts.dem_with_buffer(),
            Path::new("render/dem_with_buffer.tif")
        );
        assert_eq!(artifacts.osm(), Path::new("render/0907000_6455000.osm"));
        assert_eq!(
            artifacts.shapefile(ShapefileArtifact::RawContours),
            Path::new("render/contours-raw/contours-raw.shp")
        );
        assert_eq!(
            Artifact::Dem.in_lidar_dir(Path::new("neighbor")),
            Path::new("neighbor/dem.tif")
        );
    }

    #[test]
    fn tile_directory_names_round_trip() {
        let id = TileId {
            min_x: 907000,
            min_y: 6454000,
            max_x: 908000,
            max_y: 6455000,
        };
        assert_eq!(id.dir_name(), "907000_6454000_908000_6455000");
        assert_eq!(TileId::from_dir_name(&id.dir_name()), Some(id));
        assert_eq!(TileId::from_dir_name("907000_6454000_908000"), None);
        assert_eq!(TileId::from_dir_name("merged-map.png"), None);
    }
}
