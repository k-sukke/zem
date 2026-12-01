//! The parts of a Zephyr module's `zephyr/module.yml` that zem uses: its board root, its pip
//! requirements files and whether it has blobs. Paths in module.yml are relative to the
//! module's directory (the west project's path), as Zephyr's `zephyr_module.py` reads them.

use std::path::{Path, PathBuf};

use serde_yaml_ng::Value;

use crate::error::{Result, ZemError};

const MODULE_YML: [&str; 2] = ["zephyr/module.yml", "zephyr/module.yaml"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZephyrModule {
    /// The west project the module is in.
    pub project: String,
    /// `name:` of module.yml, which defaults to the directory name (what `west blobs` takes).
    pub name: String,
    pub dir: PathBuf,
    /// `build.settings.board_root`, resolved against `dir`.
    pub board_root: Option<PathBuf>,
    /// `package-managers.pip.requirement-files`, resolved against `dir`.
    pub pip_requirements: Vec<PathBuf>,
    pub has_blobs: bool,
    /// Where the blobs module.yml lists go (`zephyr/blobs/<path>`), resolved against `dir`.
    pub blob_files: Vec<PathBuf>,
    /// The licenses of the blobs (`license-path`), resolved against `dir`.
    pub blob_licenses: Vec<PathBuf>,
    /// The first `description` of the blobs.
    pub blob_description: Option<String>,
}

fn str_at<'v>(value: &'v Value, path: &[&str]) -> Option<&'v Value> {
    path.iter().try_fold(value, |v, key| v.get(*key))
}

/// `s` against `dir`, as Python's `PurePath(dir) / s` does: an absolute `s` stays as it is.
fn rel(dir: &Path, s: &str) -> PathBuf {
    let path = Path::new(s);
    let drive = s.as_bytes().get(1) == Some(&b':');
    if path.is_absolute() || s.starts_with(['/', '\\']) || drive {
        return path.to_path_buf();
    }
    s.split(['/', '\\'])
        .filter(|c| !c.is_empty() && *c != ".")
        .fold(dir.to_path_buf(), |acc, c| acc.join(c))
}

/// The module in project `project` at `dir`, or `None` when the project has no module.yml.
pub fn read(project: &str, dir: &Path) -> Result<Option<ZephyrModule>> {
    let Some(path) = MODULE_YML.iter().map(|f| rel(dir, f)).find(|p| p.is_file()) else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(&path).map_err(ZemError::io(&path))?;
    let value: Value = serde_yaml_ng::from_str(&text).map_err(|e| ZemError::ManifestInvalid {
        path: path.clone(),
        message: e.to_string(),
        help: format!("the module.yml of west project `{project}` must be valid YAML"),
    })?;
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| project.to_string());
    let board_root = str_at(&value, &["build", "settings", "board_root"])
        .and_then(Value::as_str)
        .map(|r| rel(dir, r));
    let pip_requirements = str_at(&value, &["package-managers", "pip", "requirement-files"])
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|r| rel(dir, r))
        .collect();
    let has_blobs = value
        .get("blobs")
        .and_then(Value::as_sequence)
        .is_some_and(|b| !b.is_empty());
    let blob_files = value
        .get("blobs")
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
        .filter_map(|b| b.get("path").and_then(Value::as_str))
        .map(|p| rel(&rel(dir, "zephyr/blobs"), p))
        .collect();
    let blob_entries = || {
        value
            .get("blobs")
            .and_then(Value::as_sequence)
            .into_iter()
            .flatten()
    };
    let mut blob_licenses: Vec<PathBuf> = blob_entries()
        .filter_map(|b| b.get("license-path").and_then(Value::as_str))
        .map(|p| rel(dir, p))
        .collect();
    blob_licenses.dedup();
    let blob_description = blob_entries()
        .find_map(|b| b.get("description").and_then(Value::as_str))
        .map(str::to_string);
    Ok(Some(ZephyrModule {
        project: project.to_string(),
        name,
        dir: dir.to_path_buf(),
        board_root,
        pip_requirements,
        has_blobs,
        blob_files,
        blob_licenses,
        blob_description,
    }))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn module(yml: &str, file: &str) -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("drivers");
        fs::create_dir_all(dir.join("zephyr")).unwrap();
        fs::write(dir.join("zephyr").join(file), yml).unwrap();
        (tmp, dir)
    }

    #[test]
    fn reads_board_root_requirements_and_blobs() {
        let (_tmp, dir) = module(
            "name: acme\nbuild:\n  settings:\n    board_root: .\npackage-managers:\n  pip:\n    requirement-files:\n      - scripts/requirements.txt\nblobs:\n  - path: lib/x.a\n",
            "module.yml",
        );
        let m = read("acme-drivers", &dir).unwrap().unwrap();
        assert_eq!(m.name, "acme");
        assert_eq!(m.board_root.as_deref(), Some(dir.as_path()));
        assert_eq!(
            m.pip_requirements,
            [dir.join("scripts").join("requirements.txt")]
        );
        assert!(m.has_blobs);
        assert_eq!(
            m.blob_files,
            [dir.join("zephyr").join("blobs").join("lib").join("x.a")]
        );
    }

    #[test]
    fn defaults_and_the_yaml_spelling() {
        let (_tmp, dir) = module("build:\n  cmake: zephyr\n", "module.yaml");
        let m = read("p", &dir).unwrap().unwrap();
        assert_eq!(m.name, "drivers");
        assert_eq!(m.board_root, None);
        assert!(m.pip_requirements.is_empty() && !m.has_blobs);
    }

    #[test]
    fn absolute_paths_stay_absolute() {
        let dir = Path::new("/ws/drivers");
        assert_eq!(rel(dir, "/opt/boards"), PathBuf::from("/opt/boards"));
        assert_eq!(rel(dir, "C:\\boards"), PathBuf::from("C:\\boards"));
        assert_eq!(rel(dir, "./boards/"), dir.join("boards"));
        assert_eq!(rel(dir, "../shared"), dir.join("..").join("shared"));
    }

    #[test]
    fn projects_without_module_yml_are_not_modules() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(read("p", tmp.path()).unwrap(), None);
        let (_tmp, dir) = module("build: [unclosed", "module.yml");
        assert!(read("p", &dir).is_err());
    }
}
