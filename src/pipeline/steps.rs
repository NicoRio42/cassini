//! The steps that the single tile commands run: `process`, `lidar` and
//! `render`.

use crate::{
    config::{get_config, Config},
    error::{CassiniError, Result, ResultContext},
    files::check_not_an_artifact,
    lidar::dem_with_buffer::create_dem_with_buffer,
    lidar::{
        generate_dem_and_vegetation_density_tiff_images_from_laz_file, read_tile_id, FilledDem,
    },
    map::features::Extent,
    net::overpass::download_osm_file_if_missing,
    ocad::export::{get_base_map_backgrounds, write_ocd_file, OcadExport},
    pipeline::options::{RenderOptions, VegetationLayers},
    pipeline::render::{render_step_files, render_tile_map},
    tile::{get_extent_from_lidar_dir_path, Tile, TileArtifacts},
};
use std::{fs::create_dir_all, path::PathBuf};

/// A LiDAR file to process into a map, with `process`.
pub struct ProcessRequest {
    pub laz_path: PathBuf,
    /// The DEM to use instead of computing it from the ground points.
    pub dem_path: Option<PathBuf>,
    pub vegetation_layers: VegetationLayers,
    pub output_dir: PathBuf,
    pub options: RenderOptions,
    pub config_path: Option<PathBuf>,
}

/// A LiDAR file to process into rasters, with `lidar`.
pub struct LidarRequest {
    pub laz_path: PathBuf,
    /// The DEM to use instead of computing it from the ground points.
    pub dem_path: Option<PathBuf>,
    pub vegetation_layers: VegetationLayers,
    pub output_dir: PathBuf,
    /// A configuration to check, although the LiDAR step uses none, so that
    /// the same options work for `lidar` and `render`.
    pub config_path: Option<PathBuf>,
}

/// The LiDAR output of a tile to render, with `render`.
pub struct RenderRequest {
    pub input_dir: PathBuf,
    pub output_dir: PathBuf,
    /// The LiDAR output of the neighbouring tiles.
    pub neighbors: Vec<PathBuf>,
    pub options: RenderOptions,
    pub config_path: Option<PathBuf>,
}

/// Processes a LiDAR file into a map, as a tile alone.
pub fn process_single_tile(request: &ProcessRequest) -> Result<()> {
    let ProcessRequest {
        laz_path,
        dem_path,
        vegetation_layers,
        output_dir,
        options,
        config_path,
    } = request;
    let config = get_config(config_path.as_deref())?;

    // The render step replaces its own output, which must not be an input.
    let render_files =
        render_step_files(&TileArtifacts::in_dir(output_dir, read_tile_id(laz_path)?));
    for input in [Some(laz_path), dem_path.as_ref()].into_iter().flatten() {
        check_not_an_artifact(input, &render_files)?;
    }
    let extent = generate_dem_and_vegetation_density_tiff_images_from_laz_file(
        laz_path,
        dem_path.as_deref(),
        output_dir,
        *vegetation_layers,
        FilledDem::Write,
    )?;
    let tile = Tile {
        lidar_dir_path: output_dir.clone(),
        render_dir_path: output_dir.clone(),
        min_x: extent.min_x,
        min_y: extent.min_y,
        max_x: extent.max_x,
        max_y: extent.max_y,
    };

    if options.needs_osm_file() {
        download_osm_file_if_missing(&tile)?;
    }

    render_and_export_tile(&tile, &[], options, &config)
}

/// Processes a LiDAR file into the rasters the render step reads.
pub fn process_single_tile_lidar_step(request: &LidarRequest) -> Result<()> {
    if let Some(config_path) = &request.config_path {
        get_config(Some(config_path))?;
    }

    generate_dem_and_vegetation_density_tiff_images_from_laz_file(
        &request.laz_path,
        request.dem_path.as_deref(),
        &request.output_dir,
        request.vegetation_layers,
        FilledDem::Skip,
    )
    .map(|_| ())
}

/// Renders the LiDAR output of a tile into a map.
pub fn process_single_tile_render_step(request: &RenderRequest) -> Result<()> {
    let RenderRequest {
        input_dir,
        output_dir,
        neighbors,
        options,
        config_path,
    } = request;
    for neighbor in neighbors {
        if !neighbor.exists() {
            return Err(CassiniError::InvalidInput {
                message: format!("neighbor directory `{}` does not exist", neighbor.display()),
            });
        }
    }

    let config = get_config(config_path.as_deref())?;
    create_dir_all(output_dir).context(format!(
        "could not create render output directory `{}`",
        output_dir.display()
    ))?;

    let (min_x, min_y, max_x, max_y) = get_extent_from_lidar_dir_path(input_dir)?;

    let tile = Tile {
        lidar_dir_path: input_dir.clone(),
        render_dir_path: output_dir.clone(),
        min_x,
        min_y,
        max_x,
        max_y,
    };

    if options.needs_osm_file() {
        download_osm_file_if_missing(&tile)?;
    }

    create_dem_with_buffer(&tile, neighbors)?;
    render_and_export_tile(&tile, neighbors, options, &config)
}

/// Renders a single tile from its `dem_with_buffer.tif`, and exports it to
/// `full-map.ocd` when requested, with its slope and vegetation images as
/// background maps for the base map.
fn render_and_export_tile(
    tile: &Tile,
    neighbor_tiles: &[PathBuf],
    options: &RenderOptions,
    config: &Config,
) -> Result<()> {
    let features = render_tile_map(tile, neighbor_tiles, options, config)?;

    match (&options.ocad, features) {
        (Some(ocad), Some(features)) => {
            let backgrounds = match ocad.export {
                OcadExport::BaseMap => get_base_map_backgrounds(|image| {
                    Ok(vec![(
                        tile.artifacts().base_map_png(image),
                        Extent::of_tile(tile),
                    )])
                })?,
                OcadExport::Map => vec![],
            };
            write_ocd_file(tile, &ocad.template, &backgrounds, &features)
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::render_and_export_tile;
    use crate::{
        config::Config,
        lidar::{
            generate_dem_and_vegetation_density_tiff_images_from_laz_file,
            test_tiles::{write_tile_with_ground, MIN_X, MIN_Y, SIDE},
            FilledDem, VegetationLayers,
        },
        ocad::ocd::{
            tests::{background_map_file_names, read_objects},
            ObjectKind,
        },
        pipeline::options::{OcadArgs, OcadOptions, RenderOptions},
        tile::{BaseMapImage, Tile},
        vegetation::UndergrowthMode,
    };

    #[test]
    fn exports_the_base_map_of_a_tile_with_its_images_as_background_maps() {
        let dir = tempfile::tempdir().unwrap();
        let laz_path = dir.path().join("tile.laz");
        // Ground rising 0.35 m every metre to the north, under high
        // vegetation in the west half.
        let high_vegetation: Vec<(f64, f64, f64, u8)> = (0..5)
            .flat_map(|col| (0..10).map(move |row| (col as f64 + 0.5, row as f64 + 0.5, 125.0, 5)))
            .collect();
        write_tile_with_ground(
            &laz_path,
            (0.0, 0.0),
            |_, y| 100.2 + 0.35 * y,
            &high_vegetation,
        );
        let tile_id = generate_dem_and_vegetation_density_tiff_images_from_laz_file(
            &laz_path,
            None,
            dir.path(),
            VegetationLayers::Height,
            FilledDem::Write,
        )
        .unwrap();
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
            ocad: OcadOptions::load(&OcadArgs {
                ocad: true,
                ocad_template: None,
                ocad_simplify: 0.5,
                ocad_base_map: true,
            })
            .unwrap(),
        };

        render_and_export_tile(&tile, &[], &options, &Config::default()).unwrap();

        let artifacts = tile.artifacts();
        let size = |image| image::image_dimensions(artifacts.base_map_png(image)).unwrap();
        assert_eq!(size(BaseMapImage::Slopes), (20, 20));
        for image in [
            BaseMapImage::HighVegetation,
            BaseMapImage::MediumVegetation,
            BaseMapImage::LowVegetation,
        ] {
            assert_eq!(size(image), (10, 10), "{image:?}");
        }
        assert_eq!(
            std::fs::read_to_string(artifacts.base_map_pgw(BaseMapImage::Slopes)).unwrap(),
            format!(
                "0.5000000000\n0.0\n0.0\n-0.5000000000\n{:.6}\n{:.6}",
                MIN_X + 0.25,
                MIN_Y + SIDE - 0.25
            )
        );

        let bytes = std::fs::read(artifacts.full_map_ocd()).unwrap();
        assert_eq!(
            background_map_file_names(&bytes),
            [
                "low_vegetation.png",
                "medium_vegetation.png",
                "high_vegetation.png",
                "slopes.png"
            ]
        );
        let objects = read_objects(&bytes);
        let symbols: Vec<i32> = objects
            .iter()
            .map(|written| written.object.symbol)
            .collect();
        assert!(symbols.contains(&101002), "{symbols:?}");
        // No cliffs, boulders nor vegetation areas.
        assert!(objects
            .iter()
            .all(|written| written.object.kind == ObjectKind::Line));
    }
}
