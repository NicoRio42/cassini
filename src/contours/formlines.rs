//! The contours and form lines of the map, ported from Karttapullautin: the
//! steepness of the terrain, the culling of the form lines where it is
//! steep, and the drawing of the contour layer.
//!
//! The numerical algorithm is Karttapullautin's, with its constants named.
//! Its pixel lengths are those of a 600 DPI map, which the drawing scales to
//! the DPI resolution.

use image::RgbaImage;
use imageproc::drawing::draw_line_segment_mut;
use shapefile::{Point, Polyline};

use crate::contours::smooth::SmoothedContour;
use crate::geo::transform::RenderTransform;
use crate::map::features::{LineSymbol, MapFeature};
use crate::{
    constants::BUFFER,
    map::style::{BROWN, PURPLE, TRANSPARENT},
    tile::Tile,
};

/// The cell size of the elevation matrix, in metres.
const DEM_CELL_SIZE: f64 = 2.0;
/// The steepness under which the form lines are kept
/// (`formlinesteepness`).
const FORMLINE_STEEPNESS: f64 = 0.37;
/// How many vertices each kept part of a form line is extended by, on each
/// side (`formlineaddition`).
const FORMLINE_ADDITION: f64 = 17.;
/// The gaps between the kept parts of a form line shorter than this many
/// vertices are kept too (`minimumgap`).
const MINIMUM_GAP: u32 = 30;
/// A closed form line of fewer vertices is kept whole if any part of it is.
const SMALL_RING_VERTICES: usize = 122;
/// The length of the dashes of the form lines, in pixels at 600 DPI
/// (`dashlength`).
const DASH_LENGTH_600_DPI: f64 = 60.;
/// The length of the gaps between the dashes, in pixels at 600 DPI
/// (`gaplength`).
const GAP_LENGTH_600_DPI: f64 = 12.;
/// How much wider each side of a form line is drawn than
/// [`half_stroke_width_600_dpi`], in pixels at 600 DPI.
const FORMLINE_PADDING_600_DPI: f64 = 0.5;

/// Half the width of the stroke of `symbol`, in pixels at 600 DPI
/// (`curvew`): 7 pixels, or 0.3 mm, for a contour.
fn half_stroke_width_600_dpi(symbol: LineSymbol) -> f64 {
    match symbol {
        LineSymbol::IndexContour102 => 3.5,
        LineSymbol::FormLine103 => 1.5,
        _ => 2.0,
    }
}

/// The world coordinates of the cell `[0][0]` of the elevation matrix of
/// `tile` (see [`crate::contours::smooth::get_elevation_matrix_from_dem`]),
/// whose `y` axis points north.
fn matrix_origin(tile: &Tile) -> (f64, f64) {
    (
        (tile.min_x - BUFFER as i64) as f64,
        (tile.min_y - BUFFER as i64) as f64,
    )
}

/// The steepness of the terrain at each cell of an elevation matrix, indexed
/// `[x][y]` as the matrix is. Zero in the first 6 and the last 9 cells of
/// each axis.
pub struct Steepness(Vec<Vec<f64>>);

impl Steepness {
    /// The steepness of the elevation matrix `avg_alt`, which has a row and
    /// a column of padding at its end.
    // The index loops are kept as in Karttapullautin, to compare with its code.
    #[allow(clippy::needless_range_loop)]
    pub fn new(avg_alt: &[Vec<f64>]) -> Self {
        let sxmax = avg_alt.len() - 2;
        let symax = avg_alt[0].len() - 2;
        let mut steepness = vec![vec![0.0f64; symax + 2]; sxmax + 2];

        for i in 6..(sxmax - 7) {
            for j in 6..(symax - 7) {
                let mut det: f64 = 0.0;
                let mut high: f64 = f64::MIN;

                let xyz_i_m4_j = avg_alt[i - 4][j];
                let xyz_i_j = avg_alt[i][j];
                let xyz_i_4_j = avg_alt[i + 4][j];
                let xyz_i_j_m4 = avg_alt[i][j - 4];
                let xyz_i_j_4 = avg_alt[i][j + 4];
                let xyz_i_m4_j_m4 = avg_alt[i - 4][j - 4];
                let xyz_i_4_j_4 = avg_alt[i + 4][j + 4];
                let xyz_i_m4_j_4 = avg_alt[i - 4][j + 4];
                let xyz_i_4_j_m4 = avg_alt[i + 4][j - 4];

                let mut temp = (xyz_i_m4_j - xyz_i_j).abs() / 4.0;
                let temp2 = (xyz_i_j - xyz_i_4_j).abs() / 4.0;
                let det2 = (xyz_i_j - 0.5 * (xyz_i_m4_j + xyz_i_4_j)).abs()
                    - 0.05 * (xyz_i_m4_j - xyz_i_4_j).abs();
                let mut porr = (((avg_alt[i - 6][j] - avg_alt[i + 6][j]) / 12.0).abs()
                    - ((avg_alt[i - 3][j] - avg_alt[i + 3][j]) / 6.0).abs())
                .abs();

                if det2 > det {
                    det = det2;
                }
                if temp2 < temp {
                    temp = temp2;
                }
                if temp > high {
                    high = temp;
                }

                let mut temp = (xyz_i_j_m4 - xyz_i_j).abs() / 4.0;
                let temp2 = (xyz_i_j - xyz_i_j_m4).abs() / 4.0;
                let det2 = (xyz_i_j - 0.5 * (xyz_i_j_m4 + xyz_i_j_4)).abs()
                    - 0.05 * (xyz_i_j_m4 - xyz_i_j_4).abs();
                let porr2 = (((avg_alt[i][j - 6] - avg_alt[i][j + 6]) / 12.0).abs()
                    - ((avg_alt[i][j - 3] - avg_alt[i][j + 3]) / 6.0).abs())
                .abs();

                if porr2 > porr {
                    porr = porr2;
                }
                if det2 > det {
                    det = det2;
                }
                if temp2 < temp {
                    temp = temp2;
                }
                if temp > high {
                    high = temp;
                }

                let mut temp = (xyz_i_m4_j_m4 - xyz_i_j).abs() / 5.6;
                let temp2 = (xyz_i_j - xyz_i_4_j_4).abs() / 5.6;
                let det2 = (xyz_i_j - 0.5 * (xyz_i_m4_j_m4 + xyz_i_4_j_4)).abs()
                    - 0.05 * (xyz_i_m4_j_m4 - xyz_i_4_j_4).abs();
                let porr2 = (((avg_alt[i - 6][j - 6] - avg_alt[i + 6][j + 6]) / 17.0).abs()
                    - ((avg_alt[i - 3][j - 3] - avg_alt[i + 3][j + 3]) / 8.5).abs())
                .abs();

                if porr2 > porr {
                    porr = porr2;
                }
                if det2 > det {
                    det = det2;
                }
                if temp2 < temp {
                    temp = temp2;
                }
                if temp > high {
                    high = temp;
                }

                let mut temp = (xyz_i_m4_j_4 - xyz_i_j).abs() / 5.6;
                let temp2 = (xyz_i_j - xyz_i_4_j_m4).abs() / 5.6;
                let det2 = (xyz_i_j - 0.5 * (xyz_i_4_j_m4 + xyz_i_m4_j_4)).abs()
                    - 0.05 * (xyz_i_4_j_m4 - xyz_i_m4_j_4).abs();
                let porr2 = (((avg_alt[i + 6][j - 6] - avg_alt[i - 6][j + 6]) / 17.0).abs()
                    - ((avg_alt[i + 3][j - 3] - avg_alt[i - 3][j + 3]) / 8.5).abs())
                .abs();

                if porr2 > porr {
                    porr = porr2;
                }
                if det2 > det {
                    det = det2;
                }
                if temp2 < temp {
                    temp = temp2;
                }
                if temp > high {
                    high = temp;
                }

                let mut val = 12.0 * high / (1.0 + 8.0 * det);
                if porr > 0.25 * 0.67 / (0.3 + FORMLINE_STEEPNESS) {
                    val = 0.01;
                }
                if high > val {
                    val = high;
                }

                steepness[i][j] = val;
            }
        }

        Self(steepness)
    }

    /// Whether the terrain is gentle enough for a form line at one of the
    /// 4 cells whose south-west one is `[x][y]`.
    fn is_gentle_around(&self, x: usize, y: usize) -> bool {
        let steepness = &self.0;
        steepness[x][y] < FORMLINE_STEEPNESS
            || steepness[x][y + 1] < FORMLINE_STEEPNESS
            || steepness[x + 1][y] < FORMLINE_STEEPNESS
            || steepness[x + 1][y + 1] < FORMLINE_STEEPNESS
    }
}

/// A smoothed contour with its symbol, and the vertices kept if it is a
/// form line, in world coordinates.
pub struct CulledContour {
    pub symbol: LineSymbol,
    pub elevation: f64,
    /// Whether it closes around lower ground, which draws it purple.
    pub depression: bool,
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    /// The vertices kept, for a form line.
    formline: Option<KeptVertices>,
}

/// The vertices of a form line that are kept, where the terrain is gentle.
struct KeptVertices {
    /// Whether each vertex is kept (`help2`).
    kept: Vec<bool>,
    /// Whether the form line is a small ring kept whole (`smallringtest`),
    /// whatever `kept` says.
    whole_ring: bool,
}

impl CulledContour {
    /// Whether the segment from the vertex `index - 1` to the vertex `index`
    /// is drawn.
    fn is_drawn(&self, index: usize) -> bool {
        self.formline
            .as_ref()
            .is_none_or(|formline| formline.whole_ring || formline.kept[index])
    }

    /// The kept parts of a form line, each from the end of its first drawn
    /// segment, as in Karttapullautin. Empty for a contour.
    pub fn formline_parts(&self) -> Vec<Vec<Point>> {
        if self.formline.is_none() {
            return vec![];
        }
        let mut parts = vec![];
        let mut part: Option<Vec<Point>> = None;
        for index in 1..self.x.len() {
            if self.is_drawn(index) {
                part.get_or_insert_with(Vec::new)
                    .push(Point::new(self.x[index], self.y[index]));
            } else if let Some(part) = part.take() {
                parts.push(part);
            }
        }
        parts.extend(part);
        parts
    }

    /// The contour as a map feature, if it is not a form line, whose parts
    /// are the features.
    pub fn contour_feature(&self) -> Option<MapFeature> {
        if self.formline.is_some() {
            return None;
        }
        self.line_feature(self.symbol)
    }

    /// The form line as a map feature of the base map, whole, whatever parts
    /// of it are kept, on [`LineSymbol::GeneratedFormLine103_2`]. `None` for a
    /// contour.
    pub fn whole_formline_feature(&self) -> Option<MapFeature> {
        self.formline.as_ref()?;
        self.line_feature(LineSymbol::GeneratedFormLine103_2)
    }

    fn line_feature(&self, symbol: LineSymbol) -> Option<MapFeature> {
        if self.x.len() < 2 {
            return None;
        }
        let points = self
            .x
            .iter()
            .zip(&self.y)
            .map(|(x, y)| Point::new(*x, *y))
            .collect();
        Some(MapFeature::Line(symbol, Polyline::new(points)))
    }
}

/// Gives `smoothed_contours`, on the elevation matrix `avg_alt` of `tile`
/// whose steepness is `steepness`, their symbols, and culls the form lines:
/// only their parts where the terrain is gentle are kept.
pub fn cull_formlines(
    tile: &Tile,
    avg_alt: &[Vec<f64>],
    steepness: &Steepness,
    smoothed_contours: Vec<SmoothedContour>,
) -> Vec<CulledContour> {
    let (xstart, ystart) = matrix_origin(tile);
    smoothed_contours
        .into_iter()
        .map(|smoothed_contour| {
            let depression =
                is_contour_depression(&smoothed_contour, xstart, ystart, avg_alt, DEM_CELL_SIZE);
            let (x, y, elevation) = smoothed_contour;
            let symbol = get_contour_symbol(elevation);
            let formline = (symbol == LineSymbol::FormLine103)
                .then(|| keep_formline_vertices(&x, &y, steepness, (xstart, ystart)));
            CulledContour {
                symbol,
                elevation,
                depression,
                x,
                y,
                formline,
            }
        })
        .collect()
}

/// The vertices of the form line (`x_array`, `y_array`) that are kept: those
/// where the terrain is gentle, extended, with the short gaps between them.
// The index loops are kept as in Karttapullautin, to compare with its code.
#[allow(clippy::needless_range_loop)]
fn keep_formline_vertices(
    x_array: &[f64],
    y_array: &[f64],
    steepness: &Steepness,
    (xstart, ystart): (f64, f64),
) -> KeptVertices {
    let len = x_array.len();
    let is_ring = x_array.first() == x_array.last() && y_array.first() == y_array.last();
    let mut help = vec![false; len];
    let mut help2 = vec![true; len];

    for i in 0..len {
        let xx = ((x_array[i] - xstart) / DEM_CELL_SIZE).floor();
        let yy = ((y_array[i] - ystart) / DEM_CELL_SIZE).floor();
        help[i] = steepness.is_gentle_around(xx as usize, yy as usize);
    }
    for i in 5..len.saturating_sub(6) {
        let mut apu = 0;
        for j in (i - 5)..(i + 4) {
            if help[j] {
                apu += 1;
            }
        }
        if apu < 5 {
            help2[i] = false;
        }
    }

    // Added
    if len > 6 {
        for i in 0..6 {
            help2[i] = help2[6]
        }
        for i in (len - 6)..len {
            help2[i] = help2[len - 7]
        }
    }

    let mut on = 0.0;
    for i in 0..len {
        if help2[i] {
            on = FORMLINE_ADDITION
        }
        if on > 0.0 {
            help2[i] = true;
            on -= 1.0;
        }
    }
    if is_ring && on > 0.0 {
        let mut i = 0;
        while i < len && on > 0.0 {
            help2[i] = true;
            on -= 1.0;
            i += 1;
        }
    }
    let mut on = 0.0;
    for i in 0..len {
        let ii = len - i - 1;
        if help2[ii] {
            on = FORMLINE_ADDITION
        }
        if on > 0.0 {
            help2[ii] = true;
            on -= 1.0;
        }
    }
    if is_ring && on > 0.0 {
        let mut i = (len - 1) as i32;
        while i > -1 && on > 0.0 {
            help2[i as usize] = true;
            on -= 1.0;
            i -= 1;
        }
    }
    // Let's not break small form line rings
    let mut smallringtest = false;
    if is_ring && len < SMALL_RING_VERTICES {
        for i in 1..len {
            if help2[i] {
                smallringtest = true
            }
        }
    }
    // Let's draw short gaps together
    if !smallringtest {
        let mut tester = 1;
        for i in 1..len {
            if help2[i] {
                if tester < i && ((i - tester) as u32) < MINIMUM_GAP {
                    for j in tester..(i + 1) {
                        help2[j] = true;
                    }
                }
                tester = i;
            }
        }
        // Ring handling
        if is_ring && len < 2 {
            let mut i = 1;
            while i < len && !help2[i] {
                i += 1
            }
            let mut j = len - 1;
            while j > 1 && !help2[i] {
                j -= 1
            }
            if ((len - j + i - 1) as u32) < MINIMUM_GAP && j > i {
                for k in 0..(i + 1) {
                    help2[k] = true
                }
                for k in j..len {
                    help2[k] = true
                }
            }
        }
    }

    KeptVertices {
        kept: help2,
        whole_ring: smallringtest,
    }
}

/// Draws `contours` on a transparent image of the map of `transform`: each
/// stroke as a grid of 1 pixel wide segments, and the form lines dashed.
// The index loops are kept as in Karttapullautin, to compare with its code.
#[allow(clippy::needless_range_loop)]
pub fn draw_contours(contours: &[CulledContour], transform: &RenderTransform) -> RgbaImage {
    let pixel_scale = f64::from(transform.dpi_resolution()) / 600.0;
    let dashlength = DASH_LENGTH_600_DPI * pixel_scale;
    let gaplength = GAP_LENGTH_600_DPI * pixel_scale;
    let formline_padding = FORMLINE_PADDING_600_DPI * pixel_scale;
    let mut img = RgbaImage::from_pixel(transform.width(), transform.height(), TRANSPARENT);

    for contour in contours {
        let color = if contour.depression { PURPLE } else { BROWN };
        let (x, y): (Vec<f64>, Vec<f64>) = contour
            .x
            .iter()
            .zip(&contour.y)
            .map(|(&x, &y)| transform.world_to_px(x, y))
            .unzip();
        let curvew = pixel_scale * half_stroke_width_600_dpi(contour.symbol);

        let Some(formline) = &contour.formline else {
            for i in 1..x.len() {
                let mut n = -curvew;
                while n < curvew {
                    let mut m = -curvew;
                    while m < curvew {
                        let start = ((x[i - 1] + n) as f32, (y[i - 1] + m) as f32);

                        let end = ((x[i] + n) as f32, (y[i] + m) as f32);

                        draw_line_segment_mut(&mut img, start, end, color);
                        m += 1.0;
                    }
                    n += 1.0;
                }
            }
            continue;
        };

        let help2 = &formline.kept;
        let mut linedist = 0.0;
        let mut onegapdone = false;
        let mut gap = 0.0;

        for i in 1..x.len() {
            if !contour.is_drawn(i) {
                continue;
            }
            let step = ((x[i - 1] - x[i]).powi(2) + (y[i - 1] - y[i]).powi(2)).sqrt();
            if i < 4 {
                linedist = 0.0
            }
            linedist += step;
            if linedist > dashlength && i > 10 && i + 11 < x.len() {
                let mut sum = 0.0;
                for k in (i - 4)..(i + 6) {
                    sum += ((x[k - 1] - x[k]).powi(2) + (y[k - 1] - y[k]).powi(2)).sqrt()
                }
                let mut toonearend = false;
                for k in (i - 10)..(i + 10) {
                    if !help2[k] {
                        toonearend = true;
                        break;
                    }
                }
                if !toonearend
                    && ((x[i - 5] - x[i + 5]).powi(2) + (y[i - 5] - y[i + 5]).powi(2)).sqrt()
                        * 1.138
                        > sum
                {
                    linedist = 0.0;
                    gap = gaplength;
                    onegapdone = true;
                }
            }
            if !onegapdone && i + 9 < x.len() && i > 6 {
                gap = gaplength * 0.82;
                onegapdone = true;
                linedist = 0.0
            }
            if gap > 0.0 {
                gap -= step;
                if gap < 0.0 && onegapdone && step > 0.0 {
                    let mut n = -curvew - formline_padding;
                    while n < curvew + formline_padding {
                        let mut m = -curvew - formline_padding;
                        while m < curvew + formline_padding {
                            let start = (
                                ((-x[i - 1] * gap + (step + gap) * x[i]) / step + n) as f32,
                                ((-y[i - 1] * gap + (step + gap) * y[i]) / step + m) as f32,
                            );

                            let end = ((x[i] + n) as f32, (y[i] + m) as f32);

                            draw_line_segment_mut(&mut img, start, end, color);
                            m += 1.0;
                        }
                        n += 1.0;
                    }
                    gap = 0.0;
                }
            } else {
                let mut n = -curvew - formline_padding;
                while n < curvew + formline_padding {
                    let mut m = -curvew - formline_padding;
                    while m < curvew + formline_padding {
                        let start = ((x[i - 1] + n) as f32, (y[i - 1] + m) as f32);

                        let end = ((x[i] + n) as f32, (y[i] + m) as f32);

                        draw_line_segment_mut(&mut img, start, end, color);
                        m += 1.0;
                    }
                    n += 1.0;
                }
            }
        }
    }

    img
}

const INDEX_CONTOUR_INTERVAL: f64 = 25.;
const CONTOUR_INTERVAL: f64 = 5.0;

/// Returns the ISOM symbol of a smoothed contour at `elevation`. Half-interval
/// contours are form line candidates: only their culled parts are drawn.
pub fn get_contour_symbol(elevation: f64) -> LineSymbol {
    let rounded_elevation = elevation.round() as isize;

    if rounded_elevation % INDEX_CONTOUR_INTERVAL as isize == 0 {
        LineSymbol::IndexContour102
    } else if rounded_elevation % CONTOUR_INTERVAL as isize != 0
        && (elevation * 2.).round() as isize % CONTOUR_INTERVAL as isize == 0
    {
        LineSymbol::FormLine103
    } else {
        LineSymbol::Contour101
    }
}

fn is_contour_depression(
    (x_array, y_array, elevation): &SmoothedContour,
    xstart: f64,
    ystart: f64,
    avg_alt: &[Vec<f64>],
    dem_cell_size: f64,
) -> bool {
    let is_closed = x_array.first() == x_array.last() && y_array.first() == y_array.last();

    if !is_closed {
        return false;
    }

    if x_array.len() < 4 || y_array.len() < 4 {
        return false;
    }

    let Some((px, py)) = find_interior_point(x_array, y_array) else {
        return false;
    };

    let inside_elevation = get_point_elevation_from_dem_bilinear_interpolation(
        px,
        py,
        xstart,
        ystart,
        dem_cell_size,
        avg_alt,
    );

    if inside_elevation.is_nan() {
        return false;
    }

    inside_elevation < *elevation
}

/// Finds a point well inside a contour using a fixed number of horizontal and
/// vertical scan lines. This makes the work depend on contour complexity rather
/// than contour area. The previous 2 m grid search tested every grid point
/// against every edge, which could take effectively forever on large contours.
fn find_interior_point(x_array: &[f64], y_array: &[f64]) -> Option<(f64, f64)> {
    const SCAN_LINE_COUNT: usize = 9;

    if x_array.len() < 4 || x_array.len() != y_array.len() {
        return None;
    }

    let contour_min_x = x_array.iter().copied().fold(f64::INFINITY, f64::min);
    let contour_max_x = x_array.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let contour_min_y = y_array.iter().copied().fold(f64::INFINITY, f64::min);
    let contour_max_y = y_array.iter().copied().fold(f64::NEG_INFINITY, f64::max);

    if !contour_min_x.is_finite()
        || !contour_max_x.is_finite()
        || !contour_min_y.is_finite()
        || !contour_max_y.is_finite()
    {
        return None;
    }

    let mut candidates = Vec::with_capacity(SCAN_LINE_COUNT * 2);

    for index in 1..=SCAN_LINE_COUNT {
        let fraction = index as f64 / (SCAN_LINE_COUNT + 1) as f64;
        let scan_y = contour_min_y + fraction * (contour_max_y - contour_min_y);

        if let Some((start_x, end_x)) = widest_scan_line_interval(scan_y, x_array, y_array) {
            candidates.push(((start_x + end_x) / 2.0, scan_y));
        }

        let scan_x = contour_min_x + fraction * (contour_max_x - contour_min_x);

        if let Some((start_y, end_y)) = widest_scan_line_interval(scan_x, y_array, x_array) {
            candidates.push((scan_x, (start_y + end_y) / 2.0));
        }
    }

    candidates
        .into_iter()
        .filter(|(x, y)| point_in_polygon(*x, *y, x_array, y_array))
        .max_by(|(x1, y1), (x2, y2)| {
            min_distance_to_edges(*x1, *y1, x_array, y_array)
                .total_cmp(&min_distance_to_edges(*x2, *y2, x_array, y_array))
        })
}

/// Returns the widest interior interval along a scan line. `scan_coordinates`
/// are perpendicular to the scan line and `interval_coordinates` run along it.
fn widest_scan_line_interval(
    scan_position: f64,
    interval_coordinates: &[f64],
    scan_coordinates: &[f64],
) -> Option<(f64, f64)> {
    let mut intersections = Vec::new();
    let mut previous = interval_coordinates.len() - 1;

    for current in 0..interval_coordinates.len() {
        let current_scan = scan_coordinates[current];
        let previous_scan = scan_coordinates[previous];

        if (current_scan > scan_position) != (previous_scan > scan_position) {
            let current_interval = interval_coordinates[current];
            let previous_interval = interval_coordinates[previous];
            let intersection = previous_interval
                + (scan_position - previous_scan) * (current_interval - previous_interval)
                    / (current_scan - previous_scan);

            if intersection.is_finite() {
                intersections.push(intersection);
            }
        }

        previous = current;
    }

    intersections.sort_by(f64::total_cmp);
    intersections
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[start, end]| (start, end))
        .max_by(|(start1, end1), (start2, end2)| (end1 - start1).total_cmp(&(end2 - start2)))
}

fn point_in_polygon(x: f64, y: f64, x_array: &[f64], y_array: &[f64]) -> bool {
    let mut inside = false;
    let mut j = x_array.len() - 1;

    for i in 0..x_array.len() {
        let xi = x_array[i];
        let yi = y_array[i];
        let xj = x_array[j];
        let yj = y_array[j];

        let intersect =
            ((yi > y) != (yj > y)) && (x < (xj - xi) * (y - yi) / (yj - yi + f64::EPSILON) + xi);

        if intersect {
            inside = !inside;
        }

        j = i;
    }
    inside
}

fn min_distance_to_edges(x: f64, y: f64, x_array: &[f64], y_array: &[f64]) -> f64 {
    let mut min_dist = f64::MAX;

    for i in 1..x_array.len() {
        let x1 = x_array[i - 1];
        let y1 = y_array[i - 1];
        let x2 = x_array[i];
        let y2 = y_array[i];

        let dist = distance_point_to_segment(x, y, x1, y1, x2, y2);

        if dist < min_dist {
            min_dist = dist;
        }
    }

    min_dist
}

fn distance_point_to_segment(px: f64, py: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    let dx = x2 - x1;
    let dy = y2 - y1;

    if dx == 0.0 && dy == 0.0 {
        return ((px - x1).powi(2) + (py - y1).powi(2)).sqrt();
    }

    let t = ((px - x1) * dx + (py - y1) * dy) / (dx * dx + dy * dy);
    let t = t.clamp(0.0, 1.0);
    let proj_x = x1 + t * dx;
    let proj_y = y1 + t * dy;
    ((px - proj_x).powi(2) + (py - proj_y).powi(2)).sqrt()
}

fn get_point_elevation_from_dem_bilinear_interpolation(
    x: f64,
    y: f64,
    xstart: f64,
    ystart: f64,
    dem_cell_size: f64,
    avg_alt: &[Vec<f64>],
) -> f64 {
    let poin_local_x = (x - xstart) / dem_cell_size;
    let poin_local_y = (y - ystart) / dem_cell_size;

    if poin_local_x.is_nan() || poin_local_y.is_nan() || poin_local_x < 0.0 || poin_local_y < 0.0 {
        return f64::NAN;
    }

    let x0 = poin_local_x.floor() as usize;
    let y0 = poin_local_y.floor() as usize;
    let x1 = x0 + 1;
    let y1 = y0 + 1;

    if x1 >= avg_alt.len() || y1 >= avg_alt[0].len() {
        return f64::NAN;
    }

    let fx = poin_local_x - x0 as f64;
    let fy = poin_local_y - y0 as f64;

    let v00 = avg_alt[x0][y0];
    let v10 = avg_alt[x1][y0];
    let v01 = avg_alt[x0][y1];
    let v11 = avg_alt[x1][y1];

    if v00.is_nan() || v10.is_nan() || v01.is_nan() || v11.is_nan() {
        return f64::NAN;
    }

    let v0 = v00 * (1.0 - fx) + v10 * fx;
    let v1 = v01 * (1.0 - fx) + v11 * fx;
    v0 * (1.0 - fy) + v1 * fy
}

#[cfg(test)]
mod tests {
    use super::{cull_formlines, draw_contours, find_interior_point, point_in_polygon, Steepness};
    use crate::{
        config::Config,
        constants::BUFFER,
        geo::transform::RenderTransform,
        map::features::{LineSymbol, MapFeature},
        tile::Tile,
    };

    /// A 100 m tile.
    fn tile() -> Tile {
        Tile {
            lidar_dir_path: "lidar".into(),
            render_dir_path: "render".into(),
            min_x: 900_000,
            min_y: 6_400_000,
            max_x: 900_100,
            max_y: 6_400_100,
        }
    }

    /// The elevation matrix of [`tile`], at `slope` metres per metre up to
    /// the east.
    fn elevation_matrix(slope: f64) -> Vec<Vec<f64>> {
        let cells = (100 + 2 * BUFFER) / 2 + 2;
        (0..cells)
            .map(|x| vec![x as f64 * 2.0 * slope; cells])
            .collect()
    }

    /// A line across [`tile`], 50 m north of its south edge, from `start` to
    /// `end` metres east of its west edge, with a vertex every metre.
    fn line_across(start: i32, end: i32) -> (Vec<f64>, Vec<f64>) {
        let tile = tile();
        let x: Vec<f64> = (start..=end)
            .map(|i| tile.min_x as f64 + f64::from(i))
            .collect();
        let y = vec![tile.min_y as f64 + 50.0; x.len()];
        (x, y)
    }

    /// The elevation matrix of [`tile`], flat but for a band from `start` to
    /// `end` metres east of its west edge, rising 1 metre every 2 metres to
    /// the east.
    fn steep_band(start: f64, end: f64) -> Vec<Vec<f64>> {
        let cells = (100 + 2 * BUFFER) / 2 + 2;
        (0..cells)
            .map(|x| {
                let east = x as f64 * 2.0 - BUFFER as f64;
                vec![(east.clamp(start, end) - start) * 0.5; cells]
            })
            .collect()
    }

    /// A closed form line of `vertices` vertices, plus the first one again,
    /// around a circle of `radius` metres centred `east` metres east of the
    /// west edge of [`tile`] and 50 metres north of its south edge.
    fn ring(east: f64, radius: f64, vertices: usize) -> (Vec<f64>, Vec<f64>) {
        let tile = tile();
        let (center_x, center_y) = (tile.min_x as f64 + east, tile.min_y as f64 + 50.0);
        (0..=vertices)
            .map(|i| {
                let angle = std::f64::consts::TAU * (i % vertices) as f64 / vertices as f64;
                (
                    center_x + radius * angle.cos(),
                    center_y + radius * angle.sin(),
                )
            })
            .unzip()
    }

    /// The kept parts of the form line (`x`, `y`) on `avg_alt`, as their
    /// numbers of vertices.
    fn kept_parts(avg_alt: &[Vec<f64>], (x, y): (Vec<f64>, Vec<f64>)) -> Vec<usize> {
        let contours = cull_formlines(
            &tile(),
            avg_alt,
            &Steepness::new(avg_alt),
            vec![(x, y, 2.5)],
        );
        contours[0].formline_parts().iter().map(Vec::len).collect()
    }

    #[test]
    fn joins_the_gaps_of_a_form_line_shorter_than_the_minimum_gap() {
        let line = || line_across(-150, 250);
        let whole = line().0.len() - 1;

        // Steep from 34 to 66 m: the kept parts, extended by 17 vertices on
        // each side, leave a gap shorter than 30 vertices, which is joined.
        assert_eq!(kept_parts(&steep_band(30.0, 70.0), line()), [whole]);
        // Steep from 4 to 96 m: a gap of 60 vertices.
        let parts = kept_parts(&steep_band(0.0, 100.0), line());
        assert_eq!(parts, [170, 170]);
        assert_eq!(whole - parts.iter().sum::<usize>(), 60);
    }

    #[test]
    fn keeps_a_small_ring_whole_if_any_part_of_it_is_kept() {
        // Half of the ring is on the steep ground east of its centre.
        let avg_alt = steep_band(50.0, 200.0);

        // 121 vertices with the closing one.
        assert_eq!(kept_parts(&avg_alt, ring(50.0, 30.0, 120)), [120]);
        assert_eq!(kept_parts(&avg_alt, ring(50.0, 30.0, 121)), [110]);
    }

    #[test]
    fn culls_and_draws_form_lines_of_a_few_vertices() {
        let avg_alt = steep_band(0.0, 0.0);
        let config = Config {
            dpi_resolution: 600.0,
            ..Config::default()
        };
        let transform = RenderTransform::for_tile(&tile(), &config);

        for vertices in 1..=12 {
            let (x, y) = line_across(0, vertices - 1);
            let contours = cull_formlines(
                &tile(),
                &avg_alt,
                &Steepness::new(&avg_alt),
                vec![(x, y, 2.5)],
            );
            let drawn = draw_contours(&contours, &transform);

            let parts: Vec<usize> = contours[0].formline_parts().iter().map(Vec::len).collect();
            let expected = if vertices > 1 {
                vec![vertices as usize - 1]
            } else {
                vec![]
            };
            assert_eq!(parts, expected, "{vertices} vertices");
            assert_eq!(drawn.pixels().any(|pixel| pixel[3] > 0), vertices > 1);
        }
    }

    #[test]
    fn keeps_the_form_lines_where_the_terrain_is_gentle_only() {
        let (x, y) = line_across(-150, 250);
        let parts = |slope: f64, elevation: f64| {
            let avg_alt = elevation_matrix(slope);
            let contours = cull_formlines(
                &tile(),
                &avg_alt,
                &Steepness::new(&avg_alt),
                vec![(x.clone(), y.clone(), elevation)],
            );
            assert_eq!(contours.len(), 1);
            (
                contours[0].formline_parts(),
                contours[0].contour_feature().is_some(),
            )
        };

        // A form line on flat ground is kept whole, but its first vertex.
        let (flat, is_contour) = parts(0.0, 2.5);
        assert!(!is_contour);
        assert_eq!(flat.len(), 1);
        assert_eq!(flat[0].len(), x.len() - 1);
        assert_eq!(flat[0][0].x, x[1]);
        // And dropped on a 10% slope.
        assert_eq!(parts(0.1, 2.5).0, vec![] as Vec<Vec<shapefile::Point>>);
        // A contour is never culled.
        let (contour_parts, is_contour) = parts(0.1, 5.0);
        assert!(contour_parts.is_empty() && is_contour);
    }

    #[test]
    fn gives_the_form_lines_whole_whatever_parts_are_kept() {
        let (x, y) = line_across(-150, 250);
        let whole_vertices = |elevation: f64| {
            // A 10% slope, where no part of a form line is kept.
            let avg_alt = elevation_matrix(0.1);
            let contours = cull_formlines(
                &tile(),
                &avg_alt,
                &Steepness::new(&avg_alt),
                vec![(x.clone(), y.clone(), elevation)],
            );
            assert!(contours[0].formline_parts().is_empty());
            match contours[0].whole_formline_feature() {
                Some(MapFeature::Line(LineSymbol::GeneratedFormLine103_2, line)) => {
                    Some(line.parts()[0].len())
                }
                Some(feature) => panic!("unexpected feature {feature:?}"),
                None => None,
            }
        };

        assert_eq!(whole_vertices(2.5), Some(x.len()));
        assert_eq!(whole_vertices(5.0), None);
    }

    #[test]
    fn draws_contours_at_the_scale_and_width_of_the_dpi_resolution() {
        let tile = tile();
        // Flat ground, where every form line is kept.
        let avg_alt = elevation_matrix(0.0);
        let steepness = Steepness::new(&avg_alt);
        let (x, y) = line_across(-(BUFFER as i32), 100 + BUFFER as i32);

        let transform = |dpi: f32| {
            let config = Config {
                dpi_resolution: dpi,
                ..Config::default()
            };
            RenderTransform::for_tile(&tile, &config)
        };
        // The rows of the widest column of the line at `elevation`, form
        // lines having gaps.
        let stroke_rows = |dpi: f32, elevation: f64| -> Vec<u32> {
            let transform = transform(dpi);
            let contours = cull_formlines(
                &tile,
                &avg_alt,
                &steepness,
                vec![(x.clone(), y.clone(), elevation)],
            );
            let image = draw_contours(&contours, &transform);
            (0..transform.width())
                .map(|column| {
                    (0..transform.height())
                        .filter(|&row| image.get_pixel(column, row)[3] > 0)
                        .collect::<Vec<u32>>()
                })
                .max_by_key(Vec::len)
                .unwrap()
        };

        // Index contour, contour and form line.
        for (elevation, expected_widths) in [(25.0, [4, 7, 14]), (5.0, [2, 4, 8]), (2.5, [2, 4, 8])]
        {
            let mut widths = vec![];
            for dpi in [300.0, 600.0, 1200.0] {
                let rows = stroke_rows(dpi, elevation);
                let center = rows.iter().sum::<u32>() as f32 / rows.len() as f32;
                let (_, expected) = transform(dpi).world_to_px(x[0], y[0]);
                // The strokes are offset from -w to w - 1 pixels and
                // truncated, which puts them up to 1.5 pixels north.
                assert!(
                    (f64::from(center) - expected).abs() < 2.0,
                    "{elevation} m at {dpi} DPI: {rows:?}"
                );
                widths.push(rows.len());
            }
            // The same width on paper: 7 strokes at 600 DPI are about 0.3 mm.
            assert_eq!(widths, expected_widths, "{elevation} m");
        }
    }

    #[test]
    fn finds_interior_point_for_large_contour_without_scanning_its_area() {
        let x = vec![0.0, 1_000_000.0, 1_000_000.0, 0.0, 0.0];
        let y = vec![0.0, 0.0, 1_000_000.0, 1_000_000.0, 0.0];

        let point = find_interior_point(&x, &y).unwrap();

        assert_eq!(point, (500_000.0, 500_000.0));
    }

    #[test]
    fn finds_interior_point_for_concave_contour() {
        let x = vec![0.0, 10.0, 10.0, 6.0, 6.0, 4.0, 4.0, 0.0, 0.0];
        let y = vec![0.0, 0.0, 10.0, 10.0, 4.0, 4.0, 10.0, 10.0, 0.0];

        let (point_x, point_y) = find_interior_point(&x, &y).unwrap();

        assert!(point_in_polygon(point_x, point_y, &x, &y));
    }
}
