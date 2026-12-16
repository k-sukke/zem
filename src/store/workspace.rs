//! Shared west workspaces, one per resolved manifest.
//!
//! A workspace is created from a pinned copy of the project's west.yml and, once fetched, its
//! manifest is replaced with the frozen one (`west manifest --freeze`): every project at a
//! commit, imports expanded. After that a workspace never changes, so projects whose pinned
//! manifests are the same can share it safely.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{MARKER_SCHEMA, read_marker, write_marker};
use crate::env::EnvBuilder;
use crate::error::{Result, ZemError};
use crate::fsutil;
use crate::home::ZemHome;
use crate::manifest::{
    FrozenProject, MANIFEST_DIR, ProjectManifest, ZEPHYR_PROJECT, frozen_projects, is_sha,
};
use crate::platform;
use crate::process::Runner;
use crate::store::checkout::{self, Wanted};

const WEST_YML: &str = "west.yml";
/// The pinned manifest a workspace was created from, kept next to the frozen one so the
/// branches its imports name can be resolved again (`zem sync --update`).
const PINNED_YML: &str = "pinned.yml";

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
    /// The ZEM_HOME whose shared checkouts a new workspace is filled from and added to;
    /// `None` keeps every project's checkout in the workspace.
    pub checkouts: Option<&'a ZemHome>,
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

/// How a missing workspace gets its manifest.
pub enum Source<'a> {
    /// A pinned manifest that may still import others; frozen once fetched.
    Pinned(&'a str),
    /// An already frozen manifest, used as is.
    Frozen(&'a str),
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

    /// The workspace's manifest as west reads it (frozen once the workspace is complete).
    pub fn manifest_text(&self) -> Result<String> {
        let path = self.manifest_path();
        std::fs::read_to_string(&path).map_err(ZemError::io(&path))
    }

    /// Callers must hold the workspace lock. An existing workspace is only updated again with
    /// `force_update` (to repair its checkouts); its manifest never changes.
    ///
    /// A new workspace is first given copies of the shared checkouts it can use (so west
    /// fetches only the rest), and what it fetched is shared once it is frozen. Both happen
    /// before its marker is written: a sync interrupted there leaves an incomplete workspace,
    /// which the next sync redoes.
    pub fn ensure(&self, source: Source<'_>, force_update: bool) -> Result<WorkspaceState> {
        let previous = self.marker();
        let created = previous.is_none();
        let mut copied = BTreeMap::new();
        if created {
            let (text, freeze) = match source {
                Source::Pinned(text) => (text, true),
                Source::Frozen(text) => (text, false),
            };
            fsutil::atomic_write(&self.manifest_path(), text.as_bytes())?;
            if freeze {
                fsutil::atomic_write(
                    &self.dir.join(MANIFEST_DIR).join(PINNED_YML),
                    text.as_bytes(),
                )?;
            }
            if !self.dir.join(".west").join("config").is_file() {
                let mut cmd = self.west();
                cmd.args(["init", "-l"]).arg(self.dir.join(MANIFEST_DIR));
                self.runner.run(&mut cmd)?;
            }
            if let Some(home) = self.checkouts {
                copied = self.prelink(home, text)?;
            }
            self.update()?;
            if freeze {
                let mut cmd = self.west();
                cmd.args(["manifest", "--freeze", "--active-only"]);
                let frozen = self.runner.output(&mut cmd)?;
                fsutil::atomic_write(&self.manifest_path(), frozen.as_bytes())?;
            }
        } else if force_update {
            self.update()?;
        }

        let mut state = self.read_state(created)?;
        if created && let Some(home) = self.checkouts {
            let copied = checkout::keep_copies_west_uses(self.dir, &copied, &state.projects)?;
            let frozen = self.manifest_text()?;
            state = checkout::share(
                home,
                self.env,
                self.runner,
                self.dir,
                &frozen,
                &copied,
                state,
            )?;
        }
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

    /// Copy what the store has before `west update`: the projects `manifest` lists, then the
    /// ones its imports bring in, once the import sources are here to be read.
    fn prelink(&self, home: &ZemHome, manifest: &str) -> Result<BTreeMap<String, PathBuf>> {
        let skip = checkout::with_submodules(manifest);
        // Only an optimisation: west fetches whatever is not copied.
        let Ok(listed) = ProjectManifest::parse(&self.manifest_path(), manifest) else {
            return Ok(BTreeMap::new());
        };
        let wanted: Vec<Wanted> = listed
            .projects()
            .iter()
            .filter(|p| p.active)
            .map(|p| Wanted {
                name: p.name.clone(),
                url: p.url.clone(),
                commit: p.revision.clone(),
                rel: PathBuf::from(&p.path),
            })
            .collect();
        let mut copied = checkout::prelink(home, self.env, self.runner, self.dir, &wanted, &skip)?;
        // Resolving imports reads the import sources, which only works when they were all
        // copied; otherwise west fetches the imported projects as usual.
        let mut cmd = self.west();
        cmd.args(["manifest", "--resolve", "--active-only"]);
        if let Ok(resolved) = self.runner.output(&mut cmd)
            && let Ok(projects) = frozen_projects(&resolved)
        {
            let skip: BTreeSet<String> = skip
                .into_iter()
                .chain(checkout::with_submodules(&resolved))
                .collect();
            let imported: Vec<Wanted> = projects
                .into_iter()
                .map(|p| Wanted {
                    name: p.name,
                    url: p.url,
                    commit: p.revision,
                    rel: PathBuf::from(p.path),
                })
                .collect();
            copied.extend(checkout::prelink(
                home,
                self.env,
                self.runner,
                self.dir,
                &imported,
                &skip,
            )?);
        }
        Ok(copied)
    }

    /// Projects that the manifests imported by the pinned manifest name at a branch or tag,
    /// with that revision (not the commit the workspace froze). Empty for a workspace that
    /// was created from a frozen manifest. Callers must hold the workspace lock.
    pub fn imported_moving(&self) -> Result<Vec<FrozenProject>> {
        let pinned = self.dir.join(MANIFEST_DIR).join(PINNED_YML);
        if !pinned.is_file() {
            return Ok(Vec::new());
        }
        // A config of its own selects the pinned manifest without touching .west/config.
        let config = self.dir.join(".zem-pinned-config");
        fsutil::atomic_write(
            &config,
            format!("[manifest]\npath = {MANIFEST_DIR}\nfile = {PINNED_YML}\n").as_bytes(),
        )?;
        let mut env = self.env.clone();
        env.set("WEST_CONFIG_LOCAL", &config);
        let mut cmd = env.command(self.west);
        cmd.current_dir(self.dir)
            .args(["manifest", "--resolve", "--active-only"]);
        let out = self.runner.output(&mut cmd)?;
        Ok(frozen_projects(&out)?
            .into_iter()
            .filter(|p| !is_sha(&p.revision))
            .collect())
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
                help: "list Zephyr in west.yml, or import a manifest that does".to_string(),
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

/// What `git ls-remote` says `rev` is, in git's order for a short name (a tag before a
/// branch of the same name), always the commit an annotated tag points to.
pub fn parse_ls_remote(out: &str, rev: &str) -> Option<String> {
    let refs: BTreeMap<&str, &str> = out
        .lines()
        .filter_map(|line| {
            let (sha, name) = line.trim().split_once(char::is_whitespace)?;
            (sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
                .then_some((name.trim(), sha))
        })
        .collect();
    [
        format!("{rev}^{{}}"),
        rev.to_string(),
        format!("refs/tags/{rev}^{{}}"),
        format!("refs/tags/{rev}"),
        format!("refs/heads/{rev}"),
    ]
    .iter()
    .find_map(|name| refs.get(name.as_str()))
    .map(|sha| sha.to_string())
}

/// The commit `rev` (a branch or tag of `url`) currently points to.
pub fn resolve_revision(
    env: &EnvBuilder,
    runner: &Runner,
    project: &str,
    url: &str,
    rev: &str,
) -> Result<String> {
    let mut cmd = env.command("git");
    cmd.args(["ls-remote", "--", url])
        .arg(format!("refs/heads/{rev}"))
        .arg(format!("refs/tags/{rev}"))
        .arg(format!("refs/tags/{rev}^{{}}"));
    if rev.starts_with("refs/") {
        cmd.arg(rev).arg(format!("{rev}^{{}}"));
    }
    let unresolved = || ZemError::ResolveRevision {
        project: project.to_string(),
        url: url.to_string(),
        revision: rev.to_string(),
    };
    let out = runner.output(&mut cmd).map_err(|e| match e {
        ZemError::CommandFailed { .. } => e.with_command_hint(
            &format!("git could not read {url}; check access to it"),
            |_| true,
        ),
        other => other,
    })?;
    parse_ls_remote(&out, rev).ok_or_else(|| {
        // west accepts abbreviated SHAs, which a remote cannot be asked for.
        if rev.len() >= 7 && rev.bytes().all(|b| b.is_ascii_hexdigit()) {
            ZemError::ManifestInvalid {
                path: PathBuf::from("west.yml"),
                message: format!("project `{project}` has the abbreviated commit `{rev}`"),
                help: "write the full 40-character SHA".to_string(),
            }
        } else {
            unresolved()
        }
    })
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

    const A: &str = "1111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";

    #[test]
    fn parses_ls_remote_branches_and_tags() {
        assert_eq!(
            parse_ls_remote(&format!("{A}\trefs/heads/main\n"), "main").as_deref(),
            Some(A)
        );
        // An annotated tag resolves to the commit, not the tag object.
        let tag = format!("{A}\trefs/tags/v4.2.0\n{B}\trefs/tags/v4.2.0^{{}}\n");
        assert_eq!(parse_ls_remote(&tag, "v4.2.0").as_deref(), Some(B));
        let light = format!("{A}\trefs/tags/v1\n");
        assert_eq!(parse_ls_remote(&light, "v1").as_deref(), Some(A));
        // A tag wins over a branch of the same name, as in git.
        let both = format!("{B}\trefs/tags/x\n{A}\trefs/heads/x\n");
        assert_eq!(parse_ls_remote(&both, "x").as_deref(), Some(B));
        // A full tag ref is peeled too.
        assert_eq!(
            parse_ls_remote(&tag, "refs/tags/v4.2.0").as_deref(),
            Some(B)
        );
        assert_eq!(parse_ls_remote("", "main"), None);
        let pull = format!("{A}\trefs/pull/1/head\n");
        assert_eq!(
            parse_ls_remote(&pull, "refs/pull/1/head").as_deref(),
            Some(A)
        );
    }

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
