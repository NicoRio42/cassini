//! Checks the direction of the dependencies between the modules, from the
//! `crate::` and `super::` paths of every source file: each level of modules
//! may only depend on the levels before it. It reads the paths in the code,
//! not the names that `use` declarations bring in scope.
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

/// The paths of the modules that `code`, the code of the module `module`,
/// uses from the crate root: its `crate::` paths, and its `super::` paths
/// resolved from the inline modules they are in, with the groups of the
/// `use` declarations expanded, truncated to two segments.
fn used_paths(code: &str, module: &[String]) -> Vec<Vec<String>> {
    let mut paths = vec![];
    // The inline modules around the current position, with the brace depth
    // of their body.
    let mut inline_modules: Vec<(String, usize)> = vec![];
    let mut depth = 0;
    let mut index = 0;
    while index < code.len() {
        let rest = &code[index..];
        let char = rest.chars().next().unwrap();
        let at_word_start = !code[..index]
            .chars()
            .next_back()
            .is_some_and(|char| char.is_alphanumeric() || char == '_' || char == ':');
        match char {
            '{' => depth += 1,
            '}' => {
                if inline_modules
                    .last()
                    .is_some_and(|(_, body)| *body == depth)
                {
                    inline_modules.pop();
                }
                depth -= 1;
            }
            _ if at_word_start => {
                if let Some(path) = rest.strip_prefix("crate::") {
                    paths.extend(use_tree(path, vec![]));
                } else if rest.starts_with("super::") {
                    let mut base: Vec<String> = module
                        .iter()
                        .cloned()
                        .chain(inline_modules.iter().map(|(name, _)| name.clone()))
                        .collect();
                    let mut path = rest;
                    while let Some(after) = path.strip_prefix("super::") {
                        base.pop();
                        path = after;
                    }
                    paths.extend(use_tree(path, base));
                } else if let Some(name) = inline_module_name(rest) {
                    inline_modules.push((name.to_owned(), depth + 1));
                }
            }
            _ => {}
        }
        index += char.len_utf8();
    }
    paths
}

/// The name of the inline module declared at the start of `code`, as in
/// `mod tests {`.
fn inline_module_name(code: &str) -> Option<&str> {
    let rest = code.strip_prefix("mod")?;
    let rest = rest.strip_prefix(char::is_whitespace)?.trim_start();
    let end = rest.find(|char: char| !(char.is_alphanumeric() || char == '_'))?;
    rest[end..]
        .trim_start()
        .starts_with('{')
        .then_some(&rest[..end])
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

/// `source` with its comments, string literals and character literals
/// replaced by spaces, so that doc links and URLs do not count.
fn code_only(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let is_identifier = |char: char| char.is_alphanumeric() || char == '_';
    let mut code = String::with_capacity(source.len());
    let mut index = 0;
    while index < chars.len() {
        let rest = &chars[index..];
        let after_identifier = index > 0 && is_identifier(chars[index - 1]);
        let skipped = if rest.starts_with(&['/', '/']) {
            rest.iter()
                .position(|&char| char == '\n')
                .unwrap_or(rest.len())
        } else if rest.starts_with(&['/', '*']) {
            block_comment_length(rest)
        } else if let (false, Some(length)) = (after_identifier, raw_string_length(rest)) {
            length
        } else if rest[0] == '"' {
            quoted_length(rest, '"')
        } else if rest[0] == '\'' && (rest.get(1) == Some(&'\\') || rest.get(2) == Some(&'\'')) {
            // A character literal, not a lifetime.
            quoted_length(rest, '\'')
        } else {
            0
        };
        if skipped == 0 {
            code.push(rest[0]);
            index += 1;
        } else {
            code.push(' ');
            index += skipped;
        }
    }
    code
}

/// The length of the block comment at the start of `code`, which can nest.
fn block_comment_length(code: &[char]) -> usize {
    let (mut depth, mut index) = (0, 0);
    while index < code.len() {
        if code[index..].starts_with(&['/', '*']) {
            depth += 1;
            index += 2;
        } else if code[index..].starts_with(&['*', '/']) {
            depth -= 1;
            index += 2;
            if depth == 0 {
                break;
            }
        } else {
            index += 1;
        }
    }
    index
}

/// The length of the literal at the start of `code`, between two `quote`
/// characters, with escapes.
fn quoted_length(code: &[char], quote: char) -> usize {
    let mut index = 1;
    while index < code.len() {
        match code[index] {
            '\\' => index += 2,
            char if char == quote => return index + 1,
            _ => index += 1,
        }
    }
    code.len()
}

/// The length of the raw string literal at the start of `code`, such as
/// `r#"…"#` or `br"…"`, if there is one.
fn raw_string_length(code: &[char]) -> Option<usize> {
    let start = if code.starts_with(&['b', 'r']) { 2 } else { 1 };
    if code.first() != Some(&'r') && start == 1 {
        return None;
    }
    let hashes = code[start..]
        .iter()
        .take_while(|&&char| char == '#')
        .count();
    if code.get(start + hashes) != Some(&'"') {
        return None;
    }
    let body = start + hashes + 1;
    let end: Vec<char> = std::iter::once('"')
        .chain(std::iter::repeat_n('#', hashes))
        .collect();
    (body..code.len())
        .find(|&index| code[index..].starts_with(&end))
        .map(|index| index + end.len())
        .or(Some(code.len()))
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
        let code = code_only(&fs::read_to_string(file).unwrap());
        for path in used_paths(&code, &module_path(relative)) {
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
        used_paths(code, &[]),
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

#[test]
fn resolves_super_paths_from_the_inline_modules() {
    let module = ["map".to_owned(), "trace".to_owned()];
    let code = "use super::features::Extent;\n\
                mod tests { use super::*; use super::super::pipeline::render; }\n\
                use super::style::BLACK;";
    assert_eq!(
        used_paths(code, &module),
        [
            vec!["map", "features"],
            vec!["map", "trace"],
            vec!["map", "pipeline"],
            vec!["map", "style"],
        ]
    );
    let module = ["cliffs".to_owned(), "raster".to_owned()];
    assert_eq!(
        used_paths("use super::super::pipeline::render;", &module),
        [vec!["pipeline", "render"]]
    );
}

#[test]
fn reads_only_the_code() {
    let source = "let url = \"https://example.com\"; use crate::pipeline::render;\n\
                  /* use crate::ui::job; /* nested */ crate::cli */ let c = '\\'';\n\
                  let raw = r#\"crate::update \"quoted\" \"#; fn f<'a>(x: &'a str) {}\n\
                  // use crate::net::http;";
    assert_eq!(
        used_paths(&code_only(source), &[]),
        [vec!["pipeline", "render"]]
    );
}
