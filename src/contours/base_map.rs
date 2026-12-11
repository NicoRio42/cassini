//! The contours every metre of the base map exported to OCAD, extracted from
//! the 1 m DEM of the buffered tile without smoothing, for mappers to redraw
//! the contours of the map from.

use crate::{
    constants::DEM_BLOCK_SIZE,
    contours::extract::downsample_average,
    map::{
        features::{Extent, LineSymbol, MapFeature},
        trace::{simplify_line, simplify_ring, PinnedLines, PINNED_LINE_TOLERANCE},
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

/// How far the vertices on a tile edge are moved off it, in metres.
///
/// The cell centres of the DEM are half a metre off the tile edges, so a
/// contour halfway between two cells on either side of an edge has a vertex
/// on that edge, and runs along it when the next one is too. Both tiles would
/// keep such a segment when clipping, and batch mode could not join the
/// pieces. Both tiles move the vertices of their common edge alike, as they
/// compute the same contours there.
///
/// Far enough from the edge for the moved vertices never to be on the pinned
/// line along it, whatever the rounding of the projected coordinates.
const EDGE_NUDGE: f64 = 0.01;
const _: () = assert!(
    EDGE_NUDGE > 2.0 * PINNED_LINE_TOLERANCE,
    "the vertices moved off a tile edge must not be on its pinned line"
);

/// The vertices closer to a tile edge than this, in metres, are on it.
///
/// Marching squares moves a level halfway between two cells off it by a
/// millionth of a metre, as `gdal_contour` does, which moves the vertex by
/// that much divided by the elevation difference between the cells.
const ON_EDGE_TOLERANCE: f64 = 0.005;
const _: () = assert!(
    ON_EDGE_TOLERANCE < EDGE_NUDGE,
    "the vertices moved off a tile edge must not be on it any more"
);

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
    let tile_extent = Extent::of_tile(tile);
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
            let mut points: Vec<[f64; 2]> = contour.points.iter().map(|(x, y)| [*x, *y]).collect();
            move_off_edges(&mut points, &edges);
            points
        })
        // Simplification keeps a subset of the vertices and of the crossings
        // of the segments, within the bounding box of the contour: those
        // whose bounding box misses the tile are left out before.
        .filter(|points| bbox_overlaps(points, &tile_extent))
        .map(|points| {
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

/// Whether the bounding box of `points` overlaps `extent`.
fn bbox_overlaps(points: &[[f64; 2]], extent: &Extent) -> bool {
    let (min, max) = points.iter().fold(
        ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]),
        |(min, max), point| {
            (
                [min[0].min(point[0]), min[1].min(point[1])],
                [max[0].max(point[0]), max[1].max(point[1])],
            )
        },
    );
    extent.overlaps_bbox(&Point::new(min[0], min[1]), &Point::new(max[0], max[1]))
}

/// Whether `points`, a contour, is a ring, closed by a copy of its first
/// vertex.
fn is_ring(points: &[[f64; 2]]) -> bool {
    points.len() > 3 && points.first() == points.last()
}

/// Moves the runs of consecutive vertices of `points`, a contour, on one of
/// the tile `edges` (axis and coordinate) [`EDGE_NUDGE`] off it: to the side
/// of the vertices before and after the run when they are on the same side,
/// so that a contour touching the edge stays whole in one tile, and east or
/// north otherwise.
fn move_off_edges(points: &mut [[f64; 2]], edges: &[(usize, f64)]) {
    let ring = is_ring(points);
    // The vertices, without the closing one of a ring.
    let len = if ring { points.len() - 1 } else { points.len() };
    for &(axis, edge) in edges {
        let offset = |points: &[[f64; 2]], index: usize| points[index][axis] - edge;
        let is_on_edge =
            |points: &[[f64; 2]], index: usize| offset(points, index).abs() < ON_EDGE_TOLERANCE;
        let Some(start) = (0..len).find(|index| !is_on_edge(points, *index)) else {
            // The whole contour on the edge.
            for point in points.iter_mut() {
                point[axis] = edge + EDGE_NUDGE;
            }
            continue;
        };
        // From a vertex off the edge, so that no run of a ring wraps around.
        let order: Vec<usize> = if ring {
            (start..start + len).map(|index| index % len).collect()
        } else {
            (0..len).collect()
        };
        let mut position = 0;
        while position < order.len() {
            if !is_on_edge(points, order[position]) {
                position += 1;
                continue;
            }
            let run_start = position;
            while position < order.len() && is_on_edge(points, order[position]) {
                position += 1;
            }
            let before = run_start.checked_sub(1).map(|before| order[before]);
            let after = match order.get(position) {
                Some(after) => Some(*after),
                None if ring => Some(order[0]),
                None => None,
            };
            let below = |index: Option<usize>| index.map(|index| offset(points, index) < 0.0);
            let nudge = match (below(before), below(after)) {
                (Some(true), Some(true) | None) | (None, Some(true)) => -EDGE_NUDGE,
                _ => EDGE_NUDGE,
            };
            for &index in &order[run_start..position] {
                points[index][axis] = edge + nudge;
            }
        }
        if ring {
            points[len] = points[0];
        }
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
    let is_ring = is_ring(points);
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

    /// The south-west corner of the tile, in Lambert-93: the rounding of the
    /// coordinates of the vertices moved off the tile edges is that of real
    /// tiles.
    const X0: f64 = 907_000.0;
    const Y0: f64 = 6_454_000.0;

    /// A 100 m tile.
    fn tile() -> Tile {
        Tile {
            lidar_dir_path: "lidar".into(),
            render_dir_path: "render".into(),
            min_x: X0 as i64,
            min_y: Y0 as i64,
            max_x: X0 as i64 + 100,
            max_y: Y0 as i64 + 100,
        }
    }

    /// The 0.5 m DEM of the buffered tile, of elevation `elevation(x, y)` at
    /// the cell centres, `x` and `y` from the south-west corner of the tile.
    fn dem(elevation: impl Fn(f64, f64) -> f64) -> Grid<f32> {
        let tile = tile();
        let size = ((tile.max_x - tile.min_x) as usize + 2 * BUFFER) * 2;
        let min_x = (tile.min_x - BUFFER as i64) as f64;
        let max_y = (tile.max_y + BUFFER as i64) as f64;
        let values = (0..size * size)
            .map(|index| {
                let x = min_x + ((index % size) as f64 + 0.5) * DEM_BLOCK_SIZE;
                let y = max_y - ((index / size) as f64 + 0.5) * DEM_BLOCK_SIZE;
                elevation(x - X0, y - Y0) as f32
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
        let dem = dem(|x, _| (x - 5.0) / 10.0);
        let features = get_raw_contour_features(&tile(), &dem, 0.5);

        let mut eastings: Vec<f64> = lines(&features)
            .iter()
            .map(|line| line.parts()[0][0].x - X0)
            .collect();
        eastings.sort_by(f64::total_cmp);
        let expected: Vec<f64> = (0..10).map(|step| 5.0 + 10.0 * step as f64).collect();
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
        // of the west edge of the tile, within 10 m of it: the 1 m contour
        // runs along the edge, halfway between the cells at 0.5 m and 1.5 m.
        let dem = dem(|x, _| match x {
            x if x < -1.0 => 0.5,
            x if x < 1.0 => (x + 1.0).floor() + 0.5,
            x => 1.5 + (x - 1.0) / 10.0,
        });

        for tolerance in [0.0, 0.5] {
            let features = get_raw_contour_features(&tile(), &dem, tolerance);

            let on_edge = lines(&features)
                .iter()
                .flat_map(|line| line.parts()[0].iter())
                .filter(|point| point.x == X0)
                .count();
            assert_eq!(on_edge, 0, "with a tolerance of {tolerance} m");
            let along_edge: Vec<_> = lines(&features)
                .into_iter()
                .filter(|line| line.parts()[0].iter().any(|point| point.x - X0 < 1.0))
                .collect();
            assert_eq!(
                along_edge.len(),
                1,
                "with a tolerance of {tolerance} m: {:?}",
                lines(&features)
                    .iter()
                    .map(|l| l.parts()[0]
                        .iter()
                        .map(|p| (p.x - X0, p.y - Y0))
                        .take(6)
                        .collect::<Vec<_>>())
                    .collect::<Vec<_>>()
            );
            let nudged = along_edge[0].parts()[0]
                .iter()
                .all(|point| point.x == X0 + EDGE_NUDGE);
            assert!(nudged, "with a tolerance of {tolerance} m");
        }
    }

    /// The tile edges of `tile()`.
    const EDGES: [(usize, f64); 4] = [(0, X0), (0, X0 + 100.0), (1, Y0), (1, Y0 + 100.0)];

    #[test]
    fn the_vertices_moved_off_a_tile_edge_are_off_its_pinned_line() {
        let tile_extent = Extent::of_tile(&tile());
        let pinned_lines =
            PinnedLines::around_tile_edges(&tile_extent, &tile_extent.expanded(200.0), 0.5);
        // Touching the west and east edges from the west, and crossing them
        // along them.
        let mut lines = [
            [X0 - 1.0, X0, X0 - 1.0],
            [X0 + 99.0, X0 + 100.0, X0 + 99.0],
            [X0 - 1.0, X0, X0 + 1.0],
            [X0 + 99.0, X0 + 100.0, X0 + 101.0],
        ]
        .map(|xs| xs.map(|x| [x, Y0 + 50.0]));

        for line in &mut lines {
            move_off_edges(line, &EDGES);
            assert!(!pinned_lines.contains(line[1]), "{line:?}");
        }
    }

    #[test]
    fn moves_the_vertices_touching_a_tile_edge_to_the_side_of_the_contour() {
        // Lines and rings touching the north edge from the south, and the
        // west edge from the east, and a line crossing the north edge along
        // it, first and last points included.
        let cases = [
            (
                vec![
                    [X0 + 10.0, Y0 + 99.0],
                    [X0 + 11.0, Y0 + 100.0],
                    [X0 + 12.0, Y0 + 99.0],
                ],
                [X0 + 11.0, Y0 + 100.0 - EDGE_NUDGE],
            ),
            (
                vec![
                    [X0 + 11.0, Y0 + 100.0],
                    [X0 + 12.0, Y0 + 99.0],
                    [X0 + 10.0, Y0 + 99.0],
                    [X0 + 11.0, Y0 + 100.0],
                ],
                [X0 + 11.0, Y0 + 100.0 - EDGE_NUDGE],
            ),
            (
                vec![
                    [X0 + 1.0, Y0 + 10.0],
                    [X0, Y0 + 11.0],
                    [X0, Y0 + 12.0],
                    [X0 + 1.0, Y0 + 13.0],
                ],
                [X0 + EDGE_NUDGE, Y0 + 11.0],
            ),
            (
                vec![
                    [X0 + 10.0, Y0 + 99.0],
                    [X0 + 11.0, Y0 + 100.0],
                    [X0 + 12.0, Y0 + 101.0],
                ],
                [X0 + 11.0, Y0 + 100.0 + EDGE_NUDGE],
            ),
        ];

        for (mut points, expected) in cases {
            let ring = is_ring(&points);
            move_off_edges(&mut points, &EDGES);
            assert!(points.contains(&expected), "{points:?}");
            assert_eq!(is_ring(&points), ring);
        }
        // Rings starting on the edge, either way round.
        let mut ring = vec![
            [X0 + 11.0, Y0 + 100.0],
            [X0 + 10.0, Y0 + 99.0],
            [X0 + 12.0, Y0 + 99.0],
            [X0 + 11.0, Y0 + 100.0],
        ];
        move_off_edges(&mut ring, &EDGES);
        assert_eq!(ring[0], [X0 + 11.0, Y0 + 100.0 - EDGE_NUDGE]);
        assert_eq!(ring[0], ring[3]);
    }

    #[test]
    fn keeps_the_parts_of_the_contours_reaching_across_a_tile_edge() {
        // A line along the west edge of the tile, reaching 0.3 m west of it.
        let line = [
            [X0 + 0.4, Y0 + 50.0],
            [X0 - 0.3, Y0 + 51.0],
            [X0 + 0.4, Y0 + 52.0],
        ];
        let tile_extent = Extent::of_tile(&tile());
        let window = tile_extent.expanded(200.0);
        let pinned_lines = PinnedLines::around_tile_edges(&tile_extent, &window, 0.5);
        let edges = [(0, X0), (0, X0 + 100.0), (1, Y0), (1, Y0 + 100.0)];

        let simplified = simplify(&line, 0.5, &pinned_lines, &edges);

        // The crossings of the edge, and the vertex west of it between them.
        assert!(simplified.contains(&line[1]), "{simplified:?}");
        assert!(!simplified
            .windows(2)
            .any(|pair| pair[0][0] == X0 && pair[1][0] == X0));
    }

    #[test]
    fn closes_the_rings_around_a_knoll() {
        // A cone 3 m high at the centre of the tile, on flat ground at 0.5 m.
        let dem = dem(|x, y| {
            let distance = ((x - 50.0).powi(2) + (y - 50.0).powi(2)).sqrt();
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

    #[test]
    fn leaves_out_the_contours_of_the_buffer_only() {
        // Knolls in the buffer, west of the tile, and in the tile.
        let dem = dem(|x, y| {
            let knoll = |cx: f64| {
                let distance = ((x - cx).powi(2) + (y - 50.0).powi(2)).sqrt();
                (3.0 - distance / 5.0).max(0.0)
            };
            0.5 + knoll(-100.0) + knoll(50.0)
        });
        let features = get_raw_contour_features(&tile(), &dem, 0.5);

        assert_eq!(lines(&features).len(), 3);
        assert!(lines(&features)
            .iter()
            .all(|line| line.parts()[0].iter().all(|point| point.x > X0)));
    }
}
