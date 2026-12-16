//! Which project roots used which Zephyr version, and when (`ZEM_HOME/project-uses.json`).
//! `zem uninstall` refuses versions projects still use, and `zem cache gc` keeps them and
//! removes the data of projects that no longer exist.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::fsutil;
use crate::home::ZemHome;

pub const USES_SCHEMA: u32 = 1;
/// A use is written again only when the version changed or this much time passed.
const REFRESH_SECS: u64 = 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectUses {
    pub schema: u32,
    /// Keyed by the canonical project root.
    #[serde(default)]
    pub projects: BTreeMap<String, ProjectUse>,
}

impl Default for ProjectUses {
    fn default() -> Self {
        ProjectUses {
            schema: USES_SCHEMA,
            projects: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectUse {
    pub version: String,
    /// Seconds since the Unix epoch.
    pub last_used: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// An unreadable file reads as empty: it only guides cleanup, and every `zem west` rewrites
/// the entry of its project.
pub fn load(home: &ZemHome) -> ProjectUses {
    fsutil::read_json::<ProjectUses>(&home.project_uses_path())
        .ok()
        .flatten()
        .filter(|u| u.schema == USES_SCHEMA)
        .unwrap_or_default()
}

/// Records that `root` uses `version` now.
pub fn record(home: &ZemHome, root: &Path, version: &str) -> Result<()> {
    // One key per folder, however it was reached (as gc and uninstall compare them).
    let root = crate::platform::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let key = root.to_string_lossy().into_owned();
    let now = now();
    let fresh = |uses: &ProjectUses| {
        uses.projects
            .get(&key)
            .is_some_and(|u| u.version == version && now.saturating_sub(u.last_used) < REFRESH_SECS)
    };
    if fresh(&load(home)) {
        return Ok(());
    }
    let _lock = super::lock(home, "project-uses")?;
    let mut uses = load(home);
    if fresh(&uses) {
        return Ok(());
    }
    uses.projects.insert(
        key,
        ProjectUse {
            version: version.to_string(),
            last_used: now,
        },
    );
    fsutil::write_json(&home.project_uses_path(), &uses)
}

/// Drops the entries of `roots`.
pub fn forget(home: &ZemHome, roots: &[String]) -> Result<()> {
    if roots.is_empty() {
        return Ok(());
    }
    let _lock = super::lock(home, "project-uses")?;
    let mut uses = load(home);
    for root in roots {
        uses.projects.remove(root);
    }
    fsutil::write_json(&home.project_uses_path(), &uses)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_and_forgets() {
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().to_path_buf());
        record(&home, Path::new("/p/a"), "v4.2.0").unwrap();
        record(&home, Path::new("/p/b"), "v4.1.0").unwrap();
        record(&home, Path::new("/p/a"), "v4.2.1").unwrap();
        let uses = load(&home);
        assert_eq!(uses.projects["/p/a"].version, "v4.2.1");
        assert_eq!(uses.projects.len(), 2);
        forget(&home, &["/p/b".to_string()]).unwrap();
        assert_eq!(load(&home).projects.len(), 1);
    }
}
