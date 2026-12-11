//! The style of the map symbols: their colours, their widths in
//! millimetres on the map, and the layers of the PNG map they are drawn on.

use image::Rgba;

use crate::map::features::{AreaSymbol, LineSymbol};

pub const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);
pub const TRANSPARENT: Rgba<u8> = Rgba([255, 255, 255, 0]);
pub const YELLOW: Rgba<u8> = Rgba([255, 221, 154, 255]);
pub const GREEN_1: Rgba<u8> = Rgba([197, 255, 185, 255]);
pub const GREEN_2: Rgba<u8> = Rgba([139, 255, 116, 255]);
pub const GREEN_3: Rgba<u8> = Rgba([61, 255, 23, 255]);
pub const BLACK: Rgba<u8> = Rgba([0, 0, 0, 255]);
pub const BROWN: Rgba<u8> = Rgba([209, 92, 0, 255]);
pub const PURPLE: Rgba<u8> = Rgba([166, 38, 255, 255]);

pub const VECTOR_WHITE: (u8, u8, u8) = (255, 255, 255);
pub const VECTOR_BLUE: (u8, u8, u8) = (0, 255, 255);
pub const VECTOR_BLACK: (u8, u8, u8) = (0, 0, 0);
pub const VECTOR_BUILDING_GRAY: (u8, u8, u8) = (89, 89, 89);
pub const VECTOR_PAVED_AREA_BROWN: (u8, u8, u8) = (232, 174, 128);
pub const VECTOR_OLIVE_GREEN: (u8, u8, u8) = (158, 186, 29);
pub const VECTOR_TUNNEL_ALPHA: u8 = 160;

pub const CLIFF_THICKNESS_1: f32 = 0.25;
pub const CLIFF_THICKNESS_2: f32 = 0.35;
pub const _CONTOUR_THICKNESS_MILLIMETTER: f32 = 0.14;
pub const _MASTER_CONTOUR_THICKNESS_MILLIMETTER: f32 = 0.25;
pub const _FORM_CONTOUR_THICKNESS_MILLIMETTER: f32 = 0.1;
pub const _FORM_CONTOUR_DASH_LENGTH: f32 = 2.0;
pub const _FORM_CONTOUR_DASH_INTERVAL_LENGTH: f32 = 0.2;
pub const INCROSSABLE_BODY_OF_WATER_OUTLINE_WIDTH: f32 = 0.18;
pub const BUILDING_OUTLINE_WIDTH: f32 = 0.2;
pub const WIDE_ROAD_INNER_WIDTH: f32 = 0.45;
pub const WIDE_ROAD_OUTER_WIDTH: f32 = 0.73;
pub const XL_WIDE_ROAD_INNER_WIDTH: f32 = 0.68;
pub const XL_WIDE_ROAD_OUTER_WIDTH: f32 = 0.96;
pub const XXL_WIDE_ROAD_INNER_WIDTH: f32 = 0.9;
pub const XXL_WIDE_ROAD_OUTER_WIDTH: f32 = 1.18;
pub const _DOUBLE_TRACK_WIDE_ROAD_CENTRAL_WIDTH: f32 = 0.14;
pub const DOUBLE_TRACK_WIDE_ROAD_INNER_WIDTH: f32 = 1.04;
pub const DOUBLE_TRACK_WIDE_ROAD_OUTER_WIDTH: f32 = 1.32;
pub const ROAD_WIDTH: f32 = 0.35;
pub const FOOTPATH_WIDTH: f32 = 0.25;
pub const FOOTPATH_DASH_LENGTH: f32 = 2.0;
pub const FOOTPATH_DASH_INTERVAL_LENGTH: f32 = 0.25;
pub const CROSSABLE_WATERCOURSE_WIDTH: f32 = 0.3;
pub const MINOR_WATERCOURSE_WIDTH: f32 = 0.18;
pub const MINOR_WATERCOURSE_DASH_LENGTH: f32 = 1.25;
pub const MINOR_WATERCOURSE_DASH_INTERVAL_LENGTH: f32 = 0.25;
pub const MARSH_LINE_WIDTH: f32 = 0.1;
pub const MARSH_LINE_SPACING: f32 = 0.3;
pub const UNDERGROWTH_LINE_WIDTH: f32 = 0.14;
pub const UNDERGROWTH_LINE_SPACING: f32 = 0.42;
pub const RAILWAY_INNER_WIDTH: f32 = 0.15;
pub const RAILWAY_OUTER_WIDTH: f32 = 0.35;
pub const RAILWAY_DASH_LENGTH: f32 = 1.5;
pub const RAILWAY_DASH_INTERVAL_LENGTH: f32 = 1.;
pub const POWERLINE_WIDTH: f32 = 0.14;
pub const _MAJOR_POWERLINE_INNER_WIDTH: f32 = 0.4;
pub const _MAJOR_POWERLINE_OUTER_WIDTH: f32 = 0.68;

/// A layer of the map, in drawing order from the bottom, above the vegetation:
/// the symbols of a layer are drawn on it, then it is laid over the layers
/// below. Some layers are rasters that symbols erase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// The 409 undergrowth raster, in that undergrowth mode, with vertical
    /// stripes.
    Undergrowth,
    OliveGreen,
    Blue,
    /// The marshes, with horizontal stripes.
    Marsh,
    RoadOutlines,
    RoadInfill,
    TunnelRoadOutlines,
    Buildings,
    /// The contour raster.
    Contours,
    BlueLines,
    /// The cliff raster.
    Cliffs,
    Black,
}

impl Layer {
    /// Every layer, from the bottom up.
    pub const ALL: [Layer; 12] = [
        Layer::Undergrowth,
        Layer::OliveGreen,
        Layer::Blue,
        Layer::Marsh,
        Layer::RoadOutlines,
        Layer::RoadInfill,
        Layer::TunnelRoadOutlines,
        Layer::Buildings,
        Layer::Contours,
        Layer::BlueLines,
        Layer::Cliffs,
        Layer::Black,
    ];

    /// The stripes that clear the layer once its symbols are drawn.
    pub const fn stripes(self) -> Option<Stripes> {
        match self {
            Layer::Undergrowth => Some(Stripes {
                line_width: UNDERGROWTH_LINE_WIDTH,
                spacing: UNDERGROWTH_LINE_SPACING,
                direction: StripeDirection::Vertical,
            }),
            Layer::Marsh => Some(Stripes {
                line_width: MARSH_LINE_WIDTH,
                spacing: MARSH_LINE_SPACING,
                direction: StripeDirection::Horizontal,
            }),
            _ => None,
        }
    }
}

/// Lines `line_width` wide every `line_width + spacing`, from the top or the
/// left edge of the map: the gaps between them are cleared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stripes {
    pub line_width: f32,
    pub spacing: f32,
    pub direction: StripeDirection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripeDirection {
    Horizontal,
    Vertical,
}

/// What a stroke or a fill draws with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ink {
    Opaque((u8, u8, u8)),
    /// A colour with an alpha.
    Translucent((u8, u8, u8), u8),
    /// Clears what the layer holds.
    Erase,
}

/// A stroke along a line, `width` millimetres wide, with dashes and gaps of
/// these lengths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineStroke {
    pub layer: Layer,
    pub ink: Ink,
    pub width: f32,
    pub dash: Option<(f32, f32)>,
}

/// How an area symbol draws each of its areas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AreaPaint {
    /// Fills the area, holes excluded, and strokes its rings 1 pixel wide.
    Fill { layer: Layer, ink: Ink },
    /// Strokes the outer ring and the holes.
    Outline(LineStroke),
}

const fn stroke(layer: Layer, ink: Ink, width: f32) -> LineStroke {
    LineStroke {
        layer,
        ink,
        width,
        dash: None,
    }
}

const fn dashed_stroke(layer: Layer, ink: Ink, width: f32, dash: f32, gap: f32) -> LineStroke {
    LineStroke {
        layer,
        ink,
        width,
        dash: Some((dash, gap)),
    }
}

const BLACK_INK: Ink = Ink::Opaque(VECTOR_BLACK);
const BLUE_INK: Ink = Ink::Opaque(VECTOR_BLUE);

/// The strokes of the black outline and the paved infill of a wide road.
const fn wide_road(outer_width: f32, inner_width: f32) -> [LineStroke; 2] {
    [
        stroke(Layer::RoadOutlines, BLACK_INK, outer_width),
        stroke(
            Layer::RoadInfill,
            Ink::Opaque(VECTOR_PAVED_AREA_BROWN),
            inner_width,
        ),
    ]
}

/// The strokes of the translucent outline of a wide road in a tunnel.
const fn tunnel_wide_road(outer_width: f32, inner_width: f32) -> [LineStroke; 2] {
    [
        stroke(
            Layer::TunnelRoadOutlines,
            Ink::Translucent(VECTOR_BLACK, VECTOR_TUNNEL_ALPHA),
            outer_width,
        ),
        stroke(Layer::TunnelRoadOutlines, Ink::Erase, inner_width),
    ]
}

/// The strokes the PNG map draws a line of `symbol` with, in order. Empty for
/// the symbols drawn by a raster layer, or not drawn.
pub const fn line_style(symbol: LineSymbol) -> &'static [LineStroke] {
    match symbol {
        // Drawn by the contour raster.
        LineSymbol::Contour101 | LineSymbol::IndexContour102 | LineSymbol::FormLine103 => &[],
        // Only exported to OCAD.
        LineSymbol::RawContour101_2 | LineSymbol::GeneratedFormLine103_2 => &[],
        // Drawn by the cliff raster.
        LineSymbol::Cliff202 => &[],
        LineSymbol::UncrossableBodyOfWaterBankLine301_4 => {
            &const {
                [stroke(
                    Layer::Black,
                    BLACK_INK,
                    INCROSSABLE_BODY_OF_WATER_OUTLINE_WIDTH,
                )]
            }
        }
        LineSymbol::CrossableWatercourse304 => {
            &const {
                [stroke(
                    Layer::BlueLines,
                    BLUE_INK,
                    CROSSABLE_WATERCOURSE_WIDTH,
                )]
            }
        }
        LineSymbol::MinorSeasonalWaterChannel306 => {
            &const {
                [dashed_stroke(
                    Layer::BlueLines,
                    BLUE_INK,
                    MINOR_WATERCOURSE_WIDTH,
                    MINOR_WATERCOURSE_DASH_LENGTH,
                    MINOR_WATERCOURSE_DASH_INTERVAL_LENGTH,
                )]
            }
        }
        // ISOM also draws a central line, of _DOUBLE_TRACK_WIDE_ROAD_CENTRAL_WIDTH.
        LineSymbol::DoubleTrackWideRoad502 { tunnel: false } => {
            &const {
                wide_road(
                    DOUBLE_TRACK_WIDE_ROAD_OUTER_WIDTH,
                    DOUBLE_TRACK_WIDE_ROAD_INNER_WIDTH,
                )
            }
        }
        LineSymbol::DoubleTrackWideRoad502 { tunnel: true } => {
            &const {
                tunnel_wide_road(
                    DOUBLE_TRACK_WIDE_ROAD_OUTER_WIDTH,
                    DOUBLE_TRACK_WIDE_ROAD_INNER_WIDTH,
                )
            }
        }
        LineSymbol::XxlWideRoad502 { tunnel: false } => {
            &const { wide_road(XXL_WIDE_ROAD_OUTER_WIDTH, XXL_WIDE_ROAD_INNER_WIDTH) }
        }
        LineSymbol::XxlWideRoad502 { tunnel: true } => {
            &const { tunnel_wide_road(XXL_WIDE_ROAD_OUTER_WIDTH, XXL_WIDE_ROAD_INNER_WIDTH) }
        }
        LineSymbol::XlWideRoad502 { tunnel: false } => {
            &const { wide_road(XL_WIDE_ROAD_OUTER_WIDTH, XL_WIDE_ROAD_INNER_WIDTH) }
        }
        LineSymbol::XlWideRoad502 { tunnel: true } => {
            &const { tunnel_wide_road(XL_WIDE_ROAD_OUTER_WIDTH, XL_WIDE_ROAD_INNER_WIDTH) }
        }
        LineSymbol::WideRoad502 { tunnel: false } => {
            &const { wide_road(WIDE_ROAD_OUTER_WIDTH, WIDE_ROAD_INNER_WIDTH) }
        }
        LineSymbol::WideRoad502 { tunnel: true } => {
            &const { tunnel_wide_road(WIDE_ROAD_OUTER_WIDTH, WIDE_ROAD_INNER_WIDTH) }
        }
        LineSymbol::Road503 { tunnel: false } => {
            &const { [stroke(Layer::Black, BLACK_INK, ROAD_WIDTH)] }
        }
        LineSymbol::Footpath505 { tunnel: false } => {
            &const {
                [dashed_stroke(
                    Layer::Black,
                    BLACK_INK,
                    FOOTPATH_WIDTH,
                    FOOTPATH_DASH_LENGTH,
                    FOOTPATH_DASH_INTERVAL_LENGTH,
                )]
            }
        }
        // Not drawn in tunnels.
        LineSymbol::Road503 { tunnel: true } | LineSymbol::Footpath505 { tunnel: true } => &[],
        LineSymbol::Railway509 => {
            &const {
                [
                    stroke(Layer::Black, BLACK_INK, RAILWAY_OUTER_WIDTH),
                    dashed_stroke(
                        Layer::Black,
                        Ink::Opaque(VECTOR_WHITE),
                        RAILWAY_INNER_WIDTH,
                        RAILWAY_DASH_LENGTH,
                        RAILWAY_DASH_INTERVAL_LENGTH,
                    ),
                ]
            }
        }
        LineSymbol::PowerLineCablewayOrSkilift510 => {
            &const { [stroke(Layer::Black, BLACK_INK, POWERLINE_WIDTH)] }
        }
    }
}

/// How the PNG map draws an area of `symbol`, in order. Empty for the
/// symbols drawn by a raster layer.
pub const fn area_style(symbol: AreaSymbol) -> &'static [AreaPaint] {
    // Water hides the contours and the cliffs under it.
    const WATER: [AreaPaint; 3] = [
        AreaPaint::Fill {
            layer: Layer::Blue,
            ink: BLUE_INK,
        },
        AreaPaint::Fill {
            layer: Layer::Contours,
            ink: Ink::Erase,
        },
        AreaPaint::Fill {
            layer: Layer::Cliffs,
            ink: Ink::Erase,
        },
    ];
    match symbol {
        AreaSymbol::UncrossableBodyOfWater301 => {
            &const {
                [
                    WATER[0],
                    WATER[1],
                    WATER[2],
                    AreaPaint::Outline(stroke(
                        Layer::Black,
                        BLACK_INK,
                        INCROSSABLE_BODY_OF_WATER_OUTLINE_WIDTH,
                    )),
                ]
            }
        }
        AreaSymbol::UncrossableBodyOfWaterArea301_1 => &const { WATER },
        AreaSymbol::Marsh308 => &[AreaPaint::Fill {
            layer: Layer::Marsh,
            ink: BLUE_INK,
        }],
        AreaSymbol::AreaThatShallNotBeEntered520 => {
            &const {
                [AreaPaint::Fill {
                    layer: Layer::OliveGreen,
                    ink: Ink::Opaque(VECTOR_OLIVE_GREEN),
                }]
            }
        }
        AreaSymbol::Building521 => {
            &const {
                [
                    AreaPaint::Fill {
                        layer: Layer::Buildings,
                        ink: Ink::Opaque(VECTOR_BUILDING_GRAY),
                    },
                    AreaPaint::Outline(stroke(Layer::Black, BLACK_INK, BUILDING_OUTLINE_WIDTH)),
                ]
            }
        }
        // Drawn by the vegetation raster.
        AreaSymbol::RoughOpenLand403
        | AreaSymbol::VegetationSlowRunning406
        | AreaSymbol::VegetationWalk408
        | AreaSymbol::VegetationWalkGoodVisibility409
        | AreaSymbol::VegetationFight410 => &[],
        // Drawn by the cliff raster.
        AreaSymbol::GiganticBoulderOrRockPillar206 => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_symbols_only_erase_the_raster_layers() {
        let strokes = LineSymbol::ALL
            .iter()
            .flat_map(|symbol| line_style(*symbol));
        let paints = AreaSymbol::ALL
            .iter()
            .flat_map(|symbol| area_style(*symbol))
            .map(|paint| match *paint {
                AreaPaint::Fill { layer, ink } => (layer, ink),
                AreaPaint::Outline(stroke) => (stroke.layer, stroke.ink),
            });
        for (layer, ink) in strokes
            .map(|stroke| (stroke.layer, stroke.ink))
            .chain(paints)
        {
            // The undergrowth raster is only striped.
            assert_ne!(layer, Layer::Undergrowth);
            if matches!(layer, Layer::Contours | Layer::Cliffs) {
                assert_eq!(ink, Ink::Erase, "{layer:?}");
            }
        }
    }
}
