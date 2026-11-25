//! Checks the direction of the dependencies between the modules, from the
//! `crate::` paths of every source file: each level of modules may only
//! depend on the levels before it.
//!
//! 1. The foundation, which knows nothing about maps.
//! 2. The LiDAR stage.
//! 3. The map symbols: the ISOM symbols, their styles, and the tracing of
//!    rasters into symbol areas, shared by the layers and the outputs.
//! 4. The layers of the map, which never depend on each other.
//! 5. The outputs, the PNG map and the OCAD file, which take the features
//!    of the layers without knowing where they come from.
//! 6. The pipeline, which runs everything above.
//! 7. The applications: the command line, which dispatches to the others,
//!    the web interface and the upgrade.

use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Foundation,
    Lidar,
    Symbols,
    Layer,
    Output,
    Pipeline,
    Application,
}

/// The module that the rules apply to: the first segment of a path, or the
/// first two for `map`, which holds the symbols and the PNG output.
fn rule_module(path: &[String]) -> Option<String> {
    let first = path.first()?;
    if first == "map" {
        return path.get(1).map(|second| format!("map::{second}"));
    }
    Some(first.clone())
}

fn level(module: &str) -> Level {
    match module {
        "error" | "config" | "tile" | "constants" | "files" | "geo" | "raster" | "formats"
        | "net" => Level::Foundation,
        "lidar" => Level::Lidar,
        "map::features" | "map::style" | "map::trace" => Level::Symbols,
        "contours" | "cliffs" | "vegetation" | "vectors" => Level::Layer,
        "map::renderer" | "map::canvas" | "ocad" => Level::Output,
        "pipeline" => Level::Pipeline,
        "cli" | "ui" | "update" => Level::Application,
        _ => panic!("module `{module}` has no level: add it to the dependency rules"),
    }
}

/// Whether `from` may depend on `to`.
fn is_allowed(from: &str, to: &str) -> bool {
    let top_level = |module: &str| module.split("::").next().unwrap().to_owned();
    let (from_level, to_level) = (level(from), level(to));
    if top_level(from) == top_level(to) {
        // Within a folder, except that `map` holds two levels.
        return to_level <= from_level;
    }
    match from_level {
        Level::Foundation | Level::Lidar => to_level == Level::Foundation,
        Level::Symbols => to_level <= Level::Symbols && to_level != Level::Lidar,
        Level::Layer | Level::Output => matches!(to_level, Level::Foundation | Level::Symbols),
        Level::Pipeline => to_level < Level::Pipeline,
        Level::Application => {
            matches!(to_level, Level::Foundation | Level::Pipeline)
                || (from == "cli" && matches!(to, "ui" | "update"))
        }
    }
}

/// The module path of the source file at `path`, relative to `src`.
fn module_path(path: &Path) -> Vec<String> {
    let mut segments: Vec<String> = path
        .with_extension("")
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    if segments.last().is_some_and(|last| last == "mod") {
        segments.pop();
    }
    segments
}

/// The paths after the `crate::` of `code`, with the groups of the `use`
/// declarations expanded, truncated to two segments.
fn crate_paths(code: &str) -> Vec<Vec<String>> {
    let mut paths = vec![];
    let mut rest = code;
    while let Some(index) = rest.find("crate::") {
        let preceded_by_identifier = rest[..index]
            .chars()
            .next_back()
            .is_some_and(|char| char.is_alphanumeric() || char == '_' || char == ':');
        rest = &rest[index + "crate::".len()..];
        if !preceded_by_identifier {
            paths.extend(use_tree(rest, vec![]));
        }
    }
    paths
}

/// The paths of the use tree at the start of `code`, after `prefix`.
fn use_tree(code: &str, prefix: Vec<String>) -> Vec<Vec<String>> {
    let code = code.trim_start();
    if let Some(group) = code.strip_prefix('{') {
        return split_group(group)
            .into_iter()
            .flat_map(|item| use_tree(item, prefix.clone()))
            .collect();
    }
    let end = code
        .find(|char: char| !(char.is_alphanumeric() || char == '_'))
        .unwrap_or(code.len());
    let mut path = prefix;
    if end == 0 {
        return vec![path];
    }
    path.push(code[..end].to_owned());
    match code[end..].strip_prefix("::") {
        Some(rest) if path.len() < 2 => use_tree(rest, path),
        _ => vec![path],
    }
}

/// The items of the group whose opening brace precedes `code`.
fn split_group(code: &str) -> Vec<&str> {
    let mut items = vec![];
    let (mut depth, mut start) = (0, 0);
    for (index, char) in code.char_indices() {
        match char {
            '{' => depth += 1,
            '}' if depth == 0 => {
                items.push(&code[start..index]);
                break;
            }
            '}' => depth -= 1,
            ',' if depth == 0 => {
                items.push(&code[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    items.retain(|item| !item.trim().is_empty());
    items
}

/// The code of `source` without its comments, so that doc links do not count.
fn without_comments(source: &str) -> String {
    source
        .lines()
        .map(|line| match line.find("//") {
            Some(index) => &line[..index],
            None => line,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn source_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            source_files(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}

#[test]
fn the_modules_only_depend_on_the_levels_before_theirs() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![];
    source_files(&src, &mut files);
    files.sort();

    let mut violations = vec![];
    for file in &files {
        let relative = file.strip_prefix(&src).unwrap();
        let Some(from) = rule_module(&module_path(relative)) else {
            continue;
        };
        if matches!(from.as_str(), "lib" | "main" | "dependency_rules" | "map") {
            continue;
        }
        let code = without_comments(&fs::read_to_string(file).unwrap());
        for path in crate_paths(&code) {
            let Some(to) = rule_module(&path) else {
                continue;
            };
            if !is_allowed(&from, &to) {
                violations.push(format!(
                    "{} uses crate::{}",
                    relative.display(),
                    path.join("::")
                ));
            }
        }
    }
    violations.sort();
    violations.dedup();
    assert!(
        violations.is_empty(),
        "dependencies against the rules of src/dependency_rules.rs:\n{}",
        violations.join("\n")
    );
}

#[test]
fn reads_the_paths_of_use_groups() {
    let code = "use crate::{error::Result, map::{features::Extent, style::BLACK}, tile};\n\
                let x = crate::raster::grid::Grid::new();";
    assert_eq!(
        crate_paths(code),
        [
            vec!["error", "Result"],
            vec!["map", "features"],
            vec!["map", "style"],
            vec!["tile"],
            vec!["raster", "grid"],
        ]
    );
    assert!(is_allowed("vegetation", "map::style"));
    assert!(!is_allowed("vegetation", "cliffs"));
    assert!(!is_allowed("raster", "map::trace"));
    assert!(!is_allowed("map::features", "map::renderer"));
    assert!(!is_allowed("ui", "cli"));
}
