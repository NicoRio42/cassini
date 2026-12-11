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
        world_file::WorldFile,
    },
    map::{canvas::Canvas, features::Extent},
    tile::{BaseMapImage, Tile, TileWithNeighbors},
};

pub const MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT: i64 = 15_000;

/// The start of the names of the merged maps and of their world files, in
/// the output directory of the batch.
pub const MERGED_MAP_PREFIX: &str = "merged-map";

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

    let first_tile = &tiles_with_neighbors[0].tile;

    let mut min_x = first_tile.min_x;
    let mut min_y = first_tile.min_y;
    let mut max_x = first_tile.max_x;
    let mut max_y = first_tile.max_y;

    for tile in tiles_with_neighbors {
        if tile.tile.min_x < min_x {
            min_x = tile.tile.min_x;
        }
        if tile.tile.min_y < min_y {
            min_y = tile.tile.min_y;
        }
        if tile.tile.max_x > max_x {
            max_x = tile.tile.max_x;
        }
        if tile.tile.max_y > max_y {
            max_y = tile.tile.max_y;
        }
    }

    let grid = PixelGrid::from_config(config);
    let merged_rect = grid.rect(min_x as f64, min_y as f64, max_x as f64, max_y as f64);
    let total_width = merged_rect.width();
    let total_height = merged_rect.height();

    let cols =
        (total_width + MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT - 1) / MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT;
    let rows =
        (total_height + MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT - 1) / MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT;
    let num_chunks = cols * rows;
    let is_single_chunk = num_chunks == 1;

    info!(
        "Merged image: {}x{} px, split into {} chunk(s) ({}x{} grid)",
        total_width, total_height, num_chunks, cols, rows
    );

    let mut chunk_index = 0;

    for row in 0..rows {
        for col in 0..cols {
            chunk_index += 1;

            // The pixels of this chunk on the grid of the tiles.
            let left = merged_rect.left + col * MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT;
            let top = merged_rect.top + row * MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT;
            let chunk = RenderTransform::new(
                grid,
                PixelRect {
                    left,
                    top,
                    right: (left + MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT).min(merged_rect.right),
                    bottom: (top + MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT).min(merged_rect.bottom),
                },
            );
            let chunk_rect = chunk.pixel_rect();
            let chunk_w = chunk_rect.width();
            let chunk_h = chunk_rect.height();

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

            let (png_name, pgw_name) = if is_single_chunk {
                (
                    format!("{MERGED_MAP_PREFIX}.png"),
                    format!("{MERGED_MAP_PREFIX}.pgw"),
                )
            } else {
                (
                    format!("{MERGED_MAP_PREFIX}-{chunk_index}.png"),
                    format!("{MERGED_MAP_PREFIX}-{chunk_index}.pgw"),
                )
            };

            let png_path = output_dir.join(&png_name);
            chunk_canvas.save_as(&png_path)?;

            let world_file_path = output_dir.join(&pgw_name);
            chunk
                .write_world_file(&world_file_path)
                .context(format!("could not create `{}`", world_file_path.display()))?;

            info!(
                "Saved chunk {}/{}: {} ({}x{} px)",
                chunk_index, num_chunks, png_name, chunk_w, chunk_h
            );
        }
    }

    let duration = start.elapsed();
    info!("Map merged in {:.1?}", duration);
    Ok(())
}

/// Merges the `image` of the base map of `tiles` into images of at most
/// [`MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT`] pixels a side in `output_dir`,
/// `merged-map-<name>.png`, or `merged-map-<name>-<n>.png` when there are
/// several, with their world files, over `extent` (min x, min y, max x,
/// max y). White where no tile is for the slopes, transparent for the
/// vegetation. Returns their paths and extents.
pub fn merge_base_map_images(
    output_dir: &Path,
    tiles: &[TileWithNeighbors],
    extent: (i64, i64, i64, i64),
    image: BaseMapImage,
) -> Result<Vec<(PathBuf, Extent)>> {
    match image {
        BaseMapImage::Slopes => merge_images(
            output_dir,
            tiles,
            extent,
            image,
            Luma([255]),
            DynamicImage::into_luma8,
        ),
        BaseMapImage::HighVegetation
        | BaseMapImage::MediumVegetation
        | BaseMapImage::LowVegetation => merge_images(
            output_dir,
            tiles,
            extent,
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
    (min_x, min_y, max_x, max_y): (i64, i64, i64, i64),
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
    let pixels = |meters: i64| (meters as f64 / pixel_size).round() as u32;

    let (total_width, total_height) = (pixels(max_x - min_x), pixels(max_y - min_y));
    let max_size = MAX_MERGED_PIXEL_WIDTH_AND_HEIGHT as u32;
    let (cols, rows) = (
        total_width.div_ceil(max_size),
        total_height.div_ceil(max_size),
    );
    let is_single_chunk = cols * rows == 1;

    let mut merged = vec![];
    for row in 0..rows {
        for col in 0..cols {
            let (left, top) = (col * max_size, row * max_size);
            let width = max_size.min(total_width - left);
            let height = max_size.min(total_height - top);
            let mut chunk = ImageBuffer::from_pixel(width, height, empty);

            for twn in tiles {
                let tile = &twn.tile;
                let tile_left = pixels(tile.min_x - min_x);
                let tile_top = pixels(max_y - tile.max_y);
                let (tile_width, tile_height) = (
                    pixels(tile.max_x - tile.min_x),
                    pixels(tile.max_y - tile.min_y),
                );
                if tile_left >= left + width
                    || tile_left + tile_width <= left
                    || tile_top >= top + height
                    || tile_top + tile_height <= top
                {
                    continue;
                }
                let tile_image = read_tile_image(tile, image, (tile_width, tile_height), convert)?;
                imageops::replace(
                    &mut chunk,
                    &tile_image,
                    i64::from(tile_left) - i64::from(left),
                    i64::from(tile_top) - i64::from(top),
                );
            }

            let name = if is_single_chunk {
                format!("{MERGED_MAP_PREFIX}-{}", image.name())
            } else {
                format!(
                    "{MERGED_MAP_PREFIX}-{}-{}",
                    image.name(),
                    row * cols + col + 1
                )
            };
            let png_path = output_dir.join(format!("{name}.png"));
            chunk
                .save(&png_path)
                .context(format!("could not save `{}`", png_path.display()))?;

            let extent = Extent {
                min_x: min_x as f64 + f64::from(left) * pixel_size,
                min_y: max_y as f64 - f64::from(top + height) * pixel_size,
                max_x: min_x as f64 + f64::from(left + width) * pixel_size,
                max_y: max_y as f64 - f64::from(top) * pixel_size,
            };
            let world_file = WorldFile {
                pixel_size,
                center_x: extent.min_x + pixel_size / 2.0,
                center_y: extent.max_y - pixel_size / 2.0,
            };
            let pgw_path = output_dir.join(format!("{name}.pgw"));
            world_file
                .write(&pgw_path)
                .context(format!("could not create `{}`", pgw_path.display()))?;

            merged.push((png_path, extent));
        }
    }

    info!(
        "The {} images of the base map merged in {:.1?}",
        image.name(),
        start.elapsed()
    );
    Ok(merged)
}

/// The `image` of the base map of `tile`, converted by `convert`, which must
/// be `size` pixels.
fn read_tile_image<P: Pixel<Subpixel = u8>>(
    tile: &Tile,
    image: BaseMapImage,
    size: (u32, u32),
    convert: fn(DynamicImage) -> ImageBuffer<P, Vec<u8>>,
) -> Result<ImageBuffer<P, Vec<u8>>> {
    let path = tile.artifacts().base_map_png(image);
    let tile_image =
        convert(image::open(&path).context(format!("could not read `{}`", path.display()))?);
    if tile_image.dimensions() != size {
        return Err(CassiniError::InvalidArtifact {
            path,
            message: format!(
                "the {} image is {}x{} pixels, but {}x{} are expected",
                image.name(),
                tile_image.width(),
                tile_image.height(),
                size.0,
                size.1
            ),
        });
    }
    Ok(tile_image)
}

#[cfg(test)]
mod tests {
    use super::{merge_base_map_images, merge_maps};
    use crate::{
        config::Config,
        error::CassiniError,
        geo::transform::{PixelGrid, RenderTransform},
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

        let merged = merge_base_map_images(
            dir.path(),
            &tiles,
            (1000, 2000, 1020, 2020),
            BaseMapImage::Slopes,
        )
        .unwrap();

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
        // A 10 m tile of 1 m pixels, west of where no tile is.
        let tile = Tile {
            lidar_dir_path: dir.path().to_path_buf(),
            render_dir_path: dir.path().to_path_buf(),
            min_x: 1000,
            min_y: 2000,
            max_x: 1010,
            max_y: 2010,
        };
        let purple = Rgba([166, 38, 255, 100]);
        RgbaImage::from_pixel(10, 10, purple)
            .save(tile.artifacts().base_map_png(BaseMapImage::LowVegetation))
            .unwrap();
        let tiles = [TileWithNeighbors {
            laz_path: PathBuf::new(),
            dem_path: None,
            tile,
            neighbors: vec![],
        }];

        let merged = merge_base_map_images(
            dir.path(),
            &tiles,
            (1000, 2000, 1020, 2010),
            BaseMapImage::LowVegetation,
        )
        .unwrap();

        assert_eq!(merged.len(), 1);
        assert_eq!(
            merged[0].0,
            dir.path().join("merged-map-low-vegetation.png")
        );
        let image = image::open(&merged[0].0).unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (20, 10));
        assert_eq!(*image.get_pixel(0, 0), purple);
        assert_eq!(image.get_pixel(19, 9)[3], 0);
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
