//! The render step of a tile: its map from the LiDAR output and the vector
//! data.

use crate::cliffs::slopes::{create_slopes, write_slope_image};
use crate::config::Config;
use crate::contours::base_map::get_raw_contour_features;
use crate::contours::extract::create_raw_contours;
use crate::contours::{generate_contours_with_pullautin_algorithme, FormLineFeatures};
use crate::error::{CassiniError, Result, ResultContext};
use crate::files::{remove_artifacts, remove_shapefile_artifact};
use crate::geo::transform::RenderTransform;
use crate::map::features::MapFeature;
use crate::map::renderer::{render_map, RasterLayers};
use crate::ocad::export::OcadExport;
use crate::pipeline::options::RenderOptions;
use crate::raster::grid::Grid;
use crate::tile::{ShapefileArtifact, Stage, TileArtifacts, TileId};
use crate::vectors::{get_map_features_from_osm_file, get_map_features_from_osm_shapefiles};
use crate::vegetation::areas::get_vegetation_features;
use crate::{
    cliffs::features::get_cliff_features,
    cliffs::raster::render_cliffs,
    lidar::dem_with_buffer::read_dem_with_buffer,
    tile::Tile,
    vegetation::{base_map::write_vegetation_images, render_vegetation, VegetationRasters},
};
use image::RgbaImage;
use log::info;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Renders the tile to `full-map.png` from its filled DEM with buffer
/// (`dem_with_buffer.tif`, see [`crate::tile::Artifact::DemWithBuffer`]),
/// vegetation density rasters and vector data. Returns the map features to
/// export when the OCAD export is requested. For the base map of the OCAD
/// export, also writes the slope and vegetation images of the tile, and
/// returns the form lines whole and the contours every metre, but neither
/// the cliffs, boulders and boulder fields nor the vegetation areas, which
/// mappers redraw from them.
pub fn render_tile_map(
    tile: &Tile,
    neighbor_tiles: &[PathBuf],
    options: &RenderOptions,
    config: &Config,
) -> Result<Option<Vec<MapFeature>>> {
    let width = tile.max_x - tile.min_x;
    let height = tile.max_y - tile.min_y;
    if width <= 0 || height <= 0 {
        return Err(CassiniError::InvalidInput {
            message: format!("tile {} has a non-positive extent", TileId::from(tile)),
        });
    }

    let transform = RenderTransform::for_tile(tile, config);
    let export = options
        .ocad
        .as_ref()
        .map(|ocad| (ocad.export, ocad.simplify_tolerance));

    // Nothing of a previous render in the same directory may be left, not
    // even an optional layer that this run does not write.
    remove_render_step_files(&tile.artifacts())?;

    // The layers of the map are drawn once the features of the OCAD export
    // are vectorized, which needs more memory than anything else.
    let vegetation_rasters = VegetationRasters::read(tile, neighbor_tiles)?;
    let vegetation_features = match export {
        Some((OcadExport::Map, simplify_tolerance)) => get_vegetation_features(
            tile,
            &vegetation_rasters,
            config,
            &options.undergrowth_mode,
            simplify_tolerance,
        )?,
        Some((OcadExport::BaseMap, _)) => {
            write_vegetation_images(tile, &vegetation_rasters, config)?;
            vec![]
        }
        None => vec![],
    };

    let dem_with_buffer = read_dem_with_buffer(tile)?;
    let raw_contours = create_raw_contours(tile, &dem_with_buffer)?;
    create_slopes(tile, &dem_with_buffer)?;
    let slopes = Grid::<f32>::read_geotiff(&tile.artifacts().slopes())?;
    let relief_features = match export {
        Some((OcadExport::Map, simplify_tolerance)) => {
            get_cliff_features(tile, &slopes, &dem_with_buffer, config, simplify_tolerance)?
        }
        Some((OcadExport::BaseMap, simplify_tolerance)) => {
            write_slope_image(tile, &slopes)?;
            get_raw_contour_features(tile, &dem_with_buffer, simplify_tolerance)
        }
        None => vec![],
    };
    drop(dem_with_buffer);
    let cliffs_image = render_cliffs(tile, &slopes, &transform, config);
    drop(slopes);
    let formlines = match export {
        Some((OcadExport::BaseMap, _)) => FormLineFeatures::Whole,
        Some((OcadExport::Map, _)) | None => FormLineFeatures::KeptParts,
    };
    let (contours_image, contour_features) =
        generate_contours_with_pullautin_algorithme(tile, raw_contours, &transform, formlines)?;
    let vegetation_images = render_vegetation(
        tile,
        &vegetation_rasters,
        &transform,
        config,
        &options.undergrowth_mode,
    )?;
    drop(vegetation_rasters);

    let rasters = RasterLayers {
        vegetation: vegetation_images.vegetation,
        undergrowth: vegetation_images.undergrowth,
        contours: contours_image,
        cliffs: cliffs_image,
    };
    if options.debug_layers {
        write_raster_layers(&tile.artifacts(), &rasters)?;
    }

    info!("Tile {}. Rendering map to PNG", tile);

    let start = Instant::now();

    let osm_features = if let Some(shapefiles_dir) = &options.shapefiles_dir {
        get_map_features_from_osm_shapefiles(tile, shapefiles_dir, options.skip_520)?
    } else if !options.skip_vector {
        get_map_features_from_osm_file(tile, &tile.artifacts().osm(), options.skip_520)?
    } else {
        vec![]
    };

    render_map(tile, &transform, rasters, &osm_features)?;

    let world_file_path = tile.artifacts().full_map_pgw();
    transform
        .write_world_file(&world_file_path)
        .context(format!("could not create `{}`", world_file_path.display()))?;

    let duration = start.elapsed();

    info!("Tile {}. Map rendered to PNG in {:.1?}", tile, duration);

    if options.ocad.is_none() {
        return Ok(None);
    }

    let mut features = vegetation_features;
    features.extend(relief_features);
    features.extend(contour_features);
    features.extend(osm_features);
    Ok(Some(features))
}

/// Writes the raster layers of the map to their PNG files, for
/// `--debug-layers`.
fn write_raster_layers(artifacts: &TileArtifacts, rasters: &RasterLayers) -> Result<()> {
    let write = |image: &RgbaImage, path: &Path| {
        image
            .save(path)
            .context(format!("could not save `{}`", path.display()))
    };
    write(&rasters.vegetation, &artifacts.vegetation_png())?;
    if let Some(undergrowth) = &rasters.undergrowth {
        write(undergrowth, &artifacts.undergrowth_png())?;
    }
    write(&rasters.contours, &artifacts.contours_png())?;
    write(&rasters.cliffs, &artifacts.cliffs_png())
}

/// The files the render step writes, but its shapefiles. The filled DEM is
/// not one of them (see [`crate::tile::Artifact::DemWithBuffer`]).
pub fn render_step_files(artifacts: &TileArtifacts) -> Vec<PathBuf> {
    artifacts.paths(Stage::Render)
}

/// Removes the files the render step writes, leaving any other file in
/// place. The directories of its shapefiles can hold other files, which are
/// kept.
pub fn remove_render_step_files(artifacts: &TileArtifacts) -> Result<()> {
    remove_artifacts(&render_step_files(artifacts))?;
    for shapefile in ShapefileArtifact::ALL {
        remove_shapefile_artifact(&artifacts.shapefile(shapefile))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{remove_render_step_files, render_step_files, render_tile_map, RenderOptions};
    use crate::{
        config::Config,
        lidar::{
            generate_dem_and_vegetation_density_tiff_images_from_laz_file,
            test_tiles::{write_tile, POINTS},
            FilledDem, VegetationLayers,
        },
        tile::{ShapefileArtifact, Tile},
        vegetation::UndergrowthMode,
    };
    use std::{
        collections::BTreeSet,
        path::{Path, PathBuf},
    };

    /// The relative paths of the entries of `dir`, recursively.
    fn entries(dir: &Path) -> BTreeSet<String> {
        let mut paths = BTreeSet::new();
        let mut dirs = vec![dir.to_path_buf()];
        while let Some(current) = dirs.pop() {
            for entry in std::fs::read_dir(&current).unwrap() {
                let path = entry.unwrap().path();
                let relative = path.strip_prefix(dir).unwrap();
                paths.insert(relative.to_str().unwrap().replace('\\', "/"));
                if path.is_dir() {
                    dirs.push(path);
                }
            }
        }
        paths
    }

    #[test]
    fn the_render_step_replaces_only_its_own_files() {
        let dir = tempfile::tempdir().unwrap();
        let laz_path = dir.path().join("tile.laz");
        write_tile(&laz_path, 0.0, 100.0, &POINTS);
        let tile_id = generate_dem_and_vegetation_density_tiff_images_from_laz_file(
            &laz_path,
            None,
            dir.path(),
            VegetationLayers::Height,
            FilledDem::Write,
        )
        .unwrap();
        // Files of the user, in directories named as those of the render step.
        for name in [
            "contours/notes.txt",
            "formlines/formlines.qml",
            "shapes/roads.shp",
        ] {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, name).unwrap();
        }
        let before = entries(dir.path());
        let tile = Tile {
            lidar_dir_path: dir.path().to_path_buf(),
            render_dir_path: dir.path().to_path_buf(),
            min_x: tile_id.min_x,
            min_y: tile_id.min_y,
            max_x: tile_id.max_x,
            max_y: tile_id.max_y,
        };
        let options = RenderOptions {
            skip_vector: true,
            skip_520: false,
            undergrowth_mode: UndergrowthMode::Symbol406,
            debug_layers: false,
            shapefiles_dir: None,
            ocad: None,
        };

        // The second render replaces the output of the first.
        for _ in 0..2 {
            render_tile_map(&tile, &[], &options, &Config::default()).unwrap();
        }

        let after = entries(dir.path());
        let written: Vec<&String> = after.difference(&before).collect();
        assert!(written.contains(&&"full-map.png".to_owned()));
        let artifacts = tile.artifacts();
        let relative = |path: PathBuf| {
            path.strip_prefix(dir.path())
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/")
        };
        let listed: Vec<String> = render_step_files(&artifacts)
            .into_iter()
            .map(relative)
            .collect();
        let shapefiles: Vec<String> = ShapefileArtifact::ALL
            .into_iter()
            .map(|shapefile| relative(artifacts.shapefile(shapefile).with_extension("")))
            .collect();
        for path in &written {
            let is_listed = listed.contains(path)
                || shapefiles.iter().any(|shapefile| {
                    path.strip_prefix(shapefile.as_str())
                        .is_some_and(|extension| extension.starts_with('.'))
                        || shapefile.starts_with(&format!("{path}/"))
                });
            assert!(is_listed, "`{path}` is not a render step file");
        }
        remove_render_step_files(&artifacts).unwrap();
        assert_eq!(entries(dir.path()), before);
    }
}
