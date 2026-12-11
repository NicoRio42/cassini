# Changelog

## Unreleased

### Added

- **Upgrade command.** `cassini upgrade`, or `cassini update`, installs the latest version of Cassini, if it was installed with the install script. When Cassini runs in a terminal, it also checks in the background, at most once a day, whether there is a newer version, and suggests running `cassini upgrade` at the end of the command if there is. Set `CASSINI_NO_UPDATE_CHECK=1` to turn the check off. The Docker image doesn't check.
- `process` takes `-C/--config`, like `lidar`, `render` and `batch`.
- `--debug-layers` option of `process`, `render` and `batch`, to write the raster layers of the map to their own PNG files, as before (see below).
- `batch` warns when its tiles are not all the same size: only the tiles of the same size, side by side on one grid, are mosaicked together.
- **Base map for mappers.** `--ocad-base-map`, with `--ocad`, exports rawer data for mappers to redraw the map from: the form lines whole on the new symbol 103.002 "Generated form line", the contours every meter without smoothing on the new hidden symbol 101.002 "Raw contour" of the built-in symbol set, and background maps of the OCAD file: a slope image (`slopes.png`, or `merged-map-slopes.png` for a batch), and the open land in yellow, the medium vegetation density in green and the low vegetation density in purple, transparent elsewhere (`high_vegetation.png`, `medium_vegetation.png` and `low_vegetation.png`). The cliffs, boulders, boulder fields and vegetation areas are left out, mappers redrawing them from these images. A symbol set given with `--ocad-template` needs 101.002 and 103.002 line symbols. The contours every meter make the OCAD file about twice as large. The web interface offers it with the OCAD export.

### Fixed

- **Georeferencing and seams of the maps.** Every map layer, the merged map and the world files now share one pixel grid. The merged map no longer has a transparent column or row every few tiles, and features are no longer shifted by up to a pixel between layers. The world files (`.pgw`) now give the centre of the top-left pixel, as GDAL, QGIS and OCAD expect, in full precision, so the maps are no longer offset by half a pixel. A tile image is now 2362 or 2363 pixels wide at 600 DPI, depending on where the tile is.
- **Cliffs and vegetation at their cells' centre.** The cliff dots and the open land around high vegetation are now drawn at the centre of their cells instead of their north-west corner, which moved them 0.25 m and 0.5 m south-east of where the OCAD export puts them. Each 1 m vegetation cell now covers exactly its own pixels, so tile edges no longer show a yellow line at some DPI resolutions, such as 720 or 1200. Cells were drawn up to 0.64 pixels too wide before, so green areas are slightly smaller: 3 to 8% fewer green pixels on the test tiles. Cliffs and the open land around high vegetation next to a tile are drawn across its edge, so they are whole in the merged map.
- The tiles of a batch are processed in the same order on every run, so two runs give the same `merged-map.ocd`.
- Downloads retry a response cut short, and a failed Overpass download no longer leaves an `.osm.part` file behind.
- Updated dependencies, past 17 security advisories, among them some of the TLS library of the downloads.
- `batch` creates its output directory when it doesn't exist, instead of failing with `could not read output directory`.
- A tile of a batch that panics no longer stops the tiles after it on its thread, and the error names that tile rather than the first tile of the thread.

### Changed

- **Less memory for the map.** The render step no longer writes the layers of the map, `vegetation.png`, `undergrowth.png`, `contours.png` and `cliffs.png`, unless given `--debug-layers`: it keeps them in memory, and draws the vector symbols one layer at a time instead of on 13 full-size images at once. A 1 km tile at 600 DPI now needs about 180 MB instead of 330 MB, or 430 MB instead of 450 MB with `--ocad`, whose vectorization needs the most. The maps are unchanged.
- **Batch scheduling.** Each of the `--threads` threads of `batch` takes the next tile as soon as it is done with the previous one, instead of a fixed share of the tiles: a slow tile no longer holds back the tiles after it, and every thread works. 4 tiles on 3 threads used to run on 2 threads only. More tiles processed at once need more memory: lower `--threads` if a batch runs out of it.
- `cassini` without a command prints its help to the error output and exits with status 2, as for any other usage error, instead of exiting with status 0. The usage line now reads `cassini <COMMAND>`. In the help of `process` and `render`, `--shapefiles` comes before `--skip-vector`.

## 0.19.0

### Changed

- **Vegetation by height above the ground.** The low, medium and high vegetation layers are now sorted by the height of the points above the ground: up to 1 m, 1 m to 4 m and 4 m to 30 m. Only the unclassified and vegetation points (classes 1, 3, 4 and 5) count. The `--vegetation-layers lidar-class` option of `process`, `lidar` and `batch` keeps the previous layers, the LiDAR vegetation classes. The vegetation thresholds of `config.json` are unchanged, so the maps look different: you may want to retune them.
- **Half a meter DEM.** The DEM computed from the ground points has half a meter cells instead of one meter. A cell without ground points takes the mean of the ground points of its one meter block, so the contours stay about the same.
- **Faster LiDAR reading.** Only the coordinates and the classification of the points are decompressed from LiDAR HD's LAZ files.
- `batch --skip-lidar` reuses the filled DEM of each tile and its surroundings (`dem_with_buffer.tif`), which the LiDAR stage now writes, and the vegetation layers of the previous run, so it cannot be combined with `--vegetation-layers`. It stops, before deleting anything, if the LiDAR output of a tile comes from an earlier version: run a batch once without `--skip-lidar` after upgrading, and after adding or removing tiles.

### Added

- **Web UI.** `cassini ui` opens a local web page to select IGN LiDAR HD tiles on a map, by clicking them or by drawing a rectangle or a polygon. It downloads them with their DEMs into `in`, runs `batch` on them into `out`, and shows the generated map on top of the tiles. The page also edits the batch options and `config.json`. Pass `--port` to choose the port of the local server, and `--no-open` to not open the page in the default browser.
- The install scripts remove the `cassini` function that the installation guide used to have Docker users add to their `.bashrc` or PowerShell profile, which would otherwise keep running the Docker image instead of the installed executable. They keep a copy of each file they change, with a `.cassini-backup` extension.
- **IGN DEMs.** Put IGN's MNT LiDAR HD tiles next to the LiDAR files to use them instead of the DEM computed from the ground points, or pass one with `--dem` to `process` or `lidar`. See [Use IGN DEMs](https://cassini-map.com/guides/batch-mode#use-ign-dems). They give fewer cliffs, mostly isolated dots around the main cliff bands.
