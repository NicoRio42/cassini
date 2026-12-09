//! The files Cassini reads from and writes to directories the user chooses.

use std::{
    fs::{remove_dir, remove_dir_all, remove_file},
    io::ErrorKind,
    path::{Path, PathBuf},
};

use crate::error::{CassiniError, Result, ResultContext};

/// The extensions of the LiDAR files that `batch` reads.
pub const LAZ_EXTENSIONS: [&str; 1] = ["laz"];

/// The extensions of the DEM files that `batch` reads.
pub const GEOTIFF_EXTENSIONS: [&str; 2] = ["tif", "tiff"];

/// The extensions of the files of a shapefile.
const SHAPEFILE_EXTENSIONS: [&str; 5] = ["shp", "shx", "dbf", "prj", "cpg"];

/// Whether `path` is a file with one of `extensions`, in any case, that is
/// not hidden. macOS writes hidden `._` files next to the files it copies to
/// some drives, with the same extension.
pub fn is_input_file(path: &Path, extensions: &[&str]) -> bool {
    let is_hidden = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with('.'));
    let has_extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extensions
                .iter()
                .any(|expected| extension.eq_ignore_ascii_case(expected))
        });
    has_extension && !is_hidden && path.is_file()
}

/// Removes the files at `paths`, if they exist, leaving any other entry of
/// their directories in place. Fails on a directory: the directories can be
/// any the user chooses, so it never removes one recursively.
pub fn remove_artifacts(paths: &[PathBuf]) -> Result<()> {
    for artifact in paths {
        match remove_file(artifact) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                return Err(error).context(format!(
                    "could not remove stale artifact `{}`",
                    artifact.display()
                ))
            }
            _ => {}
        }
    }
    Ok(())
}

/// Removes the shapefile whose `.shp` file is at `path`, then its directory
/// if nothing else is left in it. The shapefile must be alone in a
/// directory of its own, which can hold other files of the user.
pub fn remove_shapefile_artifact(path: &Path) -> Result<()> {
    let files: Vec<PathBuf> = SHAPEFILE_EXTENSIONS
        .iter()
        .map(|extension| path.with_extension(extension))
        .collect();
    remove_artifacts(&files)?;

    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        match remove_dir(parent) {
            Err(error)
                if error.kind() != ErrorKind::NotFound
                    && error.kind() != ErrorKind::DirectoryNotEmpty =>
            {
                return Err(error).context(format!(
                    "could not remove stale artifact directory `{}`",
                    parent.display()
                ))
            }
            _ => {}
        }
    }
    Ok(())
}

/// Fails if `input`, a file the user gave, is one of the artifacts at
/// `artifacts` that a stage is about to replace.
pub fn check_not_an_artifact(input: &Path, artifacts: &[PathBuf]) -> Result<()> {
    let Ok(input) = input.canonicalize() else {
        return Ok(());
    };
    for artifact in artifacts {
        if artifact
            .canonicalize()
            .is_ok_and(|artifact| artifact == input)
        {
            return Err(CassiniError::InvalidInput {
                message: format!(
                    "`{}` would be replaced by the output `{}`: move it, or choose another \
                     output directory",
                    input.display(),
                    artifact
                        .file_name()
                        .unwrap_or(artifact.as_os_str())
                        .to_string_lossy()
                ),
            });
        }
    }
    Ok(())
}

/// Removes the file or directory at `path`, if it exists.
pub fn remove_if_exists<P: AsRef<Path>>(path: P) -> std::io::Result<()> {
    let path = path.as_ref();

    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() => remove_dir_all(path),
        Ok(_) => remove_file(path),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn removes_only_the_named_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.png"), "").unwrap();
        fs::write(dir.path().join("b.png"), "").unwrap();

        remove_artifacts(&[dir.path().join("a.png"), dir.path().join("missing.png")]).unwrap();

        assert!(!dir.path().join("a.png").exists());
        assert!(dir.path().join("b.png").exists());
    }

    #[test]
    fn never_removes_a_directory_named_as_an_artifact() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("a.png")).unwrap();
        fs::write(dir.path().join("a.png/notes.txt"), "").unwrap();

        assert!(remove_artifacts(&[dir.path().join("a.png")]).is_err());
        assert!(dir.path().join("a.png/notes.txt").exists());
    }

    #[test]
    fn removes_shapefiles_and_their_directory_once_empty() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "own/own.shp",
            "own/own.dbf",
            "shared/shared.shp",
            "shared/roads.shp",
        ] {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }

        for shapefile in ["own/own.shp", "shared/shared.shp", "missing/missing.shp"] {
            remove_shapefile_artifact(&dir.path().join(shapefile)).unwrap();
        }

        assert!(!dir.path().join("own").exists());
        assert!(!dir.path().join("shared/shared.shp").exists());
        assert!(dir.path().join("shared/roads.shp").exists());
    }

    #[test]
    fn refuses_an_input_that_an_output_would_replace() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("output");
        fs::create_dir(&output).unwrap();
        fs::write(output.join("dem.tif"), "").unwrap();
        fs::write(dir.path().join("dem.tif"), "").unwrap();

        // The same file through another path.
        let input = dir.path().join("output/../output/dem.tif");
        let dem = [output.join("dem.tif")];
        assert!(check_not_an_artifact(&input, &dem).is_err());
        let other = dir.path().join("dem.tif");
        assert!(check_not_an_artifact(&other, &dem).is_ok());
        assert!(check_not_an_artifact(&other, &[output.join("extent.txt")]).is_ok());
    }
}
