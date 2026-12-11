//! The contour layer: the contours extracted from the DEM, smoothed and
//! culled into contours and form lines, drawn on the map and exported to
//! OCAD.

pub(crate) mod base_map;
pub(crate) mod extract;
pub(crate) mod formlines;
pub(crate) mod shapefile;
pub(crate) mod smooth;
use crate::{
    contours::formlines::{cull_formlines, draw_contours, CulledContour, Steepness},
    contours::shapefile::{contour_table, ContourRecord},
    contours::smooth::{get_elevation_matrix_from_dem, pullautin_smooth_contours},
    error::{Result, ResultContext},
    geo::transform::RenderTransform,
    map::features::{LineSymbol, MapFeature},
    raster::marching_squares::ContourLine,
    tile::{ShapefileArtifact, Tile},
};
use ::shapefile::{Polyline, Writer};
use image::RgbaImage;
use log::info;
use std::{fs::create_dir_all, time::Instant};

/// The form lines among the map features of the contour layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormLineFeatures {
    /// The parts of the form lines kept on the map.
    KeptParts,
    /// The form lines whole, whatever parts of them are kept, for the base
    /// map of the OCAD export.
    Whole,
}

/// Smooths `raw_contours`, culls their form lines, and returns the contour
/// layer of the map with the contours and the `formlines` as map features.
/// Writes the smoothed contours and the kept parts of the form lines to
/// their shapefiles.
pub fn generate_contours_with_pullautin_algorithme(
    tile: &Tile,
    raw_contours: Vec<ContourLine>,
    transform: &RenderTransform,
    formlines: FormLineFeatures,
) -> Result<(RgbaImage, Vec<MapFeature>)> {
    let avg_alt = get_elevation_matrix_from_dem(tile)?;

    let smoothed_contours = pullautin_smooth_contours(tile, &avg_alt, raw_contours)?;

    info!("Tile {}. Culling formlines and rendering contours", tile);
    let start = Instant::now();

    let steepness = Steepness::new(&avg_alt);
    let contours = cull_formlines(tile, &avg_alt, &steepness, smoothed_contours);
    let features = write_formlines(tile, &contours, formlines)?;
    let image = draw_contours(&contours, transform);

    info!(
        "Tile {}. Formlines and contours generated in {:.1?}",
        tile,
        start.elapsed()
    );

    Ok((image, features))
}

/// Writes the kept parts of the form lines of `contours` to
/// `formlines/formlines.shp`, and returns the `formlines` with the other
/// contours as map features, in the order of `contours`.
fn write_formlines(
    tile: &Tile,
    contours: &[CulledContour],
    formlines: FormLineFeatures,
) -> Result<Vec<MapFeature>> {
    let artifacts = tile.artifacts();
    let formlines_dir = artifacts.shapefile_dir(ShapefileArtifact::Formlines);
    create_dir_all(&formlines_dir).context(format!(
        "could not create formline directory `{}`",
        formlines_dir.display()
    ))?;
    let formlines_path = artifacts.shapefile(ShapefileArtifact::Formlines);
    let mut writer = Writer::from_path(&formlines_path, contour_table()).context(format!(
        "could not create formline shapefile `{}`",
        formlines_path.display()
    ))?;

    let mut features = vec![];
    // The parts of a single point are counted, but not written.
    let mut id: i32 = 0;
    for contour in contours {
        features.extend(contour.contour_feature());
        if formlines == FormLineFeatures::Whole {
            features.extend(contour.whole_formline_feature());
        }
        for part in contour.formline_parts() {
            if part.len() >= 2 {
                let record = ContourRecord {
                    // dBase Numeric fields are serialized from f64, even when
                    // they have zero decimal places and represent an integer
                    // identifier.
                    id: f64::from(id),
                    elevation: contour.elevation,
                };
                let polyline = Polyline::new(part);
                writer
                    .write_shape_and_record(&polyline, &record)
                    .context(format!(
                        "could not write formline to `{}`",
                        formlines_path.display()
                    ))?;
                if formlines == FormLineFeatures::KeptParts {
                    features.push(MapFeature::Line(LineSymbol::FormLine103, polyline));
                }
            }
            id += 1;
        }
    }

    Ok(features)
}
