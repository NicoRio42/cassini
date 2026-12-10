//! The PNG map: the vector features drawn with the style of their symbols
//! over the raster layers.
//!
//! The layers are drawn one at a time, from the bottom up: each one on the
//! same scratch canvas, laid over the map, then cleared for the next one. A
//! layer that holds nothing is skipped.

use image::RgbaImage;
use log::info;
use std::time::Instant;

use crate::{
    error::Result,
    geo::transform::RenderTransform,
    map::canvas::Canvas,
    map::features::{get_polygon_areas, MapFeature},
    map::style::{
        area_style, line_style, AreaPaint, Ink, Layer, LineStroke, StripeDirection, Stripes,
    },
    tile::Tile,
};
use shapefile::Point;

/// The raster layers of a tile, that the vector features are drawn over.
pub struct RasterLayers {
    /// The vegetation, opaque, at the bottom of the map.
    pub vegetation: RgbaImage,
    /// The 409 undergrowth, in that undergrowth mode.
    pub undergrowth: Option<RgbaImage>,
    pub contours: RgbaImage,
    pub cliffs: RgbaImage,
}

/// The outer ring and the holes of a polygon area, in pixels.
type PixelArea = (Vec<(f32, f32)>, Vec<Vec<(f32, f32)>>);

/// The pixels of a feature drawn on the map, with the style of its symbol.
enum Shape {
    /// The parts of a line.
    Line(&'static [LineStroke], Vec<Vec<(f32, f32)>>),
    Areas(&'static [AreaPaint], Vec<PixelArea>),
}

impl Shape {
    /// The shape of `feature`, if its symbol draws anything.
    fn of(feature: &MapFeature, transform: &RenderTransform) -> Option<Shape> {
        let to_pixels = |points: &[Point]| -> Vec<(f32, f32)> {
            points
                .iter()
                .map(|point| {
                    let (x, y) = transform.world_to_px(point.x, point.y);
                    (x as f32, y as f32)
                })
                .collect()
        };
        match feature {
            // The large boulders are drawn by the cliff raster.
            MapFeature::Point(..) => None,
            MapFeature::Line(symbol, line) => {
                let style = line_style(*symbol);
                (!style.is_empty()).then(|| {
                    Shape::Line(
                        style,
                        line.parts().iter().map(|part| to_pixels(part)).collect(),
                    )
                })
            }
            MapFeature::Area(symbol, polygon) => {
                let style = area_style(*symbol);
                (!style.is_empty()).then(|| {
                    let areas = get_polygon_areas(polygon)
                        .into_iter()
                        .map(|area| {
                            (
                                to_pixels(area.outer),
                                area.holes.into_iter().map(to_pixels).collect(),
                            )
                        })
                        .collect();
                    Shape::Areas(style, areas)
                })
            }
        }
    }

    /// The layers it draws on.
    fn layers(&self) -> impl Iterator<Item = Layer> + '_ {
        let (strokes, paints) = match self {
            Shape::Line(strokes, _) => (*strokes, &[][..]),
            Shape::Areas(paints, _) => (&[][..], *paints),
        };
        strokes
            .iter()
            .map(|stroke| stroke.layer)
            .chain(paints.iter().map(|paint| match paint {
                AreaPaint::Fill { layer, .. } => *layer,
                AreaPaint::Outline(stroke) => stroke.layer,
            }))
    }

    /// Draws what it draws on `layer`: each of its parts or areas, with the
    /// strokes or paints of its style in order.
    fn draw(&self, canvas: &mut Canvas, layer: Layer, transform: &RenderTransform) {
        match self {
            Shape::Line(strokes, parts) => {
                for part in parts {
                    for stroke in strokes.iter().filter(|stroke| stroke.layer == layer) {
                        draw_stroke(canvas, stroke, part, transform);
                    }
                }
            }
            Shape::Areas(paints, areas) => {
                for (outer, holes) in areas {
                    for paint in paints.iter() {
                        match paint {
                            AreaPaint::Fill { layer: on, ink } if *on == layer => {
                                set_ink(canvas, *ink);
                                // Areas are also stroked, 1 pixel wide.
                                canvas.set_line_width(1.0);
                                canvas.draw_filled_polygon_with_holes(outer, holes);
                            }
                            AreaPaint::Outline(stroke) if stroke.layer == layer => {
                                draw_stroke(canvas, stroke, outer, transform);
                                for hole in holes {
                                    draw_stroke(canvas, stroke, hole, transform);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }
}

fn set_ink(canvas: &mut Canvas, ink: Ink) {
    match ink {
        Ink::Opaque(color) => canvas.set_color(color),
        Ink::Translucent(color, alpha) => canvas.set_color_with_alpha(color, alpha),
        Ink::Erase => canvas.set_transparent_color(),
    }
}

fn draw_stroke(
    canvas: &mut Canvas,
    stroke: &LineStroke,
    points: &[(f32, f32)],
    transform: &RenderTransform,
) {
    set_ink(canvas, stroke.ink);
    canvas.set_line_width(transform.mm_to_px(stroke.width));
    if let Some((dash, gap)) = stroke.dash {
        canvas.set_dash(transform.mm_to_px(dash), transform.mm_to_px(gap));
    }
    canvas.draw_polyline(points);
    canvas.unset_dash();
}

/// Clears the gaps between `stripes` on `canvas`.
fn draw_stripes(canvas: &mut Canvas, transform: &RenderTransform, stripes: Stripes) {
    let (image_width, image_height) = (transform.width(), transform.height());
    let interval = transform.mm_to_px(stripes.line_width + stripes.spacing);
    let gap = transform.mm_to_px(stripes.spacing);
    // The stripes that start in the image, also when they are less than a
    // pixel apart, at a low DPI resolution.
    let count = |size: u32| (size as f32 / interval).ceil() as u32;
    canvas.set_transparent_color();
    canvas.set_line_width(1.0);

    match stripes.direction {
        StripeDirection::Horizontal => {
            for i in 0..count(image_height) {
                let min_y = i as f32 * interval;
                let max_y = min_y + gap;

                canvas.draw_filled_polygon(&[
                    (0., min_y),
                    (image_width as f32, min_y),
                    (image_width as f32, max_y),
                    (0., max_y),
                    (0., min_y),
                ]);
            }
        }
        StripeDirection::Vertical => {
            for i in 0..count(image_width) {
                let min_x = i as f32 * interval;
                let max_x = min_x + gap;

                canvas.draw_filled_polygon(&[
                    (min_x, 0.),
                    (max_x, 0.),
                    (max_x, image_height as f32),
                    (min_x, image_height as f32),
                    (min_x, 0.),
                ]);
            }
        }
    }
}

/// Draws `features` over `rasters`, layer by layer from the bottom up (see
/// [`Layer`]).
pub fn draw_map(
    transform: &RenderTransform,
    rasters: RasterLayers,
    features: &[MapFeature],
) -> Result<Canvas> {
    let RasterLayers {
        vegetation,
        mut undergrowth,
        contours,
        cliffs,
    } = rasters;
    let (mut contours, mut cliffs) = (Some(contours), Some(cliffs));
    let mut map = Canvas::from_rgba(&vegetation)?;
    drop(vegetation);

    let shapes: Vec<Shape> = features
        .iter()
        .filter_map(|feature| Shape::of(feature, transform))
        .collect();
    let mut scratch: Option<Canvas> = None;

    for layer in Layer::ALL {
        let raster = match layer {
            Layer::Undergrowth => undergrowth.take(),
            Layer::Contours => contours.take(),
            Layer::Cliffs => cliffs.take(),
            _ => None,
        };
        let drawn: Vec<&Shape> = shapes
            .iter()
            .filter(|shape| shape.layers().any(|on| on == layer))
            .collect();
        if raster.is_none() && drawn.is_empty() {
            continue;
        }

        let canvas = match &mut scratch {
            Some(canvas) => {
                canvas.clear();
                canvas
            }
            None => scratch.insert(Canvas::new(
                transform.width() as i32,
                transform.height() as i32,
            )?),
        };
        if let Some(raster) = raster {
            canvas.draw_rgba(&raster)?;
        }
        for shape in drawn {
            shape.draw(canvas, layer, transform);
        }
        if let Some(stripes) = layer.stripes() {
            draw_stripes(canvas, transform, stripes);
        }
        map.overlay(canvas, 0., 0.);
    }

    Ok(map)
}

/// Draws `features` over `rasters`, to `full-map.png`.
pub fn render_map(
    tile: &Tile,
    transform: &RenderTransform,
    rasters: RasterLayers,
    features: &[MapFeature],
) -> Result<()> {
    let start = Instant::now();
    let mut map = draw_map(transform, rasters, features)?;
    map.save_as(&tile.artifacts().full_map_png())?;

    info!("Tile {}. Vectors rendered in {:.1?}", tile, start.elapsed());

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{draw_map, RasterLayers};
    use crate::{
        config::Config,
        geo::transform::RenderTransform,
        map::features::{AreaSymbol, LineSymbol, MapFeature},
        map::style::{
            BROWN, VECTOR_BLACK, VECTOR_BLUE, VECTOR_BUILDING_GRAY, VECTOR_OLIVE_GREEN, YELLOW,
        },
        tile::Tile,
    };
    use image::{Rgba, RgbaImage};
    use shapefile::{Point, Polygon, PolygonRing, Polyline};

    const MIN_X: f64 = 900_000.0;
    const MIN_Y: f64 = 6_400_000.0;

    /// A 100 m tile at 254 DPI, 1 pixel per metre.
    fn transform() -> RenderTransform {
        transform_at(254.0)
    }

    /// The 100 m tile of [`transform`] at `dpi_resolution`.
    fn transform_at(dpi_resolution: f32) -> RenderTransform {
        let tile = Tile {
            lidar_dir_path: "lidar".into(),
            render_dir_path: "render".into(),
            min_x: MIN_X as i64,
            min_y: MIN_Y as i64,
            max_x: MIN_X as i64 + 100,
            max_y: MIN_Y as i64 + 100,
        };
        let config = Config {
            dpi_resolution,
            ..Config::default()
        };
        RenderTransform::for_tile(&tile, &config)
    }

    /// The square from `min` to `max` metres east and north of the south-west
    /// corner of the tile.
    fn square(symbol: AreaSymbol, min: f64, max: f64) -> MapFeature {
        let points = [(min, min), (min, max), (max, max), (max, min), (min, min)]
            .map(|(x, y)| Point::new(MIN_X + x, MIN_Y + y));
        MapFeature::Area(symbol, Polygon::new(PolygonRing::Outer(points.to_vec())))
    }

    /// A road across the tile, `y` metres north of its south edge.
    fn road(y: f64) -> MapFeature {
        MapFeature::Line(
            LineSymbol::Road503 { tunnel: false },
            Polyline::new(vec![
                Point::new(MIN_X, MIN_Y + y),
                Point::new(MIN_X + 100.0, MIN_Y + y),
            ]),
        )
    }

    /// The map of `features` over a yellow vegetation, and contours that are
    /// a brown band 3 metres wide, `contour_y` metres north of the south
    /// edge.
    fn draw(features: &[MapFeature], contour_y: f64) -> RgbaImage {
        let transform = transform();
        let (width, height) = (transform.width(), transform.height());
        let (_, row) = transform.world_to_px(MIN_X, MIN_Y + contour_y);
        let contours = RgbaImage::from_fn(width, height, |_, y| {
            if (f64::from(y) - row).abs() < 1.5 {
                BROWN
            } else {
                Rgba([0, 0, 0, 0])
            }
        });
        let rasters = RasterLayers {
            vegetation: RgbaImage::from_pixel(width, height, YELLOW),
            undergrowth: None,
            contours,
            cliffs: RgbaImage::new(width, height),
        };
        let mut map = draw_map(&transform, rasters, features).unwrap();
        image::load_from_memory(map.data().unwrap().as_bytes())
            .unwrap()
            .into_rgba8()
    }

    /// The pixel `x` metres east and `y` metres north of the south-west
    /// corner of the map.
    fn pixel(map: &RgbaImage, x: f64, y: f64) -> Rgba<u8> {
        let (column, row) = transform().world_to_px(MIN_X + x, MIN_Y + y);
        *map.get_pixel(column as u32, row as u32)
    }

    fn rgb((red, green, blue): (u8, u8, u8)) -> Rgba<u8> {
        Rgba([red, green, blue, 255])
    }

    #[test]
    fn draws_the_layers_in_their_order_whatever_the_order_of_the_features() {
        let features = || {
            [
                square(AreaSymbol::Building521, 10.0, 60.0),
                square(AreaSymbol::AreaThatShallNotBeEntered520, 40.0, 90.0),
                road(30.0),
            ]
        };
        let mut reversed = features();
        reversed.reverse();

        for features in [features(), reversed] {
            let map = draw(&features, 50.0);

            assert_eq!(pixel(&map, 5.0, 5.0), YELLOW);
            // The buildings are above the areas that shall not be entered.
            assert_eq!(pixel(&map, 45.0, 45.0), rgb(VECTOR_BUILDING_GRAY));
            assert_eq!(pixel(&map, 75.0, 75.0), rgb(VECTOR_OLIVE_GREEN));
            // The contours above them, and the black lines above everything.
            assert_eq!(pixel(&map, 45.0, 50.0), BROWN);
            assert_eq!(pixel(&map, 45.0, 30.0), rgb(VECTOR_BLACK));
        }
    }

    #[test]
    fn stripes_less_than_a_pixel_apart_reach_the_edges_of_the_map() {
        // 0.79 pixels between the marsh stripes, 0.88 between the
        // undergrowth ones.
        let transform = transform_at(50.0);
        let (width, height) = (transform.width(), transform.height());
        let rasters = RasterLayers {
            vegetation: RgbaImage::from_pixel(width, height, YELLOW),
            undergrowth: Some(RgbaImage::from_pixel(width, height, BROWN)),
            contours: RgbaImage::new(width, height),
            cliffs: RgbaImage::new(width, height),
        };
        let marsh = square(AreaSymbol::Marsh308, 0.0, 100.0);

        let mut map = draw_map(&transform, rasters, &[marsh]).unwrap();

        let map = image::load_from_memory(map.data().unwrap().as_bytes())
            .unwrap()
            .into_rgba8();
        // The gaps, stroked 1 pixel wide, clear the whole marsh and
        // undergrowth but antialiasing residue, down to the last row and
        // column.
        for (x, y, pixel) in map.enumerate_pixels() {
            let off = pixel.0.iter().zip(YELLOW.0).map(|(a, b)| a.abs_diff(b));
            assert!(off.max().unwrap() <= 8, "({x}, {y}): {pixel:?}");
        }
    }

    #[test]
    fn water_hides_the_contours_under_it() {
        let water = square(AreaSymbol::UncrossableBodyOfWaterArea301_1, 20.0, 80.0);

        let map = draw(&[water], 50.0);

        assert_eq!(pixel(&map, 50.0, 50.0), rgb(VECTOR_BLUE));
        assert_eq!(pixel(&map, 90.0, 50.0), BROWN);
    }
}
