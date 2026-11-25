//! The contour layer: the contours extracted from the DEM, smoothed and
//! culled into contours and form lines, drawn on the map and exported to
//! OCAD.

pub(crate) mod extract;
pub(crate) mod formlines;
pub(crate) mod shapefile;
pub(crate) mod smooth;
use crate::{
    contours::formlines::pullautin_cull_formlines_render_contours,
    contours::smooth::{get_elevation_matrix_from_dem, pullautin_smooth_contours},
    error::Result,
    geo::transform::RenderTransform,
    map::features::MapFeature,
    raster::marching_squares::ContourLine,
    tile::Tile,
};

/// Smooths `raw_contours`, renders them to `contours.png` and returns them,
/// with the culled form lines, as map features.
pub fn generate_contours_with_pullautin_algorithme(
    tile: &Tile,
    raw_contours: Vec<ContourLine>,
    transform: &RenderTransform,
) -> Result<Vec<MapFeature>> {
    let avg_alt = get_elevation_matrix_from_dem(tile)?;

    let smoothed_contours = pullautin_smooth_contours(tile, &avg_alt, raw_contours)?;

    pullautin_cull_formlines_render_contours(tile, transform, &avg_alt, smoothed_contours)
}
