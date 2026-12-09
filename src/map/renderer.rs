use log::info;
use std::{path::PathBuf, time::Instant};

use crate::{
    error::Result,
    geo::transform::RenderTransform,
    map::canvas::Canvas,
    map::features::{get_polygon_areas, AreaSymbol, LineSymbol, MapFeature, PointSymbol},
    map::style::{
        _MAJOR_POWERLINE_INNER_WIDTH, _MAJOR_POWERLINE_OUTER_WIDTH, BUILDING_OUTLINE_WIDTH,
        CROSSABLE_WATERCOURSE_WIDTH, DOUBLE_TRACK_WIDE_ROAD_INNER_WIDTH,
        DOUBLE_TRACK_WIDE_ROAD_OUTER_WIDTH, FOOTPATH_DASH_INTERVAL_LENGTH, FOOTPATH_DASH_LENGTH,
        FOOTPATH_WIDTH, INCROSSABLE_BODY_OF_WATER_OUTLINE_WIDTH, MARSH_LINE_SPACING,
        MARSH_LINE_WIDTH, MINOR_WATERCOURSE_DASH_INTERVAL_LENGTH, MINOR_WATERCOURSE_DASH_LENGTH,
        MINOR_WATERCOURSE_WIDTH, POWERLINE_WIDTH, RAILWAY_DASH_INTERVAL_LENGTH,
        RAILWAY_DASH_LENGTH, RAILWAY_INNER_WIDTH, RAILWAY_OUTER_WIDTH, ROAD_WIDTH,
        UNDERGROWTH_LINE_SPACING, UNDERGROWTH_LINE_WIDTH, VECTOR_BLACK, VECTOR_BLUE,
        VECTOR_BUILDING_GRAY, VECTOR_OLIVE_GREEN, VECTOR_PAVED_AREA_BROWN, VECTOR_TUNNEL_ALPHA,
        VECTOR_WHITE, WIDE_ROAD_INNER_WIDTH, WIDE_ROAD_OUTER_WIDTH, XL_WIDE_ROAD_INNER_WIDTH,
        XL_WIDE_ROAD_OUTER_WIDTH, XXL_WIDE_ROAD_INNER_WIDTH, XXL_WIDE_ROAD_OUTER_WIDTH,
    },
    tile::Tile,
};
use shapefile::{
    record::{polygon::GenericPolygon, polyline::GenericPolyline},
    Point,
};

enum StripeDirection {
    Horizontal,
    Vertical,
}

pub struct MapRenderer {
    vegetation_img: Canvas,
    undergrowth_img: Option<Canvas>,
    olive_green_img: Canvas,
    light_brown_img: Canvas,
    blue_img: Canvas,
    striped_blue_img: Canvas,
    black_road_outlines_img: Canvas,
    light_brown_road_infill_img: Canvas,
    black_tunnel_road_outlines_img: Canvas,
    gray_img: Canvas,
    contours_img: Canvas,
    blue_lines_and_points_img: Canvas,
    cliffs_img: Canvas,
    black_img: Canvas,
    transform: RenderTransform,
}

/// The outer ring and the holes of a polygon area, in pixels.
type PixelArea = (Vec<(f32, f32)>, Vec<Vec<(f32, f32)>>);

impl MapRenderer {
    pub fn new(transform: RenderTransform, layers: &RasterLayers) -> Result<MapRenderer> {
        let image_width = transform.width();
        let image_height = transform.height();
        let undergrowth_img = if layers.undergrowth.is_file() {
            Some(Canvas::load_from(&layers.undergrowth)?)
        } else {
            None
        };

        Ok(MapRenderer {
            vegetation_img: Canvas::load_from(&layers.vegetation)?,
            undergrowth_img,
            olive_green_img: Canvas::new(image_width as i32, image_height as i32)?,
            light_brown_img: Canvas::new(image_width as i32, image_height as i32)?,
            blue_img: Canvas::new(image_width as i32, image_height as i32)?,
            striped_blue_img: Canvas::new(image_width as i32, image_height as i32)?,
            black_road_outlines_img: Canvas::new(image_width as i32, image_height as i32)?,
            light_brown_road_infill_img: Canvas::new(image_width as i32, image_height as i32)?,
            black_tunnel_road_outlines_img: Canvas::new(image_width as i32, image_height as i32)?,
            gray_img: Canvas::new(image_width as i32, image_height as i32)?,
            contours_img: Canvas::load_from(&layers.contours)?,
            blue_lines_and_points_img: Canvas::new(image_width as i32, image_height as i32)?,
            cliffs_img: Canvas::load_from(&layers.cliffs)?,
            black_img: Canvas::new(image_width as i32, image_height as i32)?,
            transform,
        })
    }

    #[inline]
    pub fn uncrossable_body_of_water_301(mut self, polygon: &GenericPolygon<Point>) -> MapRenderer {
        self = self.uncrossable_body_of_water_area_301_1(polygon);

        for (outer_geometry, holes) in self.get_outer_geometries_and_holes_from_polygon(polygon) {
            self.black_img.set_color(VECTOR_BLACK);
            self.black_img.set_line_width(
                self.transform
                    .mm_to_px(INCROSSABLE_BODY_OF_WATER_OUTLINE_WIDTH),
            );
            self.black_img.draw_polyline(&outer_geometry);

            for hole in holes {
                self.black_img.draw_polyline(&hole);
            }
        }

        self
    }

    #[inline]
    pub fn uncrossable_body_of_water_area_301_1(
        mut self,
        polygon: &GenericPolygon<Point>,
    ) -> MapRenderer {
        for (outer_geometry, holes) in self.get_outer_geometries_and_holes_from_polygon(polygon) {
            self.blue_img.set_color(VECTOR_BLUE);
            self.blue_img
                .draw_filled_polygon_with_holes(&outer_geometry, &holes);

            self.contours_img.set_transparent_color();
            self.contours_img
                .draw_filled_polygon_with_holes(&outer_geometry, &holes);

            self.cliffs_img.set_transparent_color();
            self.cliffs_img
                .draw_filled_polygon_with_holes(&outer_geometry, &holes);
        }

        self
    }

    #[inline]
    pub fn uncrossable_body_of_water_bank_line_301_4(
        mut self,
        line: &GenericPolyline<Point>,
    ) -> MapRenderer {
        for part in line.parts() {
            let points = self.get_points_from_line_part(part);

            self.black_img.set_color(VECTOR_BLACK);
            self.black_img.set_line_width(
                self.transform
                    .mm_to_px(INCROSSABLE_BODY_OF_WATER_OUTLINE_WIDTH),
            );
            self.black_img.draw_polyline(&points);
        }

        self
    }

    #[inline]
    pub fn crossable_watercourse_304(mut self, line: &GenericPolyline<Point>) -> MapRenderer {
        for part in line.parts() {
            let points = self.get_points_from_line_part(part);

            self.blue_lines_and_points_img.set_color(VECTOR_BLUE);
            self.blue_lines_and_points_img
                .set_line_width(self.transform.mm_to_px(CROSSABLE_WATERCOURSE_WIDTH));
            self.blue_lines_and_points_img.draw_polyline(&points);
        }

        self
    }

    #[inline]
    pub fn minor_seasonal_water_channel_306(
        mut self,
        line: &GenericPolyline<Point>,
    ) -> MapRenderer {
        for part in line.parts() {
            let points = self.get_points_from_line_part(part);

            self.blue_lines_and_points_img.set_color(VECTOR_BLUE);
            self.blue_lines_and_points_img
                .set_line_width(self.transform.mm_to_px(MINOR_WATERCOURSE_WIDTH));
            self.blue_lines_and_points_img.set_dash(
                self.transform.mm_to_px(MINOR_WATERCOURSE_DASH_LENGTH),
                self.transform
                    .mm_to_px(MINOR_WATERCOURSE_DASH_INTERVAL_LENGTH),
            );
            self.blue_lines_and_points_img.draw_polyline(&points);
            self.blue_lines_and_points_img.unset_dash();
        }

        self
    }

    #[inline]
    pub fn marsh_308(mut self, polygon: &GenericPolygon<Point>) -> MapRenderer {
        for (outer_geometry, holes) in self.get_outer_geometries_and_holes_from_polygon(polygon) {
            self.striped_blue_img.set_color(VECTOR_BLUE);
            self.striped_blue_img
                .draw_filled_polygon_with_holes(&outer_geometry, &holes);
        }

        self
    }

    #[inline]
    fn wide_road(
        mut self,
        line: &GenericPolyline<Point>,
        inner_width: f32,
        outer_width: f32,
    ) -> MapRenderer {
        for part in line.parts() {
            let points = self.get_points_from_line_part(part);
            self.black_road_outlines_img.set_color(VECTOR_BLACK);
            self.black_road_outlines_img
                .set_line_width(self.transform.mm_to_px(outer_width));
            self.black_road_outlines_img.draw_polyline(&points);

            self.light_brown_road_infill_img
                .set_color(VECTOR_PAVED_AREA_BROWN);
            self.light_brown_road_infill_img
                .set_line_width(self.transform.mm_to_px(inner_width));
            self.light_brown_road_infill_img.draw_polyline(&points);
        }

        self
    }

    #[inline]
    fn tunnel_wide_road(
        mut self,
        line: &GenericPolyline<Point>,
        inner_width: f32,
        outer_width: f32,
    ) -> MapRenderer {
        for part in line.parts() {
            let points = self.get_points_from_line_part(part);

            self.black_tunnel_road_outlines_img
                .set_color_with_alpha(VECTOR_BLACK, VECTOR_TUNNEL_ALPHA);
            self.black_tunnel_road_outlines_img
                .set_line_width(self.transform.mm_to_px(outer_width));
            self.black_tunnel_road_outlines_img.draw_polyline(&points);

            self.black_tunnel_road_outlines_img.set_transparent_color();
            self.black_tunnel_road_outlines_img
                .set_line_width(self.transform.mm_to_px(inner_width));
            self.black_tunnel_road_outlines_img.draw_polyline(&points);
        }

        self
    }

    #[inline]
    pub fn double_track_wide_road_502(mut self, line: &GenericPolyline<Point>) -> MapRenderer {
        for part in line.parts() {
            let points = self.get_points_from_line_part(part);
            self.black_road_outlines_img.set_color(VECTOR_BLACK);
            self.black_road_outlines_img
                .set_line_width(self.transform.mm_to_px(DOUBLE_TRACK_WIDE_ROAD_OUTER_WIDTH));
            self.black_road_outlines_img.draw_polyline(&points);

            self.light_brown_road_infill_img
                .set_color(VECTOR_PAVED_AREA_BROWN);
            self.light_brown_road_infill_img
                .set_line_width(self.transform.mm_to_px(DOUBLE_TRACK_WIDE_ROAD_INNER_WIDTH));
            self.light_brown_road_infill_img.draw_polyline(&points);

            // TODO
            // self.light_brown_img.set_transparent_color();
            // self.light_brown_img.set_line_width(
            //     self.transform.mm_to_px(DOUBLE_TRACK_WIDE_ROAD_CENTRAL_WIDTH),
            // );
            // self.light_brown_img.draw_polyline(&points);
        }

        self
    }

    #[inline]
    pub fn tunnel_double_track_wide_road_502(self, line: &GenericPolyline<Point>) -> MapRenderer {
        self.tunnel_wide_road(
            line,
            DOUBLE_TRACK_WIDE_ROAD_INNER_WIDTH,
            DOUBLE_TRACK_WIDE_ROAD_OUTER_WIDTH,
        )
    }

    #[inline]
    pub fn wide_road_502(self, line: &GenericPolyline<Point>) -> MapRenderer {
        self.wide_road(line, WIDE_ROAD_INNER_WIDTH, WIDE_ROAD_OUTER_WIDTH)
    }

    #[inline]
    pub fn tunnel_wide_road_502(self, line: &GenericPolyline<Point>) -> MapRenderer {
        self.tunnel_wide_road(line, WIDE_ROAD_INNER_WIDTH, WIDE_ROAD_OUTER_WIDTH)
    }

    #[inline]
    pub fn xl_wide_road_502(self, line: &GenericPolyline<Point>) -> MapRenderer {
        self.wide_road(line, XL_WIDE_ROAD_INNER_WIDTH, XL_WIDE_ROAD_OUTER_WIDTH)
    }

    #[inline]
    pub fn tunnel_xl_wide_road_502(self, line: &GenericPolyline<Point>) -> MapRenderer {
        self.tunnel_wide_road(line, XL_WIDE_ROAD_INNER_WIDTH, XL_WIDE_ROAD_OUTER_WIDTH)
    }

    #[inline]
    pub fn xxl_wide_road_502(self, line: &GenericPolyline<Point>) -> MapRenderer {
        self.wide_road(line, XXL_WIDE_ROAD_INNER_WIDTH, XXL_WIDE_ROAD_OUTER_WIDTH)
    }

    #[inline]
    pub fn tunnel_xxl_wide_road_502(self, line: &GenericPolyline<Point>) -> MapRenderer {
        self.tunnel_wide_road(line, XXL_WIDE_ROAD_INNER_WIDTH, XXL_WIDE_ROAD_OUTER_WIDTH)
    }

    #[inline]
    pub fn road_503(mut self, line: &GenericPolyline<Point>) -> MapRenderer {
        for part in line.parts() {
            let points = self.get_points_from_line_part(part);

            self.black_img.set_color(VECTOR_BLACK);
            self.black_img
                .set_line_width(self.transform.mm_to_px(ROAD_WIDTH));
            self.black_img.draw_polyline(&points);
        }

        self
    }

    #[inline]
    pub fn tunnel_road_503(self, _line: &GenericPolyline<Point>) -> MapRenderer {
        self
    }

    #[inline]
    pub fn footpath_505(mut self, line: &GenericPolyline<Point>) -> MapRenderer {
        for part in line.parts() {
            let points = self.get_points_from_line_part(part);

            self.black_img.set_color(VECTOR_BLACK);
            self.black_img
                .set_line_width(self.transform.mm_to_px(FOOTPATH_WIDTH));
            self.black_img.set_dash(
                self.transform.mm_to_px(FOOTPATH_DASH_LENGTH),
                self.transform.mm_to_px(FOOTPATH_DASH_INTERVAL_LENGTH),
            );
            self.black_img.draw_polyline(&points);
            self.black_img.unset_dash();
        }

        self
    }

    #[inline]
    pub fn tunnel_footpath_505(self, _line: &GenericPolyline<Point>) -> MapRenderer {
        self
    }

    #[inline]
    pub fn railway_509(mut self, line: &GenericPolyline<Point>) -> MapRenderer {
        for part in line.parts() {
            let points = self.get_points_from_line_part(part);

            self.black_img.set_color(VECTOR_BLACK);
            self.black_img
                .set_line_width(self.transform.mm_to_px(RAILWAY_OUTER_WIDTH));
            self.black_img.draw_polyline(&points);

            self.black_img.set_color(VECTOR_WHITE);
            self.black_img
                .set_line_width(self.transform.mm_to_px(RAILWAY_INNER_WIDTH));
            self.black_img.set_dash(
                self.transform.mm_to_px(RAILWAY_DASH_LENGTH),
                self.transform.mm_to_px(RAILWAY_DASH_INTERVAL_LENGTH),
            );
            self.black_img.draw_polyline(&points);
            self.black_img.unset_dash();
        }

        self
    }

    #[inline]
    pub fn power_line_cableway_or_skilift_510(
        mut self,
        line: &GenericPolyline<Point>,
    ) -> MapRenderer {
        for part in line.parts() {
            let points = self.get_points_from_line_part(part);

            self.black_img.set_color(VECTOR_BLACK);
            self.black_img
                .set_line_width(self.transform.mm_to_px(POWERLINE_WIDTH));
            self.black_img.draw_polyline(&points);
        }

        self
    }

    #[inline]
    fn _major_power_line_511(mut self, line: &GenericPolyline<Point>) -> MapRenderer {
        for part in line.parts() {
            let points = self.get_points_from_line_part(part);
            self.black_img.set_color(VECTOR_BLACK);
            self.black_img
                .set_line_width(self.transform.mm_to_px(_MAJOR_POWERLINE_OUTER_WIDTH));
            self.black_img.draw_polyline(&points);

            self.black_img.set_transparent_color();
            self.black_img
                .set_line_width(self.transform.mm_to_px(_MAJOR_POWERLINE_INNER_WIDTH));
            self.black_img.draw_polyline(&points);
        }

        self
    }

    #[inline]
    pub fn area_that_shall_not_be_entered_520(
        mut self,
        polygon: &GenericPolygon<Point>,
    ) -> MapRenderer {
        for (outer_geometry, holes) in self.get_outer_geometries_and_holes_from_polygon(polygon) {
            self.olive_green_img.set_color(VECTOR_OLIVE_GREEN);
            self.olive_green_img
                .draw_filled_polygon_with_holes(&outer_geometry, &holes);
        }

        self
    }

    #[inline]
    pub fn building_521(mut self, polygon: &GenericPolygon<Point>) -> MapRenderer {
        for (outer_geometry, holes) in self.get_outer_geometries_and_holes_from_polygon(polygon) {
            self.gray_img.set_color(VECTOR_BUILDING_GRAY);
            self.gray_img
                .draw_filled_polygon_with_holes(&outer_geometry, &holes);

            self.black_img.set_color(VECTOR_BLACK);
            self.black_img
                .set_line_width(self.transform.mm_to_px(BUILDING_OUTLINE_WIDTH));
            self.black_img.draw_polyline(&outer_geometry);

            for hole in holes {
                self.black_img.draw_polyline(&hole);
            }
        }

        self
    }

    #[inline]
    fn get_points_from_line_part(&self, line_part: &[Point]) -> Vec<(f32, f32)> {
        line_part
            .iter()
            .map(|point| {
                let (x, y) = self.transform.world_to_px(point.x, point.y);
                (x as f32, y as f32)
            })
            .collect()
    }

    #[inline]
    fn get_outer_geometries_and_holes_from_polygon(
        &self,
        polygon: &GenericPolygon<Point>,
    ) -> Vec<PixelArea> {
        get_polygon_areas(polygon)
            .into_iter()
            .map(|area| {
                (
                    self.get_points_from_line_part(area.outer),
                    area.holes
                        .into_iter()
                        .map(|hole| self.get_points_from_line_part(hole))
                        .collect(),
                )
            })
            .collect()
    }

    #[inline]
    fn draw_stripes(
        image: &mut Canvas,
        transform: &RenderTransform,
        line_width: f32,
        spacing: f32,
        direction: StripeDirection,
    ) {
        let (image_width, image_height) = (transform.width(), transform.height());
        let pixel_marsh_interval = transform.mm_to_px(line_width + spacing);
        image.set_transparent_color();

        match direction {
            StripeDirection::Horizontal => {
                let number_of_stripes = image_height / pixel_marsh_interval as u32;

                for i in 0..number_of_stripes {
                    let min_y = i as f32 * pixel_marsh_interval;
                    let max_y = min_y + transform.mm_to_px(spacing);

                    image.draw_filled_polygon(&[
                        (0., min_y),
                        (image_width as f32, min_y),
                        (image_width as f32, max_y),
                        (0., max_y),
                        (0., min_y),
                    ]);
                }
            }
            StripeDirection::Vertical => {
                let number_of_stripes = image_width / pixel_marsh_interval as u32;

                for i in 0..number_of_stripes {
                    let min_x = i as f32 * pixel_marsh_interval;
                    let max_x = min_x + transform.mm_to_px(spacing);

                    image.draw_filled_polygon(&[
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

    #[inline]
    pub fn save_as(mut self, path: PathBuf) -> Result<()> {
        Self::draw_stripes(
            &mut self.striped_blue_img,
            &self.transform,
            MARSH_LINE_WIDTH,
            MARSH_LINE_SPACING,
            StripeDirection::Horizontal,
        );

        if let Some(ref mut undergrowth_img) = self.undergrowth_img {
            Self::draw_stripes(
                undergrowth_img,
                &self.transform,
                UNDERGROWTH_LINE_WIDTH,
                UNDERGROWTH_LINE_SPACING,
                StripeDirection::Vertical,
            );

            self.vegetation_img.overlay(undergrowth_img, 0., 0.);
        }

        self.vegetation_img
            .overlay(&mut self.olive_green_img, 0., 0.);
        self.vegetation_img
            .overlay(&mut self.light_brown_img, 0., 0.);
        self.vegetation_img.overlay(&mut self.blue_img, 0., 0.);
        self.vegetation_img
            .overlay(&mut self.striped_blue_img, 0., 0.);
        self.vegetation_img
            .overlay(&mut self.black_road_outlines_img, 0., 0.);
        self.vegetation_img
            .overlay(&mut self.light_brown_road_infill_img, 0., 0.);
        self.vegetation_img
            .overlay(&mut self.black_tunnel_road_outlines_img, 0., 0.);
        self.vegetation_img.overlay(&mut self.gray_img, 0., 0.);
        self.vegetation_img.overlay(&mut self.contours_img, 0., 0.);
        self.vegetation_img
            .overlay(&mut self.blue_lines_and_points_img, 0., 0.);
        self.vegetation_img.overlay(&mut self.cliffs_img, 0., 0.);
        self.vegetation_img.overlay(&mut self.black_img, 0., 0.);

        self.vegetation_img.save_as(&path)
    }
}

/// The raster layers of a tile that [`MapRenderer`] draws the vector
/// features over.
pub struct RasterLayers {
    pub vegetation: PathBuf,
    /// Drawn only if the file exists, in the 409 undergrowth mode.
    pub undergrowth: PathBuf,
    pub contours: PathBuf,
    pub cliffs: PathBuf,
}

impl RasterLayers {
    /// The layers the render step wrote for `tile`.
    pub fn of(tile: &Tile) -> Self {
        let artifacts = tile.artifacts();
        Self {
            vegetation: artifacts.vegetation_png(),
            undergrowth: artifacts.undergrowth_png(),
            contours: artifacts.contours_png(),
            cliffs: artifacts.cliffs_png(),
        }
    }
}

/// Draws `features` over the raster layers of the tile, to `full-map.png`.
pub fn render_map_with_osm_vector_shapes(
    tile: &Tile,
    transform: &RenderTransform,
    features: &[MapFeature],
) -> Result<()> {
    let start = Instant::now();
    let mut map_renderer = MapRenderer::new(*transform, &RasterLayers::of(tile))?;

    for feature in features {
        map_renderer = match feature {
            // Cliffs are rasterized into cliffs.png by the cliff renderer
            MapFeature::Point(PointSymbol::LargeBoulder205, _) => map_renderer,
            MapFeature::Line(symbol, line) => match symbol {
                // Contours are rasterized into contours.png by the contour renderer
                LineSymbol::Contour101 | LineSymbol::IndexContour102 | LineSymbol::FormLine103 => {
                    map_renderer
                }
                LineSymbol::UncrossableBodyOfWaterBankLine301_4 => {
                    map_renderer.uncrossable_body_of_water_bank_line_301_4(line)
                }
                LineSymbol::CrossableWatercourse304 => map_renderer.crossable_watercourse_304(line),
                LineSymbol::MinorSeasonalWaterChannel306 => {
                    map_renderer.minor_seasonal_water_channel_306(line)
                }
                LineSymbol::DoubleTrackWideRoad502 { tunnel: false } => {
                    map_renderer.double_track_wide_road_502(line)
                }
                LineSymbol::DoubleTrackWideRoad502 { tunnel: true } => {
                    map_renderer.tunnel_double_track_wide_road_502(line)
                }
                LineSymbol::XxlWideRoad502 { tunnel: false } => {
                    map_renderer.xxl_wide_road_502(line)
                }
                LineSymbol::XxlWideRoad502 { tunnel: true } => {
                    map_renderer.tunnel_xxl_wide_road_502(line)
                }
                LineSymbol::XlWideRoad502 { tunnel: false } => map_renderer.xl_wide_road_502(line),
                LineSymbol::XlWideRoad502 { tunnel: true } => {
                    map_renderer.tunnel_xl_wide_road_502(line)
                }
                LineSymbol::WideRoad502 { tunnel: false } => map_renderer.wide_road_502(line),
                LineSymbol::WideRoad502 { tunnel: true } => map_renderer.tunnel_wide_road_502(line),
                LineSymbol::Road503 { tunnel: false } => map_renderer.road_503(line),
                LineSymbol::Road503 { tunnel: true } => map_renderer.tunnel_road_503(line),
                LineSymbol::Footpath505 { tunnel: false } => map_renderer.footpath_505(line),
                LineSymbol::Footpath505 { tunnel: true } => map_renderer.tunnel_footpath_505(line),
                LineSymbol::Railway509 => map_renderer.railway_509(line),
                LineSymbol::PowerLineCablewayOrSkilift510 => {
                    map_renderer.power_line_cableway_or_skilift_510(line)
                }
                LineSymbol::Cliff202 => map_renderer,
            },
            MapFeature::Area(symbol, polygon) => match symbol {
                AreaSymbol::UncrossableBodyOfWater301 => {
                    map_renderer.uncrossable_body_of_water_301(polygon)
                }
                AreaSymbol::UncrossableBodyOfWaterArea301_1 => {
                    map_renderer.uncrossable_body_of_water_area_301_1(polygon)
                }
                AreaSymbol::Marsh308 => map_renderer.marsh_308(polygon),
                AreaSymbol::AreaThatShallNotBeEntered520 => {
                    map_renderer.area_that_shall_not_be_entered_520(polygon)
                }
                AreaSymbol::Building521 => map_renderer.building_521(polygon),
                // Vegetation is rasterized into vegetation.png by the vegetation renderer
                AreaSymbol::RoughOpenLand403
                | AreaSymbol::VegetationSlowRunning406
                | AreaSymbol::VegetationWalk408
                | AreaSymbol::VegetationWalkGoodVisibility409
                | AreaSymbol::VegetationFight410 => map_renderer,
                AreaSymbol::GiganticBoulderOrRockPillar206 => map_renderer,
            },
        };
    }

    map_renderer.save_as(tile.artifacts().full_map_png())?;
    let duration = start.elapsed();

    info!("Tile {}. Vectors rendered in {:.1?}", tile, duration);

    Ok(())
}
