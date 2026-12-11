//! The `batch` command: the LiDAR and render stages of every tile of a
//! directory, then their merged maps.

use crate::{
    config::Config,
    error::{CassiniError, Result, ResultContext},
    files::{is_input_file, remove_if_exists, GEOTIFF_EXTENSIONS, LAZ_EXTENSIONS},
    lidar::dem_with_buffer::{check_dem_with_buffer, create_dem_with_buffer},
    lidar::{
        read_tile_id, read_vegetation_layers, run_dem_pass, VegetationByHeightPass,
        VegetationLayers,
    },
    net::overpass::download_osm_file_if_missing,
    ocad::export::{
        get_base_map_backgrounds, get_batch_georeferencing, prepare_tile_for_merge,
        write_merged_ocd_file, OcadExport, MERGED_OCD_FILE_NAME,
    },
    ocad::ocd::{Georeferencing, OcdTemplate},
    pipeline::merge::{merge_base_map_images, merge_maps, MERGED_MAP_PREFIX},
    pipeline::options::RenderOptions,
    pipeline::render::{remove_render_step_files, render_tile_map},
    raster::grid::GridExtent,
    tile::{Artifact, Stage, Tile, TileId, TileWithNeighbors},
};
use log::{info, warn};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{create_dir_all, read_dir},
    num::NonZeroUsize,
    panic::{catch_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    thread,
};

/// A directory of LiDAR files to process into maps, with `batch`.
pub struct BatchRequest {
    pub input_dir: PathBuf,
    pub output_dir: PathBuf,
    /// The tiles processed in parallel.
    pub threads: NonZeroUsize,
    pub lidar_stage: LidarStage,
    pub options: RenderOptions,
    pub config: Config,
}

/// Whether a batch runs its LiDAR stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LidarStage {
    /// Run it, sorting the vegetation points into these layers.
    Run(VegetationLayers),
    /// Reuse the LiDAR output of the previous run (`--skip-lidar`).
    Reuse,
}

/// The OCAD export of a batch to a single merged file.
struct MergedOcadExport {
    template: Arc<OcdTemplate>,
    /// The tiles are exported in the coordinates of the merged file.
    georeferencing: Georeferencing,
    /// The merged slope and vegetation images are the background maps of the
    /// base map.
    export: OcadExport,
}

pub fn batch(request: BatchRequest) -> Result<()> {
    let BatchRequest {
        input_dir,
        output_dir,
        threads,
        lidar_stage,
        options,
        config,
    } = request;
    let (input_dir, output_dir) = (input_dir.as_path(), output_dir.as_path());

    // With `--skip-lidar`, the DEMs are the `dem.tif` files of the previous run.
    let tiles = get_tiles_with_neighbors(input_dir, output_dir, lidar_stage != LidarStage::Reuse)?;
    if tiles.is_empty() {
        return Err(CassiniError::InvalidInput {
            message: format!("no LAZ files were found in `{}`", input_dir.display()),
        });
    }
    create_dir_all(output_dir).context(format!(
        "could not create output directory `{}`",
        output_dir.display()
    ))?;
    if lidar_stage == LidarStage::Reuse {
        let ignored = geotiff_paths(input_dir)?.len();
        if ignored > 0 {
            warn!(
                "Ignoring the {ignored} GeoTIFF files of `{}` with `--skip-lidar`: the DEMs are \
                 those of the previous run",
                input_dir.display()
            );
        }
    }

    let ocad_export = options
        .ocad
        .as_ref()
        .map(|ocad| -> Result<MergedOcadExport> {
            Ok(MergedOcadExport {
                template: ocad.template.clone(),
                georeferencing: get_batch_georeferencing(&ocad.template, get_batch_extent(&tiles))?,
                export: ocad.export,
            })
        })
        .transpose()?;
    let merged_ocd_path = output_dir.join(MERGED_OCD_FILE_NAME);
    remove_if_exists(&merged_ocd_path).context(format!(
        "could not remove stale merged map `{}`",
        merged_ocd_path.display()
    ))?;

    // The LiDAR output that `--skip-lidar` reuses is checked before anything
    // is deleted.
    let reused_layers = match lidar_stage {
        LidarStage::Reuse => Some(check_previous_lidar_stage(&tiles)?),
        LidarStage::Run(_) => None,
    };
    cleanup_previous_run(&tiles, output_dir)?;
    if let Some(layers) = reused_layers {
        info!(
            "Reusing the LiDAR output of the previous run, with the vegetation layers by {}",
            layers.name()
        );
    }
    if let LidarStage::Run(layers) = lidar_stage {
        run_lidar_stage(&tiles, threads, layers)?;
    }

    if !options.skip_vector {
        for tile in tiles.iter() {
            download_osm_file_if_missing(&tile.tile)?;
        }
    }

    let seam_objects = run_stage(
        tiles.clone(),
        threads,
        Stage::Render,
        |tile: TileWithNeighbors| {
            info!("Tile {}. Rendering map", tile.tile);

            let features = render_tile_map(&tile.tile, &tile.neighbors, &options, &config)?;

            ocad_export
                .as_ref()
                .zip(features)
                .map(|(export, features)| {
                    prepare_tile_for_merge(&tile.tile, &export.georeferencing, &features)
                })
                .transpose()
        },
    )?;

    if let Some(export) = &ocad_export {
        let backgrounds = match export.export {
            OcadExport::BaseMap => {
                get_base_map_backgrounds(|image| merge_base_map_images(output_dir, &tiles, image))?
            }
            OcadExport::Map => vec![],
        };
        write_merged_ocd_file(
            output_dir,
            &export.template,
            &export.georeferencing,
            &backgrounds,
            tiles.iter().map(|tile| &tile.tile),
            seam_objects.into_iter().flatten().collect(),
        )?;
    }

    merge_maps(output_dir, &tiles, &config)?;

    Ok(())
}

/// Writes the LiDAR output of every tile, and the filled DEM of each
/// buffered tile, `dem_with_buffer.tif`, which needs the DEMs of its
/// neighbours: the DEM pass of every tile, then the filled DEMs and, in
/// `Height` mode, the vegetation passes above them.
fn run_lidar_stage(
    tiles: &[TileWithNeighbors],
    threads: NonZeroUsize,
    layers: VegetationLayers,
) -> Result<()> {
    // In `LidarClass` mode, the vegetation densities are computed in the same
    // pass over the points as the DEM.
    let dem_passes = run_stage(
        tiles.to_vec(),
        threads,
        Stage::Lidar,
        |tile: TileWithNeighbors| {
            info!("Tile {}. Generating raw rasters", tile.tile);

            let dem_pass = run_dem_pass(
                &tile.laz_path,
                tile.dem_path.as_deref(),
                &tile.tile.lidar_dir_path,
                layers,
            )?;
            Ok((tile, dem_pass.vegetation_by_height))
        },
    )?;

    // Every DEM is written, so each tile's can be mosaicked with its
    // neighbours'. The render stage reads `dem_with_buffer.tif`, so that the
    // vegetation heights and the contours and cliffs come from the same
    // filled DEM.
    run_stage(
        dem_passes,
        threads,
        Stage::Lidar,
        |(tile, vegetation_by_height): (TileWithNeighbors, Option<VegetationByHeightPass>)| {
            let dem_with_buffer = create_dem_with_buffer(&tile.tile, &tile.neighbors)?;
            if let Some(vegetation_by_height) = vegetation_by_height {
                vegetation_by_height.run(&dem_with_buffer)?;
            }
            Ok(())
        },
    )?;
    Ok(())
}

/// The files that the versions before 0.19.0, which ran PDAL and `ogr2ogr`,
/// wrote in the tile directories, and that nothing reads any more.
const PREVIOUS_VERSION_FILES: [&str; 6] = [
    "dem-low-resolution.tif",
    "high-vegetation.tif",
    "low-vegetation.tif",
    "medium-vegetation.tif",
    "pipeline.json",
    "shapes",
];

/// Removes the maps of the previous run, so that a run that fails leaves
/// none of them next to its own output: the render output of every tile,
/// which the render step also removes but only once it reaches the tile, and
/// the merged maps. Also removes the files of the versions before 0.19.0:
/// unlike the output directory of `process` and `lidar`, the tile
/// directories only hold what `batch` writes.
fn cleanup_previous_run(tiles: &[TileWithNeighbors], output_dir: &Path) -> Result<()> {
    for tile in tiles {
        let dir_path = &tile.tile.render_dir_path;
        remove_render_step_files(&tile.tile.artifacts())?;
        for name in PREVIOUS_VERSION_FILES {
            let path = dir_path.join(name);
            remove_if_exists(&path).context(format!(
                "could not remove the output of a previous version `{}`",
                path.display()
            ))?;
        }
    }

    let entries = read_dir(output_dir).context(format!(
        "could not read output directory `{}`",
        output_dir.display()
    ))?;
    for entry in entries {
        let entry = entry.context(format!(
            "could not read an entry in `{}`",
            output_dir.display()
        ))?;
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(MERGED_MAP_PREFIX)
        {
            std::fs::remove_file(entry.path()).context(format!(
                "could not remove stale merged map `{}`",
                entry.path().display()
            ))?;
        }
    }
    Ok(())
}

/// Fails unless every tile has the LiDAR output that `--skip-lidar` renders
/// from, before anything is deleted: that of a batch of Cassini 0.19.0 or
/// later, with its filled DEM. Returns how its vegetation densities were
/// sorted into layers.
fn check_previous_lidar_stage(tiles: &[TileWithNeighbors]) -> Result<VegetationLayers> {
    let mut problems = vec![];
    let mut failed_tiles = 0;
    let mut tile_layers = vec![];
    for tile in tiles {
        let problem_count = problems.len();
        match read_vegetation_layers(&tile.tile.lidar_dir_path) {
            Ok(Some(layers)) => tile_layers.push(layers),
            Ok(None) => problems.push(format!(
                "`{}` has no `{}`, which the LiDAR stage writes since Cassini 0.19.0",
                tile.tile.lidar_dir_path.display(),
                Artifact::VegetationLayers.file_name()
            )),
            Err(error) => problems.push(error.to_string()),
        }
        if let Err(error) = check_dem_with_buffer(&tile.tile) {
            problems.push(error.to_string());
        }
        if problems.len() > problem_count {
            failed_tiles += 1;
        }
    }
    if !problems.is_empty() {
        return Err(CassiniError::InvalidInput {
            message: format!(
                "`--skip-lidar` renders from the LiDAR output of the previous run, and {failed_tiles} \
                 of the {} tiles have none to reuse: {}. Run the batch once without `--skip-lidar`",
                tiles.len(),
                problems.join("; ")
            ),
        });
    }

    let layers = tile_layers[0];
    let by_height = tile_layers
        .iter()
        .filter(|&&layers| layers == VegetationLayers::Height)
        .count();
    if tile_layers.iter().any(|&other| other != layers) {
        return Err(CassiniError::InvalidInput {
            message: format!(
                "the previous run sorted the vegetation of {by_height} tiles by height and {} by \
                 LiDAR class. Run the batch once without `--skip-lidar`",
                tiles.len() - by_height
            ),
        });
    }
    Ok(layers)
}

/// An item processed by a batch stage, for a tile.
trait StageItem: Send {
    /// The tile, whose failures and panics are reported with its extent.
    fn tile(&self) -> &Tile;
}

impl StageItem for TileWithNeighbors {
    fn tile(&self) -> &Tile {
        &self.tile
    }
}

impl<T: Send> StageItem for (TileWithNeighbors, T) {
    fn tile(&self) -> &Tile {
        &self.0.tile
    }
}

/// Runs `process` on each of `items`, on `threads` worker threads that each
/// take the next item as soon as they are done with the previous one, and
/// returns the results in item order, or the failures of every item that
/// failed or panicked.
fn run_stage<I, T, F>(
    items: Vec<I>,
    threads: NonZeroUsize,
    stage: Stage,
    process: F,
) -> Result<Vec<T>>
where
    I: StageItem,
    T: Send,
    F: Fn(I) -> Result<T> + Sync,
{
    let worker_count = threads.get().min(items.len());
    let queue = Mutex::new(items.into_iter().enumerate());
    let mut results: Vec<(usize, Result<T>)> = thread::scope(|scope| {
        let workers: Vec<_> = (0..worker_count)
            .map(|_| {
                scope.spawn(|| {
                    let mut results = vec![];
                    loop {
                        // Not in a `while let` condition, whose temporaries,
                        // such as the lock, live until the end of the body.
                        let next = queue.lock().unwrap_or_else(PoisonError::into_inner).next();
                        let Some((index, item)) = next else {
                            return results;
                        };
                        results.push((index, process_item(item, stage, &process)));
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("the panics of the items are caught"))
            .collect()
    });
    results.sort_by_key(|(index, _)| *index);

    let mut values = Vec::with_capacity(results.len());
    let mut failures = vec![];
    for (_, result) in results {
        match result {
            Ok(value) => values.push(value),
            Err(error) => failures.push(error),
        }
    }
    if !failures.is_empty() {
        return Err(CassiniError::Batch {
            failure_count: failures.len(),
            failures,
        });
    }
    Ok(values)
}

/// Runs `process` on `item`, turning a panic into the failure of its tile, so
/// that the worker goes on with the next items.
fn process_item<I: StageItem, T>(
    item: I,
    stage: Stage,
    process: &impl Fn(I) -> Result<T>,
) -> Result<T> {
    let tile = TileId::from(item.tile());
    catch_unwind(AssertUnwindSafe(|| process(item))).unwrap_or_else(|payload| {
        Err(CassiniError::WorkerPanicked {
            stage,
            tile_suffix: CassiniError::tile_suffix(Some(tile)),
            message: panic_message(payload),
        })
    })
}

/// The extent covering every tile, as min x, min y, max x, max y.
fn get_batch_extent(tiles: &[TileWithNeighbors]) -> (i64, i64, i64, i64) {
    tiles.iter().fold(
        (i64::MAX, i64::MAX, i64::MIN, i64::MIN),
        |(min_x, min_y, max_x, max_y), tile| {
            (
                min_x.min(tile.tile.min_x),
                min_y.min(tile.tile.min_y),
                max_x.max(tile.tile.max_x),
                max_y.max(tile.tile.max_y),
            )
        },
    )
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown panic payload".to_owned()
    }
}

/// The tiles of the LAZ files of `input_dir`, with their DEM files from
/// `input_dir` if `use_dem_files` (see `find_dems`).
pub fn get_tiles_with_neighbors(
    input_dir: &Path,
    output_dir: &Path,
    use_dem_files: bool,
) -> Result<Vec<TileWithNeighbors>> {
    let paths = read_dir(input_dir).context(format!(
        "could not read input directory `{}`",
        input_dir.display()
    ))?;
    // Ordered, for the same merged map, OCAD file and logs on every run.
    let mut tiles_map = BTreeMap::<TileId, PathBuf>::new();

    for dir_entry in paths {
        let path = dir_entry
            .context(format!(
                "could not read an entry in `{}`",
                input_dir.display()
            ))?
            .path();

        if !is_input_file(&path, &LAZ_EXTENSIONS) {
            continue;
        }

        let tile = read_tile_id(&path)?;

        if let Some(previous) = tiles_map.insert(tile, path.clone()) {
            return Err(CassiniError::InvalidInput {
                message: format!(
                    "LiDAR files `{}` and `{}` have the same rounded extent",
                    previous.display(),
                    path.display()
                ),
            });
        }
    }
    warn_if_tile_sizes_differ(tiles_map.keys());

    let mut dems = if use_dem_files {
        let tile_ids: Vec<TileId> = tiles_map.keys().copied().collect();
        find_dems(input_dir, &tile_ids)?
    } else {
        HashMap::new()
    };

    let tiles = tiles_map
        .iter()
        .map(|(tile_id, laz_path)| {
            let dir_path = output_dir.join(tile_id.dir_name());
            let tile = Tile {
                lidar_dir_path: dir_path.clone(),
                render_dir_path: dir_path,
                min_x: tile_id.min_x,
                min_y: tile_id.min_y,
                max_x: tile_id.max_x,
                max_y: tile_id.max_y,
            };
            let neighbors = neighbor_tiles(tile_id)
                .filter(|neighbor| tiles_map.contains_key(neighbor))
                .map(|neighbor| output_dir.join(neighbor.dir_name()))
                .collect();

            TileWithNeighbors {
                laz_path: laz_path.clone(),
                dem_path: dems.remove(tile_id),
                tile,
                neighbors,
            }
        })
        .collect();

    Ok(tiles)
}

/// The offsets of the 8 neighbours of a tile, in tile sizes, clockwise from
/// the north.
const NEIGHBOR_OFFSETS: [(i64, i64); 8] = [
    (0, 1),
    (1, 1),
    (1, 0),
    (1, -1),
    (0, -1),
    (-1, -1),
    (-1, 0),
    (-1, 1),
];

/// The extents of the 8 tiles of the same size around `tile`.
fn neighbor_tiles(tile: &TileId) -> impl Iterator<Item = TileId> + '_ {
    let (width, height) = (tile.max_x - tile.min_x, tile.max_y - tile.min_y);
    NEIGHBOR_OFFSETS.iter().map(move |(x, y)| TileId {
        min_x: tile.min_x + x * width,
        min_y: tile.min_y + y * height,
        max_x: tile.max_x + x * width,
        max_y: tile.max_y + y * height,
    })
}

/// Warns when `tiles` are not all the same size: the neighbours of a tile
/// are the tiles of its size next to it, as on the grid of IGN's tiles, so
/// the maps of tiles of other sizes have seams.
fn warn_if_tile_sizes_differ<'a>(tiles: impl Iterator<Item = &'a TileId>) {
    let sizes: BTreeSet<(i64, i64)> = tiles
        .map(|tile| (tile.max_x - tile.min_x, tile.max_y - tile.min_y))
        .collect();
    if sizes.len() > 1 {
        warn!(
            "The tiles are not all the same size ({}). Only the tiles of the same size, next to \
             each other on the same grid, are mosaicked together, so the maps of the others may \
             show seams",
            sizes
                .iter()
                .map(|(width, height)| format!("{width} m × {height} m"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
}

/// The GeoTIFF files (`.tif` or `.tiff`, in any case) of `input_dir`, sorted,
/// without hidden files such as the `._*` files macOS writes on some drives.
fn geotiff_paths(input_dir: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = vec![];
    for dir_entry in read_dir(input_dir).context(format!(
        "could not read input directory `{}`",
        input_dir.display()
    ))? {
        let path = dir_entry
            .context(format!(
                "could not read an entry in `{}`",
                input_dir.display()
            ))?
            .path();
        if is_input_file(&path, &GEOTIFF_EXTENSIONS) {
            paths.push(path);
        }
    }
    // For the same errors and warnings whatever the directory order.
    paths.sort();
    Ok(paths)
}

/// The DEM of each of `tiles` that has one: the GeoTIFF file of `input_dir`
/// whose extent's centre is in the tile. Matching by extent rather than by
/// file name lets renamed files work, and IGN's DEM tiles, offset by a
/// quarter metre, match their LiDAR tiles.
///
/// A GeoTIFF file that is not a DEM in Lambert-93, such as an orthophoto, is
/// ignored with a warning, as is a DEM centred in no tile. Two DEMs centred
/// in the same tile are an error.
fn find_dems(input_dir: &Path, tiles: &[TileId]) -> Result<HashMap<TileId, PathBuf>> {
    let mut dems = HashMap::<TileId, PathBuf>::new();
    for dem_path in geotiff_paths(input_dir)? {
        let extent = match GridExtent::read_geotiff(&dem_path) {
            Ok(extent) => extent,
            Err(error) => {
                warn!(
                    "`{}` is not a DEM Cassini can read, ignoring it: {error}",
                    dem_path.display()
                );
                continue;
            }
        };
        let centre_x = (extent.min_x + extent.max_x()) / 2.0;
        let centre_y = (extent.min_y() + extent.max_y) / 2.0;
        let Some(&tile) = tiles.iter().find(|tile| {
            (tile.min_x as f64..tile.max_x as f64).contains(&centre_x)
                && (tile.min_y as f64..tile.max_y as f64).contains(&centre_y)
        }) else {
            warn!(
                "DEM `{}` is centred on ({centre_x}, {centre_y}), in no LiDAR tile, ignoring it",
                dem_path.display()
            );
            continue;
        };
        if let Some(previous) = dems.get(&tile) {
            return Err(CassiniError::InvalidInput {
                message: format!(
                    "DEMs `{}` and `{}` are both centred in tile {tile}",
                    previous.display(),
                    dem_path.display(),
                ),
            });
        }
        dems.insert(tile, dem_path);
    }

    if !dems.is_empty() {
        info!(
            "Using the DEMs of `{}` for {} of the {} tiles",
            input_dir.display(),
            dems.len(),
            tiles.len()
        );
        let mut without_dem: Vec<&TileId> = tiles
            .iter()
            .filter(|tile| !dems.contains_key(tile))
            .collect();
        if !without_dem.is_empty() {
            without_dem.sort_by_key(|tile| (tile.min_x, tile.min_y));
            warn!(
                "No DEM in `{}` for {} of the {} tiles, whose DEM is computed from the ground \
                 points instead: {}. The contours may show seams between the two kinds of DEM",
                input_dir.display(),
                without_dem.len(),
                tiles.len(),
                without_dem
                    .iter()
                    .map(|tile| tile.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    Ok(dems)
}

#[cfg(test)]
mod tests {
    use super::{
        batch, check_previous_lidar_stage, find_dems, get_tiles_with_neighbors, run_lidar_stage,
        run_stage, BatchRequest, LidarStage,
    };
    use crate::{
        config::Config,
        error::CassiniError,
        geo::transform::RenderTransform,
        lidar::dem_with_buffer::read_dem_with_buffer,
        lidar::{
            test_tiles::{
                counts_in, vegetation_counts, write_tile, write_tile_at, write_tile_with_ground,
                CELLS, MIN_X, MIN_Y, POINTS, SIDE,
            },
            VegetationLayers,
        },
        map::style::{WHITE, YELLOW},
        ocad::{
            export::get_batch_georeferencing,
            ocd::{
                tests::{background_map_file_names, read_objects},
                ObjectKind,
            },
        },
        pipeline::options::{OcadArgs, OcadOptions, RenderOptions},
        raster::grid::{Compression, Grid},
        tile::{Stage, Tile, TileId, TileWithNeighbors},
        vegetation::UndergrowthMode,
    };
    use std::{
        collections::HashMap,
        num::NonZeroUsize,
        path::{Path, PathBuf},
        sync::{Arc, Barrier},
        thread::current,
    };

    /// The 1 km tile with its south-west corner at (`min_x`, `min_y`).
    fn tile(min_x: i64, min_y: i64) -> TileId {
        TileId {
            min_x,
            min_y,
            max_x: min_x + 1000,
            max_y: min_y + 1000,
        }
    }

    /// Writes a 1 km DEM of 0.5 m cells to `path`, offset by a quarter metre
    /// from the tile with its south-west corner at (`min_x`, `min_y`), as
    /// IGN's are.
    fn write_dem(path: &Path, min_x: f64, min_y: f64) {
        Grid::new(
            min_x - 0.25,
            min_y + 1000.25,
            0.5,
            2000,
            2000,
            Some(-9999.0),
            0.0f32,
        )
        .write_geotiff(path, Compression::None)
        .unwrap();
    }

    #[test]
    fn finds_the_dems_of_the_tiles_containing_their_centre() {
        let dir = tempfile::tempdir().unwrap();
        let input_dir = dir.path();
        let tiles = [tile(0, 0), tile(1000, 0), tile(0, 1000)];
        // Names unrelated to the tiles, and upper case extensions.
        write_dem(&dir.path().join("b.TIF"), 0.0, 0.0);
        write_dem(&dir.path().join("a.tiff"), 1000.0, 0.0);
        // A DEM matching no tile, files that are not DEMs, and a hidden copy
        // of a DEM, as macOS writes them.
        write_dem(&dir.path().join("far.tif"), 5000.0, 0.0);
        std::fs::write(dir.path().join("notes.txt"), "not a DEM").unwrap();
        std::fs::create_dir(dir.path().join("folder.tif")).unwrap();
        std::fs::write(dir.path().join("broken.tif"), "not a GeoTIFF").unwrap();
        write_dem(&dir.path().join(".hidden.tif"), 0.0, 1000.0);

        assert_eq!(
            find_dems(input_dir, &tiles).unwrap(),
            HashMap::from([
                (tile(0, 0), dir.path().join("b.TIF")),
                (tile(1000, 0), dir.path().join("a.tiff")),
            ])
        );

        // Two DEMs for one tile.
        write_dem(&dir.path().join("c.tif"), 0.0, 0.0);
        let error = find_dems(input_dir, &[tile(0, 0)]).unwrap_err();
        assert!(matches!(error, CassiniError::InvalidInput { .. }));
        let message = error.to_string();
        assert!(
            message.contains("b.TIF") && message.contains("c.tif"),
            "{message}"
        );
    }

    /// Two adjacent 10 m tiles in `dir/in`, the first with its ground at
    /// 100 m and the vegetation points of `test_tiles::POINTS`, the second
    /// with its ground at 110 m only, west to east, with their output in
    /// `dir/out`.
    fn two_tiles(dir: &Path) -> Vec<TileWithNeighbors> {
        let input = dir.join("in");
        std::fs::create_dir(&input).unwrap();
        write_tile(&input.join("a.laz"), 0.0, 100.0, &POINTS);
        write_tile(&input.join("b.laz"), SIDE, 110.0, &[]);
        let output = dir.join("out");
        get_tiles_with_neighbors(&input, &output, true).unwrap()
    }

    #[test]
    fn reads_laz_files_in_any_case_and_skips_hidden_files() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in");
        std::fs::create_dir(&input).unwrap();
        write_tile(&input.join("a.LAZ"), 0.0, 100.0, &[]);
        // The AppleDouble file macOS writes next to `b.laz` on some drives.
        std::fs::write(input.join("._b.laz"), "not a LAZ file").unwrap();
        std::fs::create_dir(input.join("folder.laz")).unwrap();
        let output = dir.path().join("out");

        let tiles = get_tiles_with_neighbors(&input, &output, false).unwrap();

        let laz_paths: Vec<_> = tiles.iter().map(|tile| &tile.laz_path).collect();
        assert_eq!(laz_paths, [&input.join("a.LAZ")]);
    }

    /// The tile directories of `output`, by the name of their LAZ file in
    /// `input`.
    fn neighbor_names(
        tiles: &[TileWithNeighbors],
        input: &Path,
        output: &Path,
    ) -> Vec<(String, Vec<String>)> {
        let name_of_dir = |dir: &Path| {
            let tile = tiles
                .iter()
                .find(|tile| tile.tile.render_dir_path == dir)
                .unwrap();
            let name = tile.laz_path.strip_prefix(input).unwrap();
            name.to_str().unwrap().trim_end_matches(".laz").to_owned()
        };
        tiles
            .iter()
            .map(|tile| {
                assert!(tile.neighbors.iter().all(|dir| dir.starts_with(output)));
                (
                    name_of_dir(&tile.tile.render_dir_path),
                    tile.neighbors.iter().map(|dir| name_of_dir(dir)).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn the_neighbours_are_the_tiles_of_the_same_size_around_clockwise_from_the_north() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in");
        std::fs::create_dir(&input).unwrap();
        // A 3 × 2 block of tiles named by column and row.
        for col in 0..3 {
            for row in 0..2 {
                write_tile_at(
                    &input.join(format!("{col}{row}.laz")),
                    (col as f64 * SIDE, row as f64 * SIDE),
                    100.0,
                    &[],
                );
            }
        }
        let output = dir.path().join("out");

        let tiles = get_tiles_with_neighbors(&input, &output, false).unwrap();

        let expected = |name: &str, neighbors: &[&str]| {
            (
                name.to_owned(),
                neighbors.iter().map(|name| name.to_string()).collect(),
            )
        };
        assert_eq!(
            neighbor_names(&tiles, &input, &output),
            [
                expected("00", &["01", "11", "10"]),
                expected("01", &["11", "10", "00"]),
                expected("10", &["11", "21", "20", "00", "01"]),
                expected("11", &["21", "20", "10", "00", "01"]),
                expected("20", &["21", "10", "11"]),
                expected("21", &["20", "10", "11"]),
            ]
        );
    }

    #[test]
    fn the_workers_take_the_next_tile_when_they_are_free_and_go_on_after_a_panic() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in");
        std::fs::create_dir(&input).unwrap();
        for col in 0..5 {
            write_tile_at(
                &input.join(format!("{col}.laz")),
                (col as f64 * SIDE, 0.0),
                100.0,
                &[],
            );
        }
        let tiles = get_tiles_with_neighbors(&input, &dir.path().join("out"), false).unwrap();
        let min_x = |tile: &TileWithNeighbors| tile.tile.min_x;
        let slow_tile = min_x(&tiles[0]);
        // The first tile is held until the 4 others are done, all on the
        // second worker: with chunks, it would hold the 2 after it too.
        let done = Arc::new(Barrier::new(2));
        let workers = std::sync::Mutex::new(HashMap::new());

        let result = run_stage(
            tiles.clone(),
            NonZeroUsize::new(2).unwrap(),
            Stage::Render,
            |tile: TileWithNeighbors| {
                workers.lock().unwrap().insert(min_x(&tile), current().id());
                if min_x(&tile) == slow_tile {
                    done.wait();
                } else if tile.tile.min_x == min_x(&tiles[2]) {
                    panic!("broken tile");
                } else if tile.tile.min_x == min_x(&tiles[4]) {
                    done.wait();
                }
                Ok(min_x(&tile))
            },
        );

        let workers = workers.into_inner().unwrap();
        assert_eq!(workers.len(), 5);
        for tile in &tiles[2..] {
            assert_eq!(workers[&min_x(tile)], workers[&min_x(&tiles[1])]);
        }
        assert_ne!(workers[&slow_tile], workers[&min_x(&tiles[1])]);
        let CassiniError::Batch { failures, .. } = result.unwrap_err() else {
            panic!("expected the failures of the batch");
        };
        let messages: Vec<String> = failures.iter().map(|error| error.to_string()).collect();
        assert_eq!(
            messages,
            [format!(
                "worker panicked during map rendering for tile {}: broken tile",
                TileId::from(&tiles[2].tile)
            )]
        );

        // The results are in tile order.
        let values = run_stage(
            tiles.clone(),
            NonZeroUsize::new(3).unwrap(),
            Stage::Lidar,
            |tile| Ok(min_x(&tile)),
        )
        .unwrap();
        assert_eq!(values, tiles.iter().map(min_x).collect::<Vec<_>>());
    }

    #[test]
    fn lists_the_tiles_west_to_east_then_south_to_north_whatever_the_file_names() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in");
        std::fs::create_dir(&input).unwrap();
        for (name, offset) in [
            ("a", (2, 1)),
            ("b", (0, 1)),
            ("c", (1, 0)),
            ("d", (0, 0)),
            ("e", (2, 0)),
            ("f", (1, 1)),
        ] {
            write_tile_at(
                &input.join(format!("{name}.laz")),
                (offset.0 as f64 * SIDE, offset.1 as f64 * SIDE),
                100.0,
                &[],
            );
        }
        let output = dir.path().join("out");

        let tiles = get_tiles_with_neighbors(&input, &output, false).unwrap();

        let corners: Vec<(i64, i64)> = tiles
            .iter()
            .map(|tile| (tile.tile.min_x, tile.tile.min_y))
            .collect();
        let (x, y) = (MIN_X as i64, MIN_Y as i64);
        let side = SIDE as i64;
        assert_eq!(
            corners,
            [
                (x, y),
                (x, y + side),
                (x + side, y),
                (x + side, y + side),
                (x + 2 * side, y),
                (x + 2 * side, y + side),
            ]
        );
    }

    /// Runs a batch without vectors on the tiles of `dir/in`, to `dir/out`,
    /// which it creates.
    fn render_batch(dir: &Path, config: Config) -> PathBuf {
        render_batch_with_ocad(dir, config, None)
    }

    /// `render_batch`, with the OCAD export `ocad`.
    fn render_batch_with_ocad(dir: &Path, config: Config, ocad: Option<OcadOptions>) -> PathBuf {
        let output = dir.join("out");
        batch(BatchRequest {
            input_dir: dir.join("in"),
            output_dir: output.clone(),
            threads: NonZeroUsize::new(2).unwrap(),
            lidar_stage: LidarStage::Run(VegetationLayers::Height),
            options: RenderOptions {
                skip_vector: true,
                skip_520: false,
                undergrowth_mode: UndergrowthMode::None,
                debug_layers: false,
                shapefiles_dir: None,
                ocad,
            },
            config,
        })
        .unwrap();
        output
    }

    /// Four points 20 m above the ground in each cell of `columns`, in
    /// distinct 0.5 m voxels.
    fn high_vegetation(columns: std::ops::Range<usize>) -> Vec<(f64, f64, f64, u8)> {
        columns
            .flat_map(|col| (0..SIDE as usize).map(move |row| (col as f64, row as f64)))
            .flat_map(|(col, row)| {
                [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)]
                    .map(|(dx, dy)| (col + dx, row + dy, 120.0, 1))
            })
            .collect()
    }

    #[test]
    fn the_open_land_around_high_vegetation_reaches_across_tile_edges() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in");
        std::fs::create_dir(&input).unwrap();
        // High vegetation up to the east edge of the west tile, whose cells
        // next to the edge see the column of the east tile.
        write_tile(&input.join("a.laz"), 0.0, 101.0, &high_vegetation(6..10));
        write_tile(&input.join("b.laz"), SIDE, 101.0, &high_vegetation(0..1));
        let config = Config::default();

        let output = render_batch(dir.path(), config.clone());

        let merged = image::open(output.join("merged-map.png"))
            .unwrap()
            .into_rgba8();
        let tile_at = |min_x: f64| Tile {
            lidar_dir_path: PathBuf::new(),
            render_dir_path: PathBuf::new(),
            min_x: min_x as i64,
            min_y: MIN_Y as i64,
            max_x: (min_x + SIDE) as i64,
            max_y: (MIN_Y + SIDE) as i64,
        };
        let seam = RenderTransform::for_tile(&tile_at(MIN_X + SIDE), &config)
            .pixel_rect()
            .left
            - RenderTransform::for_tile(&tile_at(MIN_X), &config)
                .pixel_rect()
                .left;
        // The clearing of the high vegetation 0.5 m west of the edge reaches
        // about 1.6 m, or 3.8 pixels, east of it.
        let row = merged.height() / 2;
        for col in seam as u32..seam as u32 + 3 {
            assert_eq!(*merged.get_pixel(col, row), WHITE, "column {col}");
        }
    }

    #[test]
    fn exports_the_base_map_with_its_images_and_contours_joined_across_tiles() {
        // Ground rising 0.35 m every metre to the north, across two tiles west
        // to east: contours at 101, 102 and 103 m crossing their common edge,
        // under high vegetation in the west tile.
        let ground = |_: f64, y: f64| 100.2 + 0.35 * y;
        let high_vegetation: Vec<(f64, f64, f64, u8)> = high_vegetation(0..5)
            .into_iter()
            .map(|(x, y, _, classification)| (x, y, 125.0, classification))
            .collect();
        let export = |base_map: bool| {
            let dir = tempfile::tempdir().unwrap();
            let input = dir.path().join("in");
            std::fs::create_dir(&input).unwrap();
            write_tile_with_ground(&input.join("a.laz"), (0.0, 0.0), ground, &high_vegetation);
            write_tile_with_ground(&input.join("b.laz"), (SIDE, 0.0), ground, &[]);
            let ocad = OcadOptions::load(&OcadArgs {
                ocad: true,
                ocad_template: None,
                ocad_simplify: 0.5,
                ocad_base_map: base_map,
            })
            .unwrap();
            let template = ocad.as_ref().unwrap().template.clone();
            let output = render_batch_with_ocad(dir.path(), Config::default(), ocad);
            (dir, output, template)
        };

        // The map: vegetation areas, without the base map.
        let (_dir, output, _) = export(false);
        let bytes = std::fs::read(output.join("merged-map.ocd")).unwrap();
        assert!(background_map_file_names(&bytes).is_empty());
        let objects = read_objects(&bytes);
        assert!(objects
            .iter()
            .any(|written| written.object.kind == ObjectKind::Area));
        assert!(!objects
            .iter()
            .any(|written| [101002, 103002].contains(&written.object.symbol)));

        let (_dir, output, template) = export(true);
        for name in [
            "slopes",
            "high-vegetation",
            "medium-vegetation",
            "low-vegetation",
        ] {
            let png = output.join(format!("merged-map-{name}.png"));
            let expected = if name == "slopes" { (40, 20) } else { (20, 10) };
            assert_eq!(image::image_dimensions(&png).unwrap(), expected, "{name}");
            assert!(output.join(format!("merged-map-{name}.pgw")).exists());
        }
        let bytes = std::fs::read(output.join("merged-map.ocd")).unwrap();
        assert_eq!(
            background_map_file_names(&bytes),
            [
                "merged-map-low-vegetation.png",
                "merged-map-medium-vegetation.png",
                "merged-map-high-vegetation.png",
                "merged-map-slopes.png"
            ]
        );
        let objects = read_objects(&bytes);
        // No cliffs, boulders nor vegetation areas.
        assert!(objects
            .iter()
            .all(|written| written.object.kind == ObjectKind::Line));
        // The contours every metre, each joined across the common edge of the
        // tiles.
        let georeferencing = get_batch_georeferencing(
            &template,
            (
                MIN_X as i64,
                MIN_Y as i64,
                (MIN_X + 2.0 * SIDE) as i64,
                (MIN_Y + SIDE) as i64,
            ),
        )
        .unwrap();
        let (seam, _) = georeferencing.to_ocd(MIN_X + SIDE, MIN_Y).unwrap();
        let raw_contours: Vec<_> = objects
            .iter()
            .map(|written| &written.object)
            .filter(|object| object.symbol == 101002)
            .collect();
        let crossing = raw_contours
            .iter()
            .filter(|object| {
                object.points.iter().any(|point| point.x < seam)
                    && object.points.iter().any(|point| point.x > seam)
            })
            .count();
        assert_eq!(crossing, 3, "{} contours every metre", raw_contours.len());
        for object in &raw_contours {
            for end in [object.points.first(), object.points.last()] {
                assert_ne!(end.unwrap().x, seam, "a contour ends on the common edge");
            }
        }
    }

    #[test]
    fn the_merged_map_has_no_seam_between_the_tiles_at_any_dpi_resolution() {
        // Dense medium vegetation in every 1 m cell, on flat ground at 101 m,
        // away from any contour.
        let points: Vec<(f64, f64, f64, u8)> = (0..SIDE as usize)
            .flat_map(|col| (0..SIDE as usize).map(move |row| (col as f64, row as f64)))
            .flat_map(|(col, row)| {
                (0..36).map(move |i| {
                    let (dx, dy) = ((i % 6) as f64, (i / 6) as f64);
                    (col + 0.05 + 0.15 * dx, row + 0.05 + 0.15 * dy, 103.0, 1)
                })
            })
            .collect();
        // At 210 and 940 DPI, vegetation cells of fixed pixel size left the
        // last column or row of some of these tiles uncovered.
        for dpi in [210.0, 300.0, 600.0, 940.0] {
            let dir = tempfile::tempdir().unwrap();
            let input = dir.path().join("in");
            std::fs::create_dir(&input).unwrap();
            for (col, row) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                write_tile_at(
                    &input.join(format!("{col}_{row}.laz")),
                    (col as f64 * SIDE, row as f64 * SIDE),
                    101.0,
                    &points,
                );
            }
            let output = render_batch(
                dir.path(),
                Config {
                    dpi_resolution: dpi,
                    ..Config::default()
                },
            );

            let merged = image::open(output.join("merged-map.png"))
                .unwrap()
                .into_rgba8();
            let uncovered = merged
                .enumerate_pixels()
                .filter(|(_, _, pixel)| pixel[3] != 255 || **pixel == YELLOW)
                .map(|(x, y, _)| (x, y))
                .collect::<Vec<_>>();
            assert!(
                uncovered.is_empty(),
                "{dpi} DPI, {}x{} px: {} pixels without vegetation, from {:?}",
                merged.width(),
                merged.height(),
                uncovered.len(),
                uncovered.first()
            );
        }
    }

    #[test]
    fn the_lidar_stage_takes_the_heights_above_the_dems_filled_with_the_neighbours() {
        let dir = tempfile::tempdir().unwrap();
        let tiles = two_tiles(dir.path());
        let [low, medium, high] = CELLS;
        for (layers, expected) in [
            (
                VegetationLayers::Height,
                counts_in([Some(low), Some(medium), Some(high)]),
            ),
            // The unclassified point is not low vegetation by class.
            (
                VegetationLayers::LidarClass,
                counts_in([None, Some(high), Some(medium)]),
            ),
        ] {
            run_lidar_stage(&tiles, NonZeroUsize::MIN, layers).unwrap();
            assert_eq!(check_previous_lidar_stage(&tiles).unwrap(), layers);
            assert_eq!(vegetation_counts(&tiles[0].tile.lidar_dir_path), expected);
            assert_eq!(
                vegetation_counts(&tiles[1].tile.lidar_dir_path),
                counts_in([None; 3])
            );

            // Each filled DEM holds the ground of both tiles.
            for tile in &tiles {
                let dem = read_dem_with_buffer(&tile.tile).unwrap();
                let elevation = |x: f64, y: f64| {
                    dem.get(
                        ((x - dem.min_x) / dem.resolution) as usize,
                        ((dem.max_y - y) / dem.resolution) as usize,
                    )
                };
                assert_eq!(elevation(MIN_X + 5.0, MIN_Y + 5.0), 100.0);
                assert_eq!(elevation(MIN_X + SIDE + 5.0, MIN_Y + 5.0), 110.0);
            }
        }
    }

    #[test]
    fn skip_lidar_needs_the_lidar_output_of_a_batch_since_0_19_for_every_tile() {
        let dir = tempfile::tempdir().unwrap();
        let tiles = two_tiles(dir.path());
        run_lidar_stage(
            &tiles,
            NonZeroUsize::new(2).unwrap(),
            VegetationLayers::Height,
        )
        .unwrap();
        let (a, b) = (&tiles[0].tile, &tiles[1].tile);
        let marker = |tile: &Tile| tile.artifacts().vegetation_layers();
        let filled_dem = |tile: &Tile| tile.artifacts().dem_with_buffer();
        let check = |expected: &[&str]| {
            let message = check_previous_lidar_stage(&tiles).unwrap_err().to_string();
            for expected in expected {
                assert!(message.contains(expected), "{message}");
            }
        };
        let b_dir = b.lidar_dir_path.display().to_string();

        // The LiDAR output of a batch before 0.19.0, whose render stage
        // wrote the filled DEM.
        std::fs::remove_file(marker(b)).unwrap();
        check(&["1 of the 2 tiles", &b_dir, "0.19.0"]);

        // The filled DEM of another tile, or none.
        std::fs::write(marker(b), "height").unwrap();
        std::fs::copy(filled_dem(a), filled_dem(b)).unwrap();
        check(&["1 of the 2 tiles", &b_dir, "is not the filled DEM of tile"]);
        std::fs::remove_file(filled_dem(b)).unwrap();
        check(&["1 of the 2 tiles", &b_dir, "does not exist"]);

        // Vegetation layers sorted differently.
        run_lidar_stage(
            &tiles,
            NonZeroUsize::new(2).unwrap(),
            VegetationLayers::Height,
        )
        .unwrap();
        std::fs::write(marker(a), "lidar-class").unwrap();
        check(&["1 tiles by height and 1 by LiDAR class"]);

        std::fs::write(marker(a), "height").unwrap();
        assert_eq!(
            check_previous_lidar_stage(&tiles).unwrap(),
            VegetationLayers::Height
        );
    }
}
