//! The contours every metre of the base map exported to OCAD, extracted from
//! the 1 m DEM of the buffered tile without smoothing, for mappers to redraw
//! the contours of the map from.

use crate::{
    constants::DEM_BLOCK_SIZE,
    contours::extract::downsample_average,
    map::{
        features::{Extent, LineSymbol, MapFeature},
        trace::{simplify_line, simplify_ring, PinnedLines},
    },
    raster::{grid::Grid, marching_squares::contour_lines},
    tile::Tile,
};
use log::info;
use shapefile::{Point, Polyline};
use std::time::Instant;

/// The elevation interval between the contours of the base map, in metres.
const RAW_CONTOUR_INTERVAL: f64 = 1.0;

/// The cell size of the DEM the contours of the base map are extracted
/// from, in metres.
const RAW_CONTOUR_DEM_RESOLUTION: f64 = 1.0;

/// How many DEM cells wide a cell of the DEM of the base map contours is.
const RAW_CONTOUR_DEM_FACTOR: usize = (RAW_CONTOUR_DEM_RESOLUTION / DEM_BLOCK_SIZE) as usize;
const _: () = assert!(
    RAW_CONTOUR_DEM_FACTOR as f64 * DEM_BLOCK_SIZE == RAW_CONTOUR_DEM_RESOLUTION,
    "the base map contour DEM resolution must be a multiple of the DEM resolution"
);

/// How far the vertices on a tile edge are moved east or north, in metres.
///
/// The cell centres of the DEM are half a metre off the tile edges, so a
/// contour halfway between two cells on either side of an edge has a vertex
/// on that edge, and runs along it when the next one is too. Both tiles would
/// keep such a segment when clipping, and batch mode could not join the
/// pieces. Both tiles move the vertices of their common edge alike.
const EDGE_NUDGE: f64 = 0.001;

/// The vertices closer to a tile edge than this, in metres, are on it.
const ON_EDGE_TOLERANCE: f64 = 1e-6;

/// The contours every metre of the filled DEM of the buffered tile that reach
/// into the tile, as map features, simplified with `simplify_tolerance`
/// metres (0 to keep every vertex) alike on either side of the tile edges.
pub fn get_raw_contour_features(
    tile: &Tile,
    dem_with_buffer: &Grid<f32>,
    simplify_tolerance: f64,
) -> Vec<MapFeature> {
    info!("Tile {}. Extracting the contours of the base map", tile);
    let start = Instant::now();

    let dem = downsample_average(dem_with_buffer, RAW_CONTOUR_DEM_FACTOR);
    let tile_extent = Extent {
        min_x: tile.min_x as f64,
        min_y: tile.min_y as f64,
        max_x: tile.max_x as f64,
        max_y: tile.max_y as f64,
    };
    let window = Extent {
        min_x: dem.min_x,
        min_y: dem.min_y(),
        max_x: dem.max_x(),
        max_y: dem.max_y,
    };
    let pinned_lines = PinnedLines::around_tile_edges(&tile_extent, &window, simplify_tolerance);
    let edges = [
        (0, tile_extent.min_x),
        (0, tile_extent.max_x),
        (1, tile_extent.min_y),
        (1, tile_extent.max_y),
    ];

    let features: Vec<MapFeature> = contour_lines(&dem, RAW_CONTOUR_INTERVAL)
        .into_iter()
        .map(|contour| {
            let points: Vec<[f64; 2]> = contour
                .points
                .iter()
                .map(|(x, y)| {
                    [
                        off_edges(*x, tile_extent.min_x, tile_extent.max_x),
                        off_edges(*y, tile_extent.min_y, tile_extent.max_y),
                    ]
                })
                .collect();
            let line = simplify(&points, simplify_tolerance, &pinned_lines, &edges);
            MapFeature::Line(
                LineSymbol::RawContour101_2,
                Polyline::new(line.into_iter().map(|[x, y]| Point::new(x, y)).collect()),
            )
        })
        .filter(|feature| feature.overlaps(&tile_extent))
        .collect();

    info!(
        "Tile {}. {} contours of the base map extracted in {:.1?}",
        tile,
        features.len(),
        start.elapsed()
    );

    features
}

/// `coordinate`, moved by [`EDGE_NUDGE`] if it is on the edge `min` or `max`.
fn off_edges(coordinate: f64, min: f64, max: f64) -> f64 {
    if (coordinate - min).abs() < ON_EDGE_TOLERANCE || (coordinate - max).abs() < ON_EDGE_TOLERANCE
    {
        coordinate.round() + EDGE_NUDGE
    } else {
        coordinate
    }
}

/// `points`, a line or a closed ring, simplified with `tolerance` metres,
/// keeping its crossings of `pinned_lines`, and its vertices farthest from
/// the tile `edges` (axis and coordinate) between two crossings of one.
fn simplify(
    points: &[[f64; 2]],
    tolerance: f64,
    pinned_lines: &PinnedLines,
    edges: &[(usize, f64)],
) -> Vec<[f64; 2]> {
    let is_ring = points.len() > 3 && points.first() == points.last();
    let with_crossings = if is_ring {
        pinned_lines.insert_ring_crossings(&points[..points.len() - 1])
    } else {
        pinned_lines.insert_line_crossings(points)
    };
    let farthest = farthest_from_edges(&with_crossings, is_ring, edges);
    let is_pinned = |point: [f64; 2]| pinned_lines.contains(point) || farthest.contains(&point);
    if is_ring {
        let mut ring = simplify_ring(&with_crossings, tolerance, is_pinned);
        ring.push(ring[0]);
        ring
    } else {
        simplify_line(&with_crossings, tolerance, is_pinned)
    }
}

/// The vertex of `points` farthest from each of the `edges` (axis and
/// coordinate) between two consecutive vertices on it, `points` being a ring
/// without closing point when `is_ring`.
///
/// Simplification keeps them: it would otherwise replace a part of the
/// contour reaching across an edge by less than the tolerance with a segment
/// along the edge, which both tiles would keep when clipping.
fn farthest_from_edges(
    points: &[[f64; 2]],
    is_ring: bool,
    edges: &[(usize, f64)],
) -> Vec<[f64; 2]> {
    let mut farthest = vec![];
    for &(axis, edge) in edges {
        let on_edge: Vec<usize> = (0..points.len())
            .filter(|index| points[*index][axis] == edge)
            .collect();
        let mut between: Vec<(usize, usize)> =
            on_edge.windows(2).map(|pair| (pair[0], pair[1])).collect();
        if is_ring && on_edge.len() > 1 {
            between.push((on_edge[on_edge.len() - 1], on_edge[0] + points.len()));
        }
        for (start, end) in between {
            let distance = |index: &usize| (points[index % points.len()][axis] - edge).abs();
            if let Some(index) = (start + 1..end).max_by(|a, b| distance(a).total_cmp(&distance(b)))
            {
                farthest.push(points[index % points.len()]);
            }
        }
    }
    farthest
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::BUFFER;

    /// A 100 m tile.
    fn tile() -> Tile {
        Tile {
            lidar_dir_path: "lidar".into(),
            render_dir_path: "render".into(),
            min_x: 1000,
            min_y: 2000,
            max_x: 1100,
            max_y: 2100,
        }
    }

    /// The 0.5 m DEM of the buffered tile, of elevation `elevation(x, y)` at
    /// the cell centres.
    fn dem(elevation: impl Fn(f64, f64) -> f64) -> Grid<f32> {
        let tile = tile();
        let size = ((tile.max_x - tile.min_x) as usize + 2 * BUFFER) * 2;
        let min_x = (tile.min_x - BUFFER as i64) as f64;
        let max_y = (tile.max_y + BUFFER as i64) as f64;
        let values = (0..size * size)
            .map(|index| {
                let x = min_x + ((index % size) as f64 + 0.5) * DEM_BLOCK_SIZE;
                let y = max_y - ((index / size) as f64 + 0.5) * DEM_BLOCK_SIZE;
                elevation(x, y) as f32
            })
            .collect();
        Grid {
            min_x,
            max_y,
            resolution: DEM_BLOCK_SIZE,
            width: size,
            height: size,
            nodata: Some(-9999.0),
            values,
        }
    }

    fn lines(features: &[MapFeature]) -> Vec<&Polyline> {
        features
            .iter()
            .map(|feature| match feature {
                MapFeature::Line(LineSymbol::RawContour101_2, line) => line,
                other => panic!("unexpected feature {other:?}"),
            })
            .collect()
    }

    #[test]
    fn extracts_a_contour_every_meter_reaching_into_the_tile() {
        // A slope rising 1 m every 10 m to the east: a contour every 10 m,
        // from 5 m east of the tile edge.
        let dem = dem(|x, _| (x - 1005.0) / 10.0);
        let features = get_raw_contour_features(&tile(), &dem, 0.5);

        let mut eastings: Vec<f64> = lines(&features)
            .iter()
            .map(|line| line.parts()[0][0].x)
            .collect();
        eastings.sort_by(f64::total_cmp);
        let expected: Vec<f64> = (0..10).map(|step| 1005.0 + 10.0 * step as f64).collect();
        assert_eq!(eastings.len(), expected.len());
        for (easting, expected) in eastings.iter().zip(&expected) {
            assert!((easting - expected).abs() < 1e-3, "{easting} != {expected}");
        }
        // A straight contour keeps its ends and its crossings of the pinned
        // lines along the tile edges only.
        for line in lines(&features) {
            assert!(line.parts()[0].len() <= 8, "{}", line.parts()[0].len());
        }
    }

    #[test]
    fn moves_the_contours_along_a_tile_edge_off_it() {
        // A slope rising 1 m every 10 m to the east, but flat on either side
        // of the west edge of the tile, between 990 m and 1010 m: the 1 m
        // contour runs along the edge, halfway between the cells at 0.5 m and
        // 1.5 m.
        let dem = dem(|x, _| match x {
            x if x < 999.0 => 0.5,
            x if x < 1001.0 => (x - 999.0).floor() + 0.5,
            x => 1.5 + (x - 1001.0) / 10.0,
        });
        let features = get_raw_contour_features(&tile(), &dem, 0.0);

        let on_edge = lines(&features)
            .iter()
            .flat_map(|line| line.parts()[0].iter())
            .filter(|point| point.x == 1000.0)
            .count();
        assert_eq!(on_edge, 0);
        let nudged = lines(&features)[0].parts()[0]
            .iter()
            .all(|point| point.x == 1000.0 + EDGE_NUDGE);
        assert!(nudged);
    }

    #[test]
    fn keeps_the_parts_of_the_contours_reaching_across_a_tile_edge() {
        // A line along the west edge of the tile, reaching 0.3 m west of it.
        let line = [[1000.4, 2050.0], [999.7, 2051.0], [1000.4, 2052.0]];
        let tile_extent = Extent {
            min_x: 1000.0,
            min_y: 2000.0,
            max_x: 1100.0,
            max_y: 2100.0,
        };
        let window = tile_extent.expanded(200.0);
        let pinned_lines = PinnedLines::around_tile_edges(&tile_extent, &window, 0.5);
        let edges = [(0, 1000.0), (0, 1100.0), (1, 2000.0), (1, 2100.0)];

        let simplified = simplify(&line, 0.5, &pinned_lines, &edges);

        // The crossings of the edge, and the vertex west of it between them.
        assert!(simplified.contains(&[999.7, 2051.0]), "{simplified:?}");
        assert!(!simplified
            .windows(2)
            .any(|pair| pair[0][0] == 1000.0 && pair[1][0] == 1000.0));
    }

    #[test]
    fn closes_the_rings_around_a_knoll() {
        // A cone 3 m high at the centre of the tile, on flat ground at 0.5 m.
        let dem = dem(|x, y| {
            let distance = ((x - 1050.0).powi(2) + (y - 2050.0).powi(2)).sqrt();
            0.5 + (3.0 - distance / 5.0).max(0.0)
        });
        let features = get_raw_contour_features(&tile(), &dem, 0.0);

        let lines = lines(&features);
        // At 1, 2 and 3 m.
        assert_eq!(lines.len(), 3);
        for line in lines {
            let part = &line.parts()[0];
            assert_eq!(part.first(), part.last());
        }
    }
}
