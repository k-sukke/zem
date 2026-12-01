use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use crate::config::{LoadedConfig, SdkVersion, validate};
use crate::error::Result;
use crate::home::{WorkspaceKey, ZemHome};
use crate::lockfile::{self, Lockfile, Pins};
use crate::manifest::{ProjectManifest, ZEPHYR_PROJECT};
use crate::project::ProjectDir;
use crate::store::venv;

/// Everything `zem sync` can tell without network access.
#[derive(Debug, Clone)]
pub struct SyncPlan {
    pub project: ProjectDir,
    pub zem_home: PathBuf,
    /// The boards as written in zem.toml.
    pub boards: Vec<String>,
    /// The project's west.yml, as written.
    pub manifest: ProjectManifest,
    /// The workspace, when every revision of west.yml is a commit or pinned by zem.lock.
    /// Otherwise sync knows it only after resolving branches and tags.
    pub workspace_dir: Option<PathBuf>,
    /// The shared west venv that runs west before and during the workspace update.
    pub west_dir: PathBuf,
    pub sdk_version: SdkVersion,
    pub sdk_dir: Option<PathBuf>,
    pub lock: Option<Lockfile>,
    pub warnings: Vec<String>,
}

pub fn plan(loaded: &LoadedConfig, home: &ZemHome) -> Result<SyncPlan> {
    let cfg = &loaded.config;
    validate(cfg)?;
    let project = ProjectDir::new(&loaded.root, home)?;
    let lock = lockfile::read(&loaded.root)?;
    let manifest = ProjectManifest::parse(&loaded.manifest_path, &loaded.manifest_text)?;

    let pins = Pins::new(lock.as_ref(), cfg, &loaded.manifest_sha256, false)?;
    let mut pinned = manifest.clone();
    let offline = pin_from_lock(&mut pinned, &pins);
    let workspace_dir = offline.then(|| {
        let base = home.workspace_dir(&WorkspaceKey::new(&pinned.canonical(), &BTreeMap::new()));
        // When zem.lock pins imported projects elsewhere, the last sync derived a workspace
        // from this one; that is the one the next sync reuses.
        project
            .read_state()
            .ok()
            .flatten()
            .filter(|s| s.base_workspace.as_ref().is_some_and(|b| b.path == base))
            .map(|s| s.workspace.path)
            .unwrap_or(base)
    });
    let sdk_dir = match &cfg.sdk.version {
        SdkVersion::Exact(v) => Some(home.sdk_install_dir(v)),
        SdkVersion::Auto => None,
    };
    Ok(SyncPlan {
        boards: cfg
            .target
            .boards
            .iter()
            .map(|b| b.trim().to_string())
            .collect(),
        zem_home: home.root().to_path_buf(),
        project,
        warnings: manifest.warnings.clone(),
        manifest,
        workspace_dir,
        west_dir: venv::west_dir(home, &cfg.python.version),
        sdk_version: cfg.sdk.version.clone(),
        sdk_dir,
        lock,
    })
}

/// Pin every branch or tag that zem.lock has a commit for. True when nothing is left to
/// resolve over the network.
pub fn pin_from_lock(manifest: &mut ProjectManifest, pins: &Pins) -> bool {
    let unpinned: Vec<_> = manifest.unpinned().cloned().collect();
    let mut complete = true;
    for project in unpinned {
        match pins.commit(&project.name, &project.url) {
            Some(commit) => manifest.pin(&project.name, commit),
            None => complete = false,
        }
    }
    complete
}

impl SyncPlan {
    pub fn render(&self) -> String {
        let mut out = String::new();
        let sdk = match (&self.sdk_version, &self.sdk_dir) {
            (SdkVersion::Exact(v), Some(dir)) => format!("{v} ({})", dir.display()),
            _ => "auto (from zephyr/SDK_VERSION)".to_string(),
        };
        let zephyr = self
            .manifest
            .projects()
            .iter()
            .find(|p| p.name == ZEPHYR_PROJECT)
            .map(|p| format!("zephyr {}", p.revision))
            .unwrap_or_else(|| "zephyr from an imported manifest".to_string());
        let workspace = match &self.workspace_dir {
            Some(dir) => dir.display().to_string(),
            None => "decided once sync pins west.yml's branches and tags".to_string(),
        };
        let lock = match &self.lock {
            Some(lock) => format!("{} ({} projects)", lockfile::LOCK_FILE, lock.projects.len()),
            None => "none (created by sync)".to_string(),
        };
        let rows = [
            ("project", self.project.root().display().to_string()),
            (
                if self.boards.len() == 1 {
                    "board"
                } else {
                    "boards"
                },
                self.boards.join(", "),
            ),
            (
                "target",
                format!(
                    "resolved from the Zephyr tree during sync (supported: {})",
                    crate::vendor::supported()
                ),
            ),
            (
                "west.yml",
                format!("{zephyr}, {} projects", self.manifest.projects().len()),
            ),
            ("ZEM_HOME", self.zem_home.display().to_string()),
            ("workspace", workspace),
            ("west venv", self.west_dir.display().to_string()),
            ("sdk", sdk),
            ("lock", lock),
            (
                "project state",
                self.project.state_dir().display().to_string(),
            ),
        ];
        for (label, value) in rows {
            let _ = writeln!(out, "  {label:<14} {value}");
        }
        out
    }
}

pub fn short(sha: &str) -> &str {
    &sha[..sha.len().min(12)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(west_yml: &str) -> (tempfile::TempDir, LoadedConfig) {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("zem.toml"),
            "[target]\nboards = [\"esp32s3_devkitc\"]\n",
        )
        .unwrap();
        std::fs::write(tmp.path().join("west.yml"), west_yml).unwrap();
        let loaded = crate::config::load(tmp.path()).unwrap();
        (tmp, loaded)
    }

    #[test]
    fn render_labels_the_board_row() {
        let (tmp, loaded) = project(
            "manifest:\n  projects:\n    - name: zephyr\n      url: https://x/zephyr\n      west-commands: scripts/west-commands.yml\n      revision: main\n",
        );
        let home = ZemHome::new(tmp.path().join("zh"));
        let mut plan = plan(&loaded, &home).unwrap();
        assert!(
            plan.render().contains("board          "),
            "{}",
            plan.render()
        );
        plan.boards = vec!["a".into(), "b".into()];
        assert!(
            plan.render().contains("boards         a, b"),
            "{}",
            plan.render()
        );
    }

    #[test]
    fn branches_leave_the_workspace_to_sync() {
        let (tmp, loaded) = project(
            "manifest:\n  projects:\n    - name: zephyr\n      url: https://x/zephyr\n      west-commands: scripts/west-commands.yml\n      revision: main\n",
        );
        let plan = plan(&loaded, &ZemHome::new(tmp.path().join("zh"))).unwrap();
        assert_eq!(plan.boards, ["esp32s3_devkitc"]);
        assert!(plan.workspace_dir.is_none());
        let text = plan.render();
        assert!(text.contains("zephyr main, 1 projects"), "{text}");
        assert!(text.contains("resolved from the Zephyr tree during sync"));
    }

    #[test]
    fn commits_name_the_workspace_up_front() {
        let sha = "413b789deb391d3a37d06b463288a5fe765ee57e";
        let (tmp, loaded) = project(&format!(
            "manifest:\n  projects:\n    - name: zephyr\n      url: https://x/zephyr\n      west-commands: scripts/west-commands.yml\n      revision: {sha}\n"
        ));
        let home = ZemHome::new(tmp.path().join("zh"));
        let dir = plan(&loaded, &home).unwrap().workspace_dir.unwrap();
        assert!(dir.starts_with(home.workspaces_dir()));
        assert!(
            dir.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("ws-")
        );
    }
}
