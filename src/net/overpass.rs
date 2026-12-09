//! The OpenStreetMap data of the tiles, from the Overpass API.

use log::{info, warn};
use reqwest::header::CONTENT_TYPE;
use std::{path::Path, time::Duration, time::Instant};

use crate::{
    constants::BUFFER,
    error::{Result, ResultContext},
    geo::projection::lambert93_to_wgs84,
    net::http::{self, Download, NeverCancelled, RetryPolicy},
    tile::{Tile, TileId},
};

const OVERPASS_API_URL: &str = "https://overpass-api.de/api/interpreter";

/// Downloads the OpenStreetMap data of `tile`, unless it is already in its
/// render directory.
pub fn download_osm_file_if_missing(tile: &Tile) -> Result<()> {
    let osm_path = tile.artifacts().osm();
    if osm_path.exists() {
        return Ok(());
    }
    download_osm_file(TileId::from(tile), &osm_path)
}

/// Downloads the OpenStreetMap data of `tile_id` and of the buffer around it
/// to `osm_file_path`.
pub fn download_osm_file(tile_id: TileId, osm_file_path: &Path) -> Result<()> {
    let TileId {
        min_x,
        min_y,
        max_x,
        max_y,
    } = tile_id;

    info!("Tile {tile_id}. Downloading osm file");

    let start = Instant::now();

    let (min_lon, min_lat) = lambert93_to_wgs84(
        (min_x - BUFFER as i64) as f64,
        (min_y - BUFFER as i64) as f64,
    );
    let (max_lon, max_lat) = lambert93_to_wgs84(
        (max_x + BUFFER as i64) as f64,
        (max_y + BUFFER as i64) as f64,
    );

    // Overpass Query
    let query = r#"
[out:xml][timeout:25];
(
  way["building"]({{bbox}});
  relation["building"]({{bbox}});
  way["natural"="water"]({{bbox}});
  relation["natural"="water"]({{bbox}});
  way["natural"="wetland"]({{bbox}});
  relation["natural"="wetland"]({{bbox}});
  way["landuse"="residential"]({{bbox}});
  relation["landuse"="residential"]({{bbox}});
  way["landuse"="railway"]({{bbox}});
  relation["landuse"="railway"]({{bbox}});
  way["landuse"="industrial"]({{bbox}});
  relation["landuse"="industrial"]({{bbox}});
  way["natural"="coastline"]({{bbox}});
  way["highway"]({{bbox}});
  way["waterway"]({{bbox}});
  way["railway"]({{bbox}});
  way["power"]({{bbox}});
  way["aerialway"]({{bbox}});
);
out body;
>;
out skel qt;
"#;

    // Replace {{bbox}} with your bounding box (south, west, north, east)
    let bbox = format!("{min_lat:.8},{min_lon:.8},{max_lat:.8},{max_lon:.8}");
    let formatted_query = query.replace("{{bbox}}", &bbox);
    let client = http::client(Some(Duration::from_secs(10)), Duration::from_secs(60))?;

    // The download goes to a temporary file, renamed when complete: an
    // existing `.osm` file is never downloaded again.
    http::download_to(
        osm_file_path,
        OVERPASS_API_URL,
        |client| {
            client
                .post(OVERPASS_API_URL)
                .body(formatted_query.clone())
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        },
        &Download {
            client: &client,
            policy: RetryPolicy::DOWNLOADS,
            cancel: &NeverCancelled,
            on_retry: &|error, delay, retries_left| {
                warn!(
                    "Overpass API request failed: {}. Retrying in {:.1?} ({} retries left)",
                    error.with_causes(),
                    delay,
                    retries_left
                )
            },
            on_progress: &|_, _| {},
            reject_documents: false,
        },
    )
    .context(format!("could not download vector data for tile {tile_id}"))?;

    let duration = start.elapsed();

    info!("Tile {tile_id}. Osm files downloaded in {duration:.1?}");

    Ok(())
}
