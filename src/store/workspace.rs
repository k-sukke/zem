//! The west workspace of a Zephyr version (`versions/<ver>/workspace`): created from the
//! internal manifest, grown by `zem board add`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{MARKER_SCHEMA, read_marker, write_marker};
use crate::env::EnvBuilder;
use crate::error::{Result, ZemError};
use crate::fsutil;
use crate::manifest::{MANIFEST_DIR, ZEPHYR_PROJECT};
use crate::platform;
use crate::process::Runner;

const WEST_YML: &str = "west.yml";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceMarker {
    pub schema: u32,
    /// Directory name, which is the key of the manifest it holds.
    pub key: String,
    #[serde(default)]
    pub blobs_fetched: BTreeSet<String>,
}

pub struct WorkspaceStore<'a> {
    pub dir: &'a Path,
    pub west: &'a Path,
    pub env: &'a EnvBuilder,
    pub runner: &'a Runner,
}

/// One project of a fetched workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceProject {
    pub url: String,
    pub commit: String,
    /// The project's directory (resolved), inside the workspace.
    pub path: PathBuf,
    /// Where the project sits in the workspace (west's `path`).
    pub rel: PathBuf,
}

#[derive(Debug, Clone)]
pub struct WorkspaceState {
    pub zephyr_base: PathBuf,
    /// Every active project but the manifest itself, keyed by west project name.
    pub projects: BTreeMap<String, WorkspaceProject>,
    pub created: bool,
}

impl WorkspaceStore<'_> {
    fn west(&self) -> std::process::Command {
        let mut cmd = self.env.command(self.west);
        cmd.current_dir(self.dir);
        cmd
    }

    fn key(&self) -> String {
        self.dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn marker(&self) -> Option<WorkspaceMarker> {
        read_marker::<WorkspaceMarker>(self.dir)
            .filter(|m| m.schema == MARKER_SCHEMA && m.key == self.key())
    }

    pub fn manifest_path(&self) -> PathBuf {
        self.dir.join(MANIFEST_DIR).join(WEST_YML)
    }

    /// Callers must hold the version lock. A new workspace is initialized from `manifest` and
    /// fetched; an existing one is left as it is. The marker is written last, so an
    /// interrupted fetch is redone.
    pub fn ensure(&self, manifest: &str) -> Result<WorkspaceState> {
        let previous = self.marker();
        let created = previous.is_none();
        if created {
            fsutil::atomic_write(&self.manifest_path(), manifest.as_bytes())?;
            if !self.dir.join(".west").join("config").is_file() {
                let mut cmd = self.west();
                cmd.args(["init", "-l"]).arg(self.dir.join(MANIFEST_DIR));
                self.runner.run(&mut cmd)?;
            }
            self.update()?;
        }
        let state = self.read_state(created)?;
        write_marker(
            self.dir,
            &WorkspaceMarker {
                schema: MARKER_SCHEMA,
                key: self.key(),
                blobs_fetched: previous.map(|m| m.blobs_fetched).unwrap_or_default(),
            },
        )?;
        Ok(state)
    }

    /// Fetch only the commits the manifest names, shallowly. Servers that refuse to serve a
    /// commit that is not a branch tip get a second, plain update.
    pub fn update(&self) -> Result<()> {
        let mut cmd = self.west();
        cmd.args(["update", "--narrow", "-o=--depth=1"]);
        if let Err(shallow) = self.runner.run(&mut cmd) {
            self.runner
                .note("shallow update failed; retrying with a full fetch");
            let mut cmd = self.west();
            cmd.arg("update");
            self.runner.run(&mut cmd).map_err(|_| shallow)?;
        }
        Ok(())
    }

    pub fn read_state(&self, created: bool) -> Result<WorkspaceState> {
        let mut cmd = self.west();
        cmd.args(["list", "-f", "{name} {path}"]);
        let rels: BTreeMap<String, PathBuf> = self
            .runner
            .output(&mut cmd)?
            .lines()
            .filter_map(|line| line.trim().split_once(' '))
            .map(|(name, rel)| (name.to_string(), PathBuf::from(rel.trim())))
            .collect();
        let paths: BTreeMap<String, PathBuf> = rels
            .iter()
            .map(|(name, rel)| {
                let path = self.dir.join(rel);
                (name.clone(), platform::canonicalize(&path).unwrap_or(path))
            })
            .collect();
        let names: Vec<&str> = paths
            .keys()
            .map(String::as_str)
            .filter(|n| *n != MANIFEST_DIR)
            .collect();
        // `{sha}` fails for the manifest repository, so only named projects are asked for it.
        let mut cmd = self.west();
        cmd.args(["list", "-f", "{name} {sha} {url}"]).args(&names);
        let out = self.runner.output(&mut cmd)?;
        let mut projects = BTreeMap::new();
        for line in out.lines() {
            let mut parts = line.trim().splitn(3, ' ');
            let (Some(name), Some(sha), Some(url)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            if let (Some(path), Some(rel)) = (paths.get(name), rels.get(name)) {
                projects.insert(
                    name.to_string(),
                    WorkspaceProject {
                        url: url.trim().to_string(),
                        commit: sha.to_string(),
                        path: path.clone(),
                        rel: rel.clone(),
                    },
                );
            }
        }
        let zephyr_base = projects
            .get(ZEPHYR_PROJECT)
            .map(|p| p.path.clone())
            .ok_or_else(|| ZemError::ManifestInvalid {
                path: self.manifest_path(),
                message: format!("the resolved manifest has no project named `{ZEPHYR_PROJECT}`"),
                help: "the version's workspace is damaged: `zem uninstall --force` and `zem install` the version".to_string(),
            })?;
        Ok(WorkspaceState {
            zephyr_base,
            projects,
            created,
        })
    }

    /// Whether zem fetched the blobs of `module` into this workspace before.
    pub fn blobs_fetched(&self, module: &str) -> bool {
        self.marker()
            .is_some_and(|m| m.blobs_fetched.contains(module))
    }

    /// Fetch binary blobs for `modules` that have not been fetched yet. The caller has the
    /// user's consent to their licenses (`--auto-accept` is west's own prompt). Callers must
    /// hold the workspace lock.
    pub fn ensure_blobs<S: AsRef<str>>(&self, modules: &[S], force: bool) -> Result<Vec<String>> {
        let mut marker = self.marker().ok_or_else(|| ZemError::CorruptState {
            path: super::marker_path(self.dir),
            message: "workspace marker is missing".to_string(),
        })?;
        let pending: Vec<&str> = modules
            .iter()
            .map(AsRef::as_ref)
            .filter(|m| force || !marker.blobs_fetched.contains(*m))
            .collect();
        for module in &pending {
            let mut cmd = self.west();
            cmd.args(["blobs", "fetch", module, "--auto-accept"]);
            self.runner.run(&mut cmd)?;
            marker.blobs_fetched.insert(module.to_string());
            write_marker(self.dir, &marker)?;
        }
        Ok(pending.into_iter().map(str::to_string).collect())
    }
}

pub fn parse_west_list(out: &str) -> BTreeMap<String, PathBuf> {
    out.lines()
        .filter_map(|line| line.trim().split_once(' '))
        .map(|(name, path)| {
            let path = PathBuf::from(path.trim());
            (
                name.to_string(),
                platform::canonicalize(&path).unwrap_or(path),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_west_list_with_spaces_in_paths() {
        let out = "manifest /ws/manifest\nzephyr /ws/zephyr\nhal_espressif /my ws/modules/hal/espressif\n";
        let projects = parse_west_list(out);
        assert_eq!(projects.len(), 3);
        assert_eq!(
            projects["hal_espressif"],
            PathBuf::from("/my ws/modules/hal/espressif")
        );
    }
}
