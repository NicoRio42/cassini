//! The parts of the reference documentation generated from the code: the
//! help of the commands, and the defaults of the configuration. The tests
//! fail when the checked-in documentation differs, and update it with
//! `CASSINI_UPDATE_DOCS=1 cargo test --locked reference_docs`.
//!
//! A generated block of an `.mdx` page is between the lines
//! `{/* generated: <block> */}` and `{/* end generated */}`.

use super::Args;
use crate::{config::Config, pipeline::options::BatchOptions};
use clap::CommandFactory;
use std::{collections::BTreeMap, fs, path::Path};

const CLI_REFERENCE: &str = "docs/src/content/docs/reference/cli-reference.mdx";
const CONFIGURATION_REFERENCE: &str = "docs/src/content/docs/reference/configuration-reference.mdx";
const BEGIN: &str = "{/* generated: ";
const END: &str = "{/* end generated */}";
/// The version that `cassini --version` prints, in the docs.
const VERSION_PLACEHOLDER: &str = "<version>";

/// The content of the generated block `name`.
fn generated_block(name: &str) -> String {
    // Without the trailing spaces of the long help, which editors remove.
    let code_block = |language: &str, content: &str| {
        let lines: Vec<&str> = content.trim_end().lines().map(str::trim_end).collect();
        format!("```{language}\n{}\n```", lines.join("\n"))
    };
    if name == "cassini --version" || name.ends_with(" --help") {
        return code_block("text", &command_line_output(name));
    }
    if name == "cassini config" {
        return code_block(
            "json",
            &serde_json::to_string_pretty(&Config::default()).unwrap(),
        );
    }
    if name == "configuration defaults" {
        let mut table = "| Option | Default |\n|---|---|\n".to_owned();
        for (key, value) in config_defaults() {
            table.push_str(&format!("| [`{key}`](#{}) | `{value}` |\n", anchor(&key)));
        }
        return table.trim_end().to_owned();
    }
    panic!("unknown generated block `{name}`");
}

/// What the command line `name` prints, with the version replaced by
/// [`VERSION_PLACEHOLDER`], which would make every release change the docs.
fn command_line_output(name: &str) -> String {
    let error = Args::command()
        .version(VERSION_PLACEHOLDER)
        .try_get_matches_from(name.split_whitespace())
        .expect_err("the help and the version end the parsing");
    assert!(
        matches!(
            error.kind(),
            clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
        ),
        "`{name}` prints neither the help nor the version: {error}"
    );
    error.render().to_string()
}

/// The defaults of the configuration, by key, as JSON.
fn config_defaults() -> BTreeMap<String, String> {
    let serde_json::Value::Object(defaults) = serde_json::to_value(Config::default()).unwrap()
    else {
        panic!("the configuration is a JSON object");
    };
    defaults
        .into_iter()
        .map(|(key, value)| (key, value.to_string()))
        .collect()
}

/// The anchor of the section of the configuration reference about `key`,
/// whose title is the key in words.
fn anchor(key: &str) -> String {
    key.replace('_', "-")
}

/// `page` with its generated blocks regenerated.
fn regenerate(page: &str) -> String {
    let mut result = String::new();
    let mut rest = page;
    while let Some(start) = rest.find(BEGIN) {
        let name_end = start + rest[start..].find(" */}").expect("a generated block start");
        let name = &rest[start + BEGIN.len()..name_end];
        let end = name_end
            + rest[name_end..]
                .find(END)
                .unwrap_or_else(|| panic!("generated block `{name}` has no end"));
        result.push_str(&rest[..name_end + " */}".len()]);
        result.push_str("\n\n");
        result.push_str(&generated_block(name));
        result.push_str("\n\n");
        rest = &rest[end..];
    }
    result.push_str(rest);
    result
}

/// Fails if the generated blocks of the page at `path` are out of date, or
/// rewrites them with `CASSINI_UPDATE_DOCS` set.
fn check_page(path: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    let page = fs::read_to_string(&path).unwrap();
    let regenerated = regenerate(&page);
    if std::env::var_os("CASSINI_UPDATE_DOCS").is_some() {
        fs::write(&path, &regenerated).unwrap();
        return;
    }
    assert!(
        page == regenerated,
        "the generated blocks of `{}` are out of date. Update them with \
         `CASSINI_UPDATE_DOCS=1 cargo test --locked reference_docs`, then review the diff",
        path.display()
    );
}

/// The `**Default:** `value`` of each heading of `page` that has one, with
/// the heading.
fn documented_defaults(page: &str) -> Vec<(String, String)> {
    let mut defaults = vec![];
    let mut heading = None;
    for line in page.lines() {
        if line.starts_with('#') {
            heading = Some(line.trim_start_matches('#').trim().to_owned());
        } else if let Some(rest) = line
            .strip_prefix("**Default:** `")
            .or_else(|| line.strip_prefix("**Default value:** `"))
        {
            let value = rest.split('`').next().unwrap().to_owned();
            defaults.push((heading.clone().expect("a default under a heading"), value));
        }
    }
    defaults
}

#[test]
fn reference_docs_are_up_to_date() {
    check_page(CLI_REFERENCE);
    check_page(CONFIGURATION_REFERENCE);
}

#[test]
fn reference_docs_document_the_defaults_of_the_options() {
    let page =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(CLI_REFERENCE)).unwrap();
    let mut command = Args::command();
    command.build();
    let mut checked = 0;
    let mut subcommand = None;
    let mut heading = String::new();
    for line in page.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            subcommand = title
                .strip_prefix("`cassini ")
                .and_then(|title| title.strip_suffix('`'))
                .map(str::to_owned);
        }
        if line.starts_with('#') {
            heading = line.to_owned();
            continue;
        }
        let Some(rest) = line
            .strip_prefix("**Default:** `")
            .or_else(|| line.strip_prefix("**Default value:** `"))
        else {
            continue;
        };
        let documented = rest.split('`').next().unwrap();
        let long = heading
            .split("`--")
            .nth(1)
            .and_then(|name| name.split('`').next())
            .unwrap_or_else(|| panic!("no option in `{heading}`"));
        // The option of the command of the section, or of any command for
        // the common options.
        let defaults: Vec<String> = command
            .get_subcommands()
            .filter(|command| {
                subcommand
                    .as_deref()
                    .is_none_or(|name| command.get_name() == name)
            })
            .flat_map(|command| command.get_arguments())
            .filter(|arg| arg.get_long() == Some(long))
            .flat_map(|arg| arg.get_default_values())
            .map(|value| value.to_string_lossy().into_owned())
            .collect();
        assert!(
            defaults.iter().any(|default| default == documented),
            "`--{long}` is documented with the default `{documented}` in `{heading}`, its \
             defaults are {defaults:?}"
        );
        checked += 1;
    }
    // The output directories, the threads and the options with values.
    assert!(checked >= 8, "only {checked} defaults found");
    assert_eq!(
        BatchOptions::default().threads.get().to_string(),
        "3",
        "update the threads default in the docs too"
    );
}

#[test]
fn reference_docs_document_the_defaults_of_the_configuration() {
    let page =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(CONFIGURATION_REFERENCE))
            .unwrap();
    let defaults = config_defaults();
    let documented = documented_defaults(&page);
    assert_eq!(documented.len(), defaults.len(), "{documented:?}");
    for (heading, value) in documented {
        let key = heading.to_lowercase().replace(' ', "_");
        assert_eq!(
            defaults.get(&key),
            Some(&value),
            "the section `{heading}` documents the default `{value}`"
        );
    }
    // The example of each section.
    for (key, value) in &defaults {
        let example = format!("  \"{key}\": {value}\n");
        assert!(page.contains(&example), "no example `{}`", example.trim());
    }
}
