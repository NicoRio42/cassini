use crate::error::{Result, ResultContext};
use image::{EncodableLayout, ImageBuffer, Pixel, PixelWithColorType};
use std::path::Path;

/// The georeferencing of an image without rotation, in a world file: an
/// image file name with a `w` replacing the last letter of its extension,
/// such as `full-map.pgw`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldFile {
    /// The ground size of a pixel, in metres.
    pub pixel_size: f64,
    /// The world position of the centre of the north-west pixel, as GDAL,
    /// QGIS and OCAD read it.
    pub center_x: f64,
    pub center_y: f64,
}

impl WorldFile {
    /// The georeferencing of an image of pixels `pixel_size` metres wide,
    /// whose north-west corner is at (`min_x`, `max_y`).
    pub fn from_north_west_corner(min_x: f64, max_y: f64, pixel_size: f64) -> Self {
        Self {
            pixel_size,
            center_x: min_x + pixel_size / 2.0,
            center_y: max_y - pixel_size / 2.0,
        }
    }

    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, self.to_string())
    }
}

/// Saves `image` to `png_path`, and `world_file`, its georeferencing, to
/// `pgw_path`.
pub fn save_georeferenced_png<P>(
    image: &ImageBuffer<P, Vec<P::Subpixel>>,
    world_file: WorldFile,
    png_path: &Path,
    pgw_path: &Path,
) -> Result<()>
where
    P: Pixel + PixelWithColorType,
    [P::Subpixel]: EncodableLayout,
{
    image
        .save(png_path)
        .context(format!("could not save `{}`", png_path.display()))?;
    world_file
        .write(pgw_path)
        .context(format!("could not create `{}`", pgw_path.display()))
}

impl std::fmt::Display for WorldFile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{:.10}\n0.0\n0.0\n{:.10}\n{:.6}\n{:.6}",
            self.pixel_size, -self.pixel_size, self.center_x, self.center_y
        )
    }
}

#[cfg(test)]
mod tests {
    use super::WorldFile;

    #[test]
    fn georeferences_an_image_from_its_north_west_corner() {
        assert_eq!(
            WorldFile::from_north_west_corner(1000.0, 2010.0, 2.0),
            WorldFile {
                pixel_size: 2.0,
                center_x: 1001.0,
                center_y: 2009.0,
            }
        );
    }

    #[test]
    fn writes_the_pixel_size_and_the_centre_of_the_north_west_pixel() {
        let world_file = WorldFile {
            pixel_size: 254.0 / 600.0,
            center_x: 899_999.903_666_7,
            center_y: 6_401_000.137_666_7,
        };
        assert_eq!(
            world_file.to_string(),
            "0.4233333333\n0.0\n0.0\n-0.4233333333\n899999.903667\n6401000.137667"
        );
    }
}
