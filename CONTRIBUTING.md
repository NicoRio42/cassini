# Contributing

## Build prerequisites

- A Rust toolchain from [rustup](https://rustup.rs/), at least the `rust-version` of [Cargo.toml](Cargo.toml). CI pins the version it checks with in [.github/workflows/ci.yml](.github/workflows/ci.yml).
- The libraries Skia links against. On Ubuntu:

  ```sh
  sudo apt install libfontconfig1-dev libfreetype6-dev
  ```

- [Node.js](https://nodejs.org/), for the tests of the web interface (CI uses version 22).

Cassini needs no external tool at run time: no PDAL, GDAL or PROJ.

Always build with `--locked`, so that `Cargo.lock` is used as is:

```sh
cargo build --locked
cargo build --release --locked
```

## Checks

CI runs these on every push and pull request. Run them before committing:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --all-targets --locked
node --test tests/ui.test.cjs
```

CI also checks the dependencies with [cargo-deny](https://github.com/EmbarkStudios/cargo-deny), against [deny.toml](deny.toml): their security advisories, licences, duplicate versions and sources. To run it locally:

```sh
cargo install cargo-deny --locked
cargo deny check
```

Some of the tests are worth knowing about:

- **Dependency rules.** `src/dependency_rules.rs` checks the `crate::` and `super::` paths of every module against the levels of the module tree: the foundation (`error`, `config`, `tile`, `constants`, `files`, `geo`, `raster`, `formats`, `net`), then `lidar`, the map symbols (`map::features`, `map::style`, `map::trace`), the layers (`contours`, `cliffs`, `vegetation`, `vectors`), the outputs (`map::renderer`, `map::canvas`, `ocad`), `pipeline`, and the applications (`cli`, `ui`, `update`). A module may only use the levels before its own, and the layers never use each other. A new top-level module needs a level in that file.
- **Reference docs.** The usage blocks of [the CLI reference](docs/src/content/docs/reference/cli-reference.mdx) and the defaults table of [the configuration reference](docs/src/content/docs/reference/configuration-reference.mdx) are generated from clap and from `Config::default()`, and other tests check the defaults written in their text. After changing a command line option or a default, update the generated blocks with the command below, then review the diff and the text around it:

  ```sh
  CASSINI_UPDATE_DOCS=1 cargo test --locked reference_docs
  ```

- **Benchmarks.** Two tests are ignored by default because they measure performance. Run them with `cargo test --release --locked -- --ignored`.

## End-to-end check

The unit tests run on synthetic tiles. Before merging a change to the pipeline, run a batch on real tiles and compare its output with the output of the previous version. A change that should not change the maps, such as a refactoring, must give identical files.

1. Build both versions in release, and keep a copy of the executable of the previous one, for example `cp target/release/cassini /tmp/cassini-before`.
2. Run each version on its own copy of an output directory of an earlier run, so that its `.osm` files are reused and nothing is downloaded. `PATH=/nonexistent` makes sure no external tool is used:

   ```sh
   cp -r out-ign-poussebout /tmp/before
   PATH=/nonexistent /tmp/cassini-before batch -o /tmp/before --ocad in-poussebout-ign
   cp -r out-ign-poussebout /tmp/after
   PATH=/nonexistent target/release/cassini batch -o /tmp/after --ocad in-poussebout-ign
   ```

   A full batch of the 4 tiles of `in-poussebout-ign` takes about 20 s. To test only the render stage, run the batch again with `--skip-lidar` on the same directories: it reuses the LiDAR output of the previous run (it needs the `vegetation_layers.txt` and `dem_with_buffer.tif` that Cassini 0.19.0 and later write in each tile directory).
3. Compare the outputs:

   ```sh
   # Every file byte by byte
   diff -r --exclude='*.log' /tmp/before /tmp/after
   # The images pixel by pixel, with diff images
   cargo run --release --example compare_images -- /tmp/before /tmp/after --diff /tmp/diff
   # A raster cell by cell
   cargo run --release --example compare_rasters -- /tmp/before/<tile>/dem_with_buffer.tif /tmp/after/<tile>/dem_with_buffer.tif
   ```

   `examples/` also has `compare_shapefiles`, `crop_side_by_side` (the layers of two runs side by side, with their difference) and `measure_dem_render` (contour and cliff statistics of a run).

   The layers of the map (`vegetation.png`, `undergrowth.png`, `contours.png` and `cliffs.png`) are only written with `--debug-layers`. Give it to both runs to compare them, or to the run of the new version only when the previous one predates the option and always wrote them.

The test datasets (`in-*` directories) and the reference outputs (`out-*` directories) are not in the repository. The "Notes from completed steps" of [the DEM and vegetation plan](specs/plans/2026-11-25-dem-ign-and-vegetation-height.md) and of [the PDAL/GDAL rewrite plan](specs/plans/2026-11-24-pdal-gdal-rust-rewrite.md) list them, with what each one tests.

## Documentation

The documentation site is in [docs/](docs/), built with Astro Starlight. Update its guides and reference pages with any change visible to users, and record the change in [CHANGELOG.md](CHANGELOG.md).
