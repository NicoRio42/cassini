//! The tiles, and the files the stages of the pipeline write in their
//! directories.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::{CassiniError, Result, ResultContext, Stage, TileId};

/// A file that a stage of the pipeline writes in a tile directory, read by
/// the next stage or by a later run (`batch --skip-lidar`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Artifact {
    /// The extent of the tile, written last by the LiDAR stage.
    Extent,
    /// The DEM of the tile, without buffer.
    Dem,
    /// The low, medium and high vegetation densities of the tile.
    LowVegetation,
    MediumVegetation,
    HighVegetation,
    /// How the vegetation densities were sorted into layers, with the
    /// `VegetationLayers` value name. The versions before 0.19.0 do not
    /// write it.
    VegetationLayers,
    /// The filled DEM of the buffered tile, in the render directory. The
    /// LiDAR stage of `process` and `batch` writes it, and the `render`
    /// command from the neighbours it is given. The render step reads it,
    /// and `--skip-lidar` reuses it.
    DemWithBuffer,
    /// The 2 m DEM of the buffered tile that the contours are extracted from.
    Dem2mWithBuffer,
    /// The slopes of the filled DEM of the buffered tile, in degrees.
    Slopes,
    /// The vegetation densities of the buffered tile.
    LowVegetationWithBuffer,
    MediumVegetationWithBuffer,
    HighVegetationWithBuffer,
    /// The raster layers of the map.
    VegetationPng,
    UndergrowthPng,
    ContoursPng,
    CliffsPng,
    /// The map of the tile and its world file.
    FullMapPng,
    FullMapPgw,
    /// The OCAD export of a tile processed alone.
    FullMapOcd,
    /// The objects of a tile of a batch that merging leaves unchanged, until
    /// the merged OCAD file is written.
    OcadObjects,
}

impl Artifact {
    pub const ALL: [Self; 20] = [
        Self::Extent,
        Self::Dem,
        Self::LowVegetation,
        Self::MediumVegetation,
        Self::HighVegetation,
        Self::VegetationLayers,
        Self::DemWithBuffer,
        Self::Dem2mWithBuffer,
        Self::Slopes,
        Self::LowVegetationWithBuffer,
        Self::MediumVegetationWithBuffer,
        Self::HighVegetationWithBuffer,
        Self::VegetationPng,
        Self::UndergrowthPng,
        Self::ContoursPng,
        Self::CliffsPng,
        Self::FullMapPng,
        Self::FullMapPgw,
        Self::FullMapOcd,
        Self::OcadObjects,
    ];

    pub const fn file_name(self) -> &'static str {
        match self {
            Self::Extent => "extent.txt",
            Self::Dem => "dem.tif",
            Self::LowVegetation => "low_vegetation.tif",
            Self::MediumVegetation => "medium_vegetation.tif",
            Self::HighVegetation => "high_vegetation.tif",
            Self::VegetationLayers => "vegetation_layers.txt",
            Self::DemWithBuffer => "dem_with_buffer.tif",
            Self::Dem2mWithBuffer => "dem_2m_with_buffer.tif",
            Self::Slopes => "slopes.tif",
            Self::LowVegetationWithBuffer => "low_vegetation_with_buffer.tif",
            Self::MediumVegetationWithBuffer => "medium_vegetation_with_buffer.tif",
            Self::HighVegetationWithBuffer => "high_vegetation_with_buffer.tif",
            Self::VegetationPng => "vegetation.png",
            Self::UndergrowthPng => "undergrowth.png",
            Self::ContoursPng => "contours.png",
            Self::CliffsPng => "cliffs.png",
            Self::FullMapPng => "full-map.png",
            Self::FullMapPgw => "full-map.pgw",
            Self::FullMapOcd => "full-map.ocd",
            Self::OcadObjects => "ocad-objects.bin",
        }
    }

    /// The stage that writes it, and removes it before running again so that
    /// none of its previous output is left.
    pub const fn stage(self) -> Stage {
        match self {
            Self::Extent
            | Self::Dem
            | Self::LowVegetation
            | Self::MediumVegetation
            | Self::HighVegetation
            | Self::VegetationLayers
            | Self::DemWithBuffer => Stage::Lidar,
            Self::Dem2mWithBuffer
            | Self::Slopes
            | Self::LowVegetationWithBuffer
            | Self::MediumVegetationWithBuffer
            | Self::HighVegetationWithBuffer
            | Self::VegetationPng
            | Self::UndergrowthPng
            | Self::ContoursPng
            | Self::CliffsPng
            | Self::FullMapPng
            | Self::FullMapPgw
            | Self::FullMapOcd
            | Self::OcadObjects => Stage::Render,
        }
    }

    /// Whether it is in the render directory of the tile, rather than in its
    /// LiDAR directory.
    const fn is_in_render_dir(self) -> bool {
        !matches!(self.stage(), Stage::Lidar) || matches!(self, Self::DemWithBuffer)
    }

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

    /// The names of the files that `stage` writes.
    pub fn file_names(stage: Stage) -> Vec<&'static str> {
        Self::ALL
            .into_iter()
            .filter(|artifact| artifact.stage() == stage)
            .map(Self::file_name)
            .collect()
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

    /// Its path relative to the render directory, without extension.
    pub fn path_without_extension(self) -> String {
        format!("{}/{}", self.name(), self.name())
    }

    /// The paths of every shapefile, relative to the render directory and
    /// without extension.
    pub fn paths_without_extension() -> Vec<String> {
        Self::ALL
            .into_iter()
            .map(Self::path_without_extension)
            .collect()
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
        TileArtifacts { tile: self }
    }
}

/// The paths of the files of a tile, in its LiDAR and render directories.
#[derive(Clone, Copy)]
pub struct TileArtifacts<'a> {
    tile: &'a Tile,
}

impl TileArtifacts<'_> {
    pub fn path(&self, artifact: Artifact) -> PathBuf {
        let dir = if artifact.is_in_render_dir() {
            &self.tile.render_dir_path
        } else {
            &self.tile.lidar_dir_path
        };
        dir.join(artifact.file_name())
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
        self.tile
            .render_dir_path
            .join(osm_file_name(&TileId::from(self.tile)))
    }

    /// The directory of the shapefile, created by the stage that writes it.
    pub fn shapefile_dir(&self, shapefile: ShapefileArtifact) -> PathBuf {
        self.tile.render_dir_path.join(shapefile.name())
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
    let extent_file_path = lidar_dir_path.join(Artifact::Extent.file_name());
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
        let names: HashSet<&str> = Artifact::ALL.into_iter().map(Artifact::file_name).collect();
        assert_eq!(names.len(), Artifact::ALL.len());
        let mut shapefiles: Vec<&str> = ShapefileArtifact::ALL
            .into_iter()
            .map(ShapefileArtifact::name)
            .collect();
        shapefiles.dedup();
        assert_eq!(shapefiles.len(), ShapefileArtifact::ALL.len());
    }

    #[test]
    fn the_stage_lists_split_the_artifacts() {
        let lidar = Artifact::file_names(Stage::Lidar);
        let render = Artifact::file_names(Stage::Render);
        assert_eq!(lidar.len() + render.len(), Artifact::ALL.len());
        assert!(lidar.contains(&"dem_with_buffer.tif"));
        assert!(render.contains(&"full-map.png"));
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
    }
}
