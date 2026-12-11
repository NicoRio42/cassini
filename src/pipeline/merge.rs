//! The merged map of a batch.

use image::{imageops, DynamicImage, ImageBuffer, Luma, Pixel, PixelWithColorType, Rgba};
use log::{info, warn};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use crate::{
    config::Config,
    error::{CassiniError, Result, ResultContext},
    geo::{
        transform::{PixelGrid, PixelRect, RenderTransform},
        world_file::{save_georeferenced_png, WorldFile},
    },
    map::{canvas::Canvas, features::Extent},
    tile::{BaseMapImage, Tile, TileWithNeighbors},
};

pub const MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT: i64 = 15_000;
pub const MERGED_MAP_PREFIX: &str = "merged-map";

/// A merged image, or a piece of it when it is too large.
struct Chunk {
    /// Its pixels, among those of the merged image.
    rect: PixelRect,
    /// The name of its files, without extension.
    name: String,
}

/// The chunks of at most [`MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT`] pixels a side
/// of the merged image of pixels `rect`, row by row: the image whole, named
/// `name`, or its pieces, named `<name>-1`, `<name>-2`...
fn chunks(rect: PixelRect, name: &str) -> Vec<Chunk> {
    let max_size = MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT;
    let (cols, rows) = (
        (rect.width() + max_size - 1) / max_size,
        (rect.height() + max_size - 1) / max_size,
    );
    let is_single_chunk = cols * rows == 1;
    (0..rows)
        .flat_map(|row| (0..cols).map(move |col| (row, col)))
        .map(|(row, col)| {
            let (left, top) = (rect.left + col * max_size, rect.top + row * max_size);
            Chunk {
                rect: PixelRect {
                    left,
                    top,
                    right: (left + max_size).min(rect.right),
                    bottom: (top + max_size).min(rect.bottom),
                },
                name: if is_single_chunk {
                    name.to_owned()
                } else {
                    format!("{name}-{}", row * cols + col + 1)
                },
            }
        })
        .collect()
}

/// The extent covering every tile of `tiles`, which must not be empty.
fn merged_extent(tiles: &[TileWithNeighbors]) -> Extent {
    tiles
        .iter()
        .map(|twn| Extent::of_tile(&twn.tile))
        .reduce(|merged, extent| Extent {
            min_x: merged.min_x.min(extent.min_x),
            min_y: merged.min_y.min(extent.min_y),
            max_x: merged.max_x.max(extent.max_x),
            max_y: merged.max_y.max(extent.max_y),
        })
        .expect("there are tiles to merge")
}

pub fn merge_maps(
    output_dir: &Path,
    tiles_with_neighbors: &[TileWithNeighbors],
    config: &Config,
) -> Result<()> {
    info!("Merging maps");
    let start = Instant::now();

    if tiles_with_neighbors.is_empty() {
        warn!("No map to merge.");
        return Ok(());
    }

    let extent = merged_extent(tiles_with_neighbors);
    let grid = PixelGrid::from_config(config);
    let merged_rect = grid.rect(extent.min_x, extent.min_y, extent.max_x, extent.max_y);
    let chunks = chunks(merged_rect, MERGED_MAP_PREFIX);

    info!(
        "Merged image: {}x{} px, split into {} chunk(s)",
        merged_rect.width(),
        merged_rect.height(),
        chunks.len()
    );

    for (chunk_index, chunk) in chunks.iter().enumerate() {
        let chunk_rect = chunk.rect;
        let (chunk_w, chunk_h) = (chunk_rect.width(), chunk_rect.height());
        let mut chunk_canvas = Canvas::new(chunk_w as i32, chunk_h as i32)?;

        for twn in tiles_with_neighbors {
            let tile_rect = RenderTransform::for_tile(&twn.tile, config).pixel_rect();
            if !tile_rect.intersects(&chunk_rect) {
                continue;
            }

            let map_path = twn.tile.artifacts().full_map_png();
            let mut map = Canvas::load_from(&map_path)?;
            // Another size would leave gaps or overlaps between the tiles.
            if (i64::from(map.width()), i64::from(map.height()))
                != (tile_rect.width(), tile_rect.height())
            {
                return Err(CassiniError::InvalidArtifact {
                    path: map_path,
                    message: format!(
                        "the map is {}x{} pixels, but {}x{} at {} DPI",
                        map.width(),
                        map.height(),
                        tile_rect.width(),
                        tile_rect.height(),
                        config.dpi_resolution
                    ),
                });
            }
            chunk_canvas.overlay(
                &mut map,
                (tile_rect.left - chunk_rect.left) as f32,
                (tile_rect.top - chunk_rect.top) as f32,
            );
        }

        let png_name = format!("{}.png", chunk.name);
        let png_path = output_dir.join(&png_name);
        chunk_canvas.save_as(&png_path)?;

        let world_file_path = output_dir.join(format!("{}.pgw", chunk.name));
        RenderTransform::new(grid, chunk_rect)
            .write_world_file(&world_file_path)
            .context(format!("could not create `{}`", world_file_path.display()))?;

        info!(
            "Saved chunk {}/{}: {} ({}x{} px)",
            chunk_index + 1,
            chunks.len(),
            png_name,
            chunk_w,
            chunk_h
        );
    }

    let duration = start.elapsed();
    info!("Map merged in {:.1?}", duration);
    Ok(())
}

/// Merges the `image` of the base map of `tiles` into images of at most
/// [`MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT`] pixels a side in `output_dir`,
/// `merged-map-<name>.png`, or `merged-map-<name>-<n>.png` when there are
/// several, with their world files, over the extent of the tiles. White
/// where no tile is for the slopes, transparent for the vegetation. Returns
/// their paths and extents.
pub fn merge_base_map_images(
    output_dir: &Path,
    tiles: &[TileWithNeighbors],
    image: BaseMapImage,
) -> Result<Vec<(PathBuf, Extent)>> {
    match image {
        BaseMapImage::Slopes => merge_images(
            output_dir,
            tiles,
            image,
            Luma([255]),
            DynamicImage::into_luma8,
        ),
        BaseMapImage::HighVegetation
        | BaseMapImage::MediumVegetation
        | BaseMapImage::LowVegetation => merge_images(
            output_dir,
            tiles,
            image,
            Rgba([0, 0, 0, 0]),
            DynamicImage::into_rgba8,
        ),
    }
}

/// [`merge_base_map_images`], of pixels `P`, `empty` where no tile is, the
/// images of the tiles being converted by `convert`.
fn merge_images<P>(
    output_dir: &Path,
    tiles: &[TileWithNeighbors],
    image: BaseMapImage,
    empty: P,
    convert: fn(DynamicImage) -> ImageBuffer<P, Vec<u8>>,
) -> Result<Vec<(PathBuf, Extent)>>
where
    P: Pixel<Subpixel = u8> + PixelWithColorType,
{
    let Some(first_tile) = tiles.first().map(|twn| &twn.tile) else {
        return Ok(vec![]);
    };

    info!("Merging the {} images of the base map", image.name());
    let start = Instant::now();

    let first_path = first_tile.artifacts().base_map_png(image);
    let (first_width, _) = image::image_dimensions(&first_path).context(format!(
        "could not read the size of `{}`",
        first_path.display()
    ))?;
    let pixel_size = (first_tile.max_x - first_tile.min_x) as f64 / f64::from(first_width);
    // The pixels of `extent`, from the north-west corner of the merged image.
    let extent = merged_extent(tiles);
    let pixel_rect = |of: &Extent| {
        let pixels = |meters: f64| (meters / pixel_size).round() as i64;
        PixelRect {
            left: pixels(of.min_x - extent.min_x),
            top: pixels(extent.max_y - of.max_y),
            right: pixels(of.max_x - extent.min_x),
            bottom: pixels(extent.max_y - of.min_y),
        }
    };

    let mut merged = vec![];
    for chunk in chunks(
        pixel_rect(&extent),
        &format!("{MERGED_MAP_PREFIX}-{}", image.name()),
    ) {
        let rect = chunk.rect;
        let mut chunk_image =
            ImageBuffer::from_pixel(rect.width() as u32, rect.height() as u32, empty);

        for twn in tiles {
            let tile_rect = pixel_rect(&Extent::of_tile(&twn.tile));
            if !tile_rect.intersects(&rect) {
                continue;
            }
            let tile_image = read_tile_image(&twn.tile, image, tile_rect, convert)?;
            imageops::replace(
                &mut chunk_image,
                &tile_image,
                tile_rect.left - rect.left,
                tile_rect.top - rect.top,
            );
        }

        let chunk_extent = Extent {
            min_x: extent.min_x + rect.left as f64 * pixel_size,
            min_y: extent.max_y - rect.bottom as f64 * pixel_size,
            max_x: extent.min_x + rect.right as f64 * pixel_size,
            max_y: extent.max_y - rect.top as f64 * pixel_size,
        };
        let png_path = output_dir.join(format!("{}.png", chunk.name));
        save_georeferenced_png(
            &chunk_image,
            WorldFile::from_north_west_corner(chunk_extent.min_x, chunk_extent.max_y, pixel_size),
            &png_path,
            &output_dir.join(format!("{}.pgw", chunk.name)),
        )?;
        merged.push((png_path, chunk_extent));
    }

    info!(
        "The {} images of the base map merged in {:.1?}",
        image.name(),
        start.elapsed()
    );
    Ok(merged)
}

/// The `image` of the base map of `tile`, converted by `convert`, which must
/// be the size of `rect`.
fn read_tile_image<P: Pixel<Subpixel = u8>>(
    tile: &Tile,
    image: BaseMapImage,
    rect: PixelRect,
    convert: fn(DynamicImage) -> ImageBuffer<P, Vec<u8>>,
) -> Result<ImageBuffer<P, Vec<u8>>> {
    let path = tile.artifacts().base_map_png(image);
    let tile_image =
        convert(image::open(&path).context(format!("could not read `{}`", path.display()))?);
    let (width, height) = tile_image.dimensions();
    // Another size would leave gaps or overlaps between the tiles.
    if (i64::from(width), i64::from(height)) != (rect.width(), rect.height()) {
        return Err(CassiniError::InvalidArtifact {
            path,
            message: format!(
                "the {} image is {width}x{height} pixels, but {}x{} are expected",
                image.name(),
                rect.width(),
                rect.height(),
            ),
        });
    }
    Ok(tile_image)
}

#[cfg(test)]
mod tests {
    use super::{chunks, merge_base_map_images, merge_maps, MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT};
    use crate::{
        config::Config,
        error::CassiniError,
        geo::transform::{PixelGrid, PixelRect, RenderTransform},
        tile::{BaseMapImage, Tile, TileWithNeighbors},
    };
    use image::{GrayImage, Luma, Rgba, RgbaImage};
    use std::path::PathBuf;

    #[test]
    fn merges_the_slope_images_and_georeferences_them() {
        let dir = tempfile::tempdir().unwrap();
        // Two 10 m tiles side by side and one north of the west one, of 2 m
        // pixels.
        let tiles: Vec<TileWithNeighbors> = [(1000, 2000, 10), (1010, 2000, 20), (1000, 2010, 30)]
            .into_iter()
            .map(|(min_x, min_y, value)| {
                let dir_path = dir.path().join(format!("{min_x}_{min_y}"));
                std::fs::create_dir(&dir_path).unwrap();
                GrayImage::from_pixel(5, 5, Luma([value]))
                    .save(dir_path.join("slopes.png"))
                    .unwrap();
                TileWithNeighbors {
                    laz_path: PathBuf::new(),
                    dem_path: None,
                    tile: Tile {
                        lidar_dir_path: dir_path.clone(),
                        render_dir_path: dir_path,
                        min_x,
                        min_y,
                        max_x: min_x + 10,
                        max_y: min_y + 10,
                    },
                    neighbors: vec![],
                }
            })
            .collect();

        let merged = merge_base_map_images(dir.path(), &tiles, BaseMapImage::Slopes).unwrap();

        assert_eq!(merged.len(), 1);
        let (path, extent) = &merged[0];
        assert_eq!(*path, dir.path().join("merged-map-slopes.png"));
        assert_eq!(
            (extent.min_x, extent.min_y, extent.max_x, extent.max_y),
            (1000.0, 2000.0, 1020.0, 2020.0)
        );
        let image = image::open(path).unwrap().into_luma8();
        assert_eq!(image.dimensions(), (10, 10));
        // North-west, north-east where no tile is, south-west, south-east.
        let corners = [(0, 0), (9, 0), (0, 9), (9, 9)].map(|(x, y)| image.get_pixel(x, y)[0]);
        assert_eq!(corners, [30, 255, 10, 20]);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("merged-map-slopes.pgw")).unwrap(),
            "2.0000000000\n0.0\n0.0\n-2.0000000000\n1001.000000\n2019.000000"
        );
    }

    #[test]
    fn merges_the_vegetation_images_transparent_where_no_tile_is() {
        let dir = tempfile::tempdir().unwrap();
        // Two 10 m tiles of 1 m pixels, south-west and north-east.
        let purple = Rgba([166, 38, 255, 100]);
        let tiles: Vec<TileWithNeighbors> = [(1000, 2000), (1010, 2010)]
            .into_iter()
            .map(|(min_x, min_y)| {
                let dir_path = dir.path().join(format!("{min_x}_{min_y}"));
                std::fs::create_dir(&dir_path).unwrap();
                let tile = Tile {
                    lidar_dir_path: dir_path.clone(),
                    render_dir_path: dir_path,
                    min_x,
                    min_y,
                    max_x: min_x + 10,
                    max_y: min_y + 10,
                };
                RgbaImage::from_pixel(10, 10, purple)
                    .save(tile.artifacts().base_map_png(BaseMapImage::LowVegetation))
                    .unwrap();
                TileWithNeighbors {
                    laz_path: PathBuf::new(),
                    dem_path: None,
                    tile,
                    neighbors: vec![],
                }
            })
            .collect();

        let merged =
            merge_base_map_images(dir.path(), &tiles, BaseMapImage::LowVegetation).unwrap();

        assert_eq!(merged.len(), 1);
        assert_eq!(
            merged[0].0,
            dir.path().join("merged-map-low-vegetation.png")
        );
        let image = image::open(&merged[0].0).unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (20, 20));
        // South-west and north-east, north-west and south-east.
        assert_eq!(*image.get_pixel(0, 19), purple);
        assert_eq!(*image.get_pixel(19, 0), purple);
        assert_eq!(image.get_pixel(0, 0)[3], 0);
        assert_eq!(image.get_pixel(19, 19)[3], 0);
    }

    #[test]
    fn splits_the_merged_images_in_chunks_of_at_most_the_maximum_size() {
        let max = MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT;
        let rect = |left, top, right, bottom| PixelRect {
            left,
            top,
            right,
            bottom,
        };

        let single = chunks(rect(10, -20, 10 + max, -20 + max), "merged-map");
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].name, "merged-map");
        assert_eq!(single[0].rect, rect(10, -20, 10 + max, -20 + max));

        let split = chunks(
            rect(10, -20, 10 + max + 1, -20 + 2 * max),
            "merged-map-slopes",
        );
        let names: Vec<&str> = split.iter().map(|chunk| chunk.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "merged-map-slopes-1",
                "merged-map-slopes-2",
                "merged-map-slopes-3",
                "merged-map-slopes-4"
            ]
        );
        // Row by row.
        assert_eq!(split[1].rect, rect(10 + max, -20, 10 + max + 1, -20 + max));
        assert_eq!(split[2].rect, rect(10, -20 + max, 10 + max, -20 + 2 * max));
    }

    #[test]
    fn merges_tiles_without_seams_and_georeferences_the_merged_map() {
        let dir = tempfile::tempdir().unwrap();
        // 125.98 pixels per 1 km tile, which truncated sizes and offsets
        // left a transparent column after.
        let config = Config {
            dpi_resolution: 32.0,
            ..Config::default()
        };
        let mut tiles = vec![];
        for column in 0..6 {
            for row in 0..2 {
                let (min_x, min_y) = (900_000 + column * 1000, 6_400_000 + row * 1000);
                let dir_path = dir.path().join(format!("{min_x}_{min_y}"));
                std::fs::create_dir(&dir_path).unwrap();
                let tile = Tile {
                    lidar_dir_path: dir_path.clone(),
                    render_dir_path: dir_path.clone(),
                    min_x,
                    min_y,
                    max_x: min_x + 1000,
                    max_y: min_y + 1000,
                };
                let transform = RenderTransform::for_tile(&tile, &config);
                RgbaImage::from_pixel(transform.width(), transform.height(), Rgba([0, 0, 0, 255]))
                    .save(dir_path.join("full-map.png"))
                    .unwrap();
                tiles.push(TileWithNeighbors {
                    laz_path: PathBuf::new(),
                    dem_path: None,
                    tile,
                    neighbors: vec![],
                });
            }
        }

        merge_maps(dir.path(), &tiles, &config).unwrap();

        let merged = image::open(dir.path().join("merged-map.png"))
            .unwrap()
            .into_rgba8();
        let grid = PixelGrid::from_config(&config);
        let rect = grid.rect(900_000.0, 6_400_000.0, 906_000.0, 6_402_000.0);
        assert_eq!(
            (i64::from(merged.width()), i64::from(merged.height())),
            (rect.width(), rect.height())
        );
        let transparent = merged.pixels().filter(|pixel| pixel[3] == 0).count();
        assert_eq!(transparent, 0);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("merged-map.pgw")).unwrap(),
            RenderTransform::new(grid, rect).world_file().to_string()
        );

        // A map of a former version, a pixel narrower.
        let map_path = tiles[3].tile.render_dir_path.join("full-map.png");
        let transform = RenderTransform::for_tile(&tiles[3].tile, &config);
        RgbaImage::new(transform.width() - 1, transform.height())
            .save(&map_path)
            .unwrap();
        let error = merge_maps(dir.path(), &tiles, &config).unwrap_err();
        assert!(
            matches!(&error, CassiniError::InvalidArtifact { path, .. } if *path == map_path),
            "{error}"
        );
    }
}
