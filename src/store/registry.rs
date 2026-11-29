use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Result, ZemError};
use crate::fsutil;
use crate::home::ZemHome;

pub const REGISTRY_SCHEMA: u32 = 1;

/// Which projects use which stores; consulted by `zem gc` to decide what is unused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registry {
    pub schema: u32,
    #[serde(default)]
    pub projects: BTreeMap<String, ProjectEntry>,
}

impl Default for Registry {
    fn default() -> Self {
        Registry {
            schema: REGISTRY_SCHEMA,
            projects: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectEntry {
    pub workspace: String,
    /// See `ProjectState::base_workspace`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_workspace: Option<String>,
    pub venv: String,
    pub sdk: String,
    pub last_sync: u64,
}

/// What to do about a registry zem cannot read (shown by sync and `zem cache`).
pub const REGISTRY_HELP: &str = "zem cache cannot tell which stores projects still use: move the file away, then run `zem sync` in each of your projects before `zem cache gc`";

/// The registry tells gc which stores are in use, so a corrupt one is an error here.
pub fn load(home: &ZemHome) -> Result<Registry> {
    match fsutil::read_json(&home.registry_path()) {
        Ok(registry) => Ok(registry.unwrap_or_default()),
        Err(ZemError::CorruptState { path, message }) => {
            Err(ZemError::CorruptRegistry { path, message })
        }
        Err(err) => Err(err),
    }
}

pub fn record(home: &ZemHome, project_root: &Path, entry: ProjectEntry) -> Result<()> {
    let _lock = super::lock(home, "registry")?;
    let path: PathBuf = home.registry_path();
    // Never block a sync over usage tracking, but never replace a registry zem could not
    // read either: one with only this project would let gc remove stores other projects use.
    let mut registry = match load(home) {
        Ok(registry) => registry,
        Err(err) => {
            eprintln!(
                "{} not recording this project in {}: {err}\n  {REGISTRY_HELP}",
                console::style("warning:").yellow().bold(),
                path.display()
            );
            return Ok(());
        }
    };
    registry
        .projects
        .insert(project_root.to_string_lossy().into_owned(), entry);
    fsutil::write_json(&path, &registry)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(ws: &str) -> ProjectEntry {
        ProjectEntry {
            workspace: ws.into(),
            base_workspace: None,
            venv: "py3.12-x".into(),
            sdk: "0.17.2".into(),
            last_sync: 1,
        }
    }

    #[test]
    fn records_and_replaces_projects() {
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().to_path_buf());
        record(&home, Path::new("/a"), entry("w1")).unwrap();
        record(&home, Path::new("/b"), entry("w1")).unwrap();
        record(&home, Path::new("/a"), entry("w2")).unwrap();
        let reg = load(&home).unwrap();
        assert_eq!(reg.projects.len(), 2);
        assert_eq!(reg.projects["/a"].workspace, "w2");
    }

    #[test]
    fn keeps_a_corrupt_registry() {
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().to_path_buf());
        std::fs::write(home.registry_path(), "{ not json").unwrap();
        // A sync still succeeds, but does not replace what gc relies on.
        record(&home, Path::new("/a"), entry("w1")).unwrap();
        assert_eq!(
            std::fs::read_to_string(home.registry_path()).unwrap(),
            "{ not json"
        );
        assert!(matches!(load(&home), Err(ZemError::CorruptRegistry { .. })));
    }
}
