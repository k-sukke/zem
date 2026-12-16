//! What a board needs in a version's environment, and adding it (docs/version-mode-design.md §7):
//! the board's HALs (west projects of Zephyr's manifest), their pip requirements, the SDK
//! toolchains, and the HALs' binary blobs.
//!
//! Environments only grow. A HAL is added to the internal manifest's allowlist and fetched on
//! its own; its requirements are installed with the venv's current packages as constraints, so
//! nothing already there moves. A HAL counts as added (state.json `hals`) only once its
//! requirements are in.

use std::path::{Path, PathBuf};

use super::ZephyrVersion;
use super::env::{VersionDir, VersionState, render_manifest, tool_env};
use crate::board::board_yml::{self, Catalog};
use crate::board::{BoardError, ResolvedTarget};
use crate::error::{Result, ZemError};
use crate::fsutil;
use crate::home::ZemHome;
use crate::manifest::ZEPHYR_PROJECT;
use crate::manifest::module_yml::{self, ZephyrModule};
use crate::platform;
use crate::process::Runner;
use crate::store::sdk::{self, SdkStore};
use crate::store::uv;
use crate::store::venv::{Builder, UNSATISFIABLE};
use crate::store::workspace::WorkspaceStore;
use crate::sync::blobs::{self, Accept, Ask, Candidate};

const LOG_FILE: &str = "boards.log";
const CONSTRAINTS_FILE: &str = "constraints.txt";

/// An installed version, opened to read or extend.
#[derive(Debug, Clone)]
pub struct Installed {
    pub vdir: VersionDir,
    pub state: VersionState,
    pub zephyr_base: PathBuf,
}

impl Installed {
    pub fn open(home: &ZemHome, version: &ZephyrVersion) -> Result<Self> {
        let vdir = VersionDir::new(home, version);
        let state = vdir
            .read_state()?
            .ok_or_else(|| ZemError::VersionNotInstalled {
                version: version.to_string(),
            })?;
        let base = vdir.workspace().join(ZEPHYR_PROJECT);
        let zephyr_base = platform::canonicalize(&base).unwrap_or(base);
        Ok(Installed {
            vdir,
            state,
            zephyr_base,
        })
    }

    /// Under the version lock: the version may have been changed, or removed, meanwhile.
    fn reload(&mut self) -> Result<()> {
        self.state = self
            .vdir
            .read_state()?
            .ok_or_else(|| ZemError::VersionNotInstalled {
                version: self.vdir.version.to_string(),
            })?;
        Ok(())
    }

    pub fn sdk_dir(&self, home: &ZemHome) -> PathBuf {
        home.sdk_install_dir(&self.state.sdk_version)
    }

    /// The project's board root (its `boards/`) when it defines boards.
    pub fn board_roots(project_root: Option<&Path>) -> Vec<PathBuf> {
        project_root
            .filter(|root| board_yml::defines_boards(root))
            .map(Path::to_path_buf)
            .into_iter()
            .collect()
    }

    pub fn catalog(&self, project_root: Option<&Path>) -> Catalog {
        Catalog::load(&self.zephyr_base, &Self::board_roots(project_root))
    }

    /// Looks the board up in this version's tree and the project's `boards/`. Boards that only
    /// a HAL defines are not found (the HAL is not there until the board asks for it).
    pub fn resolve(&self, board: &str, project_root: Option<&Path>) -> Result<ResolvedTarget> {
        board_yml::resolve(
            &self.zephyr_base,
            &Self::board_roots(project_root),
            board,
            &self.vdir.version.to_string(),
        )
        .map_err(ZemError::from)
    }

    /// The modules of the HALs added so far.
    fn hal_modules(&self) -> Result<Vec<ZephyrModule>> {
        self.state
            .hals
            .iter()
            .filter_map(|hal| module_yml::read(hal, &self.hal_dir(hal)).transpose())
            .collect()
    }

    /// Where west puts the HAL `hal` (its manifest path), found from the workspace.
    fn hal_dir(&self, hal: &str) -> PathBuf {
        hal_path(&self.vdir.workspace(), &self.zephyr_base, hal)
    }

    /// What the targets still need here. Blobs are known only for HALs already added; the
    /// blobs of a new HAL are found once it is fetched.
    pub fn needs(&self, home: &ZemHome, targets: &[ResolvedTarget]) -> Result<Needs> {
        let available = board_yml::manifest_projects(&self.zephyr_base);
        let mut needs = Needs::default();
        for target in targets {
            for hal in &target.hal_modules {
                if available.contains(hal)
                    && !self.state.hals.contains(hal)
                    && !needs.hals.contains(hal)
                {
                    needs.hals.push(hal.clone());
                }
            }
            for tc in sdk::missing_toolchains(&self.sdk_dir(home), &target.toolchains) {
                if !needs.toolchains.iter().any(|t| t == tc) {
                    needs.toolchains.push(tc.to_string());
                }
            }
        }
        // Only the targets' HALs: a HAL added for another board keeps its own blobs.
        let wanted: Vec<&String> = targets.iter().flat_map(|t| &t.hal_modules).collect();
        needs.blobs = blob_candidates(&self.hal_modules()?, &self.state)
            .into_iter()
            .filter(|c| wanted.contains(&&c.project))
            .collect();
        Ok(needs)
    }
}

/// The directory of the HAL `hal` in a workspace. West's default path for a project of
/// Zephyr's manifest is `modules/hal/<name without hal_>`, but the manifest may say otherwise,
/// so Zephyr's west.yml decides.
fn hal_path(workspace: &Path, zephyr_base: &Path, hal: &str) -> PathBuf {
    #[derive(serde::Deserialize)]
    struct WestYml {
        manifest: Section,
    }
    #[derive(serde::Deserialize)]
    struct Section {
        #[serde(default)]
        projects: Vec<Project>,
    }
    #[derive(serde::Deserialize)]
    struct Project {
        name: String,
        path: Option<String>,
    }
    let path = std::fs::read_to_string(zephyr_base.join("west.yml"))
        .ok()
        .and_then(|t| serde_yaml_ng::from_str::<WestYml>(&t).ok())
        .and_then(|w| w.manifest.projects.into_iter().find(|p| p.name == hal))
        .and_then(|p| p.path)
        .unwrap_or_else(|| hal.to_string());
    let dir = path
        .split('/')
        .filter(|c| !c.is_empty())
        .fold(workspace.to_path_buf(), |d, c| d.join(c));
    platform::canonicalize(&dir).unwrap_or(dir)
}

fn blobs_present(m: &ZephyrModule) -> bool {
    !m.blob_files.is_empty() && m.blob_files.iter().all(|f| f.is_file())
}

/// Modules with blobs that are neither in the workspace nor recorded as fetched.
fn blob_candidates(modules: &[ZephyrModule], state: &VersionState) -> Vec<Candidate> {
    modules
        .iter()
        .filter(|m| m.has_blobs && !blobs_present(m) && !state.blobs.contains(&m.name))
        .map(Candidate::new)
        .collect()
}

/// What some boards still need in a version's environment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Needs {
    pub hals: Vec<String>,
    pub toolchains: Vec<String>,
    /// Blobs of HALs already there (those of new HALs are found after fetching them).
    pub blobs: Vec<Candidate>,
}

impl Needs {
    pub fn is_empty(&self) -> bool {
        self.hals.is_empty() && self.toolchains.is_empty() && self.blobs.is_empty()
    }

    /// Whether the boards build without fetching anything (blobs aside: a build may not need
    /// them, and they are only fetched with consent).
    pub fn ready(&self) -> bool {
        self.hals.is_empty() && self.toolchains.is_empty()
    }
}

/// What [`add`] did.
#[derive(Debug, Default)]
pub struct Added {
    pub hals: Vec<String>,
    pub packages: usize,
    pub toolchains: Vec<String>,
    pub blobs: Vec<String>,
    /// Blobs not fetched for want of consent.
    pub declined: Vec<Candidate>,
}

impl Added {
    pub fn is_empty(&self) -> bool {
        self.hals.is_empty() && self.toolchains.is_empty() && self.blobs.is_empty()
    }
}

/// Reports each thing as it is added, one line each.
pub type Report<'a> = dyn FnMut(&str) + 'a;

/// Add what `targets` need to the version's environment. Blob licenses are accepted by
/// `accept` or, when it does not cover them, by `ask` (`None`: nobody to ask, not fetched).
pub fn add(
    home: &ZemHome,
    installed: &mut Installed,
    targets: &[ResolvedTarget],
    accept: &Accept,
    ask: Option<&mut Ask>,
    report: &mut Report,
    verbose: bool,
) -> Result<Added> {
    let _lock = installed.vdir.lock(home)?;
    // Another zem may have added some of it while this one waited.
    installed.reload()?;
    let needs = installed.needs(home, targets)?;
    let mut added = Added::default();

    let vdir = installed.vdir.clone();
    let runner = Runner::new(Some(vdir.dir.join(LOG_FILE)), verbose)?;
    let venv_dir = vdir.venv();
    let mut env = tool_env(home, &venv_dir);
    env.set("ZEPHYR_BASE", &installed.zephyr_base);
    let ws_dir = vdir.workspace();
    let west = vdir.west();
    let store = WorkspaceStore {
        dir: &ws_dir,
        west: &west,
        env: &env,
        runner: &runner,
        checkouts: None,
    };

    if !needs.hals.is_empty() {
        if installed.state.zephyr_commit.is_empty() {
            return Err(ZemError::CorruptState {
                path: vdir.state_path(),
                message: "no zephyr commit is recorded".to_string(),
            });
        }
        let mut hals = installed.state.hals.clone();
        hals.extend(needs.hals.iter().cloned());
        fsutil::atomic_write(
            &store.manifest_path(),
            render_manifest(&installed.state.zephyr_commit, &hals).as_bytes(),
        )?;
        // West updates projects that imports bring only all together. Zephyr and the HALs
        // already here are at commits they have, so only the new HALs are fetched.
        store.update()?;

        let requirements: Vec<PathBuf> = needs
            .hals
            .iter()
            .filter_map(|hal| module_yml::read(hal, &installed.hal_dir(hal)).transpose())
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flat_map(|m| m.pip_requirements)
            .filter(|p| p.is_file())
            .collect();
        let mut packages_line = None;
        if !requirements.is_empty() {
            let uv = uv::ensure(home)?;
            let builder = Builder {
                home,
                uv: &uv.path,
                env: &env,
                runner: &runner,
            };
            let constraints = vdir.dir.join(CONSTRAINTS_FILE);
            // What is there now: packages the user changed by hand stay as they are.
            let pins = &builder.freeze(&venv_dir)?;
            fsutil::atomic_write(&constraints, format!("{}\n", pins.join("\n")).as_bytes())?;
            builder
                .install(&venv_dir, &requirements, Some(&constraints), &[])
                .map_err(|e| {
                    e.with_command_hint(
                        "the HAL's Python requirements conflict with packages already in this \
                         version's environment, which zem never changes; `zem uninstall` and \
                         `zem install` the version to start over",
                        |tail| tail.contains(UNSATISFIABLE),
                    )
                })?;
            let freeze = builder.freeze(&venv_dir)?;
            added.packages = freeze.iter().filter(|p| !pins.contains(p)).count();
            installed.state.freeze = freeze;
            packages_line = Some(format!(
                "Python packages for {} ({} new)",
                needs.hals.join(", "),
                added.packages
            ));
        }
        installed.state.hals = hals;
        vdir.write_state(&installed.state)?;
        for hal in &needs.hals {
            report(&format!("HAL {hal}"));
        }
        if let Some(line) = packages_line {
            report(&line);
        }
        added.hals = needs.hals.clone();
    }

    if !needs.toolchains.is_empty() {
        SdkStore {
            home,
            version: &installed.state.sdk_version,
        }
        .ensure(&needs.toolchains)?;
        for tc in &needs.toolchains {
            report(&format!("toolchain {tc}"));
            if !installed.state.toolchains.contains(tc) {
                installed.state.toolchains.push(tc.clone());
            }
        }
        vdir.write_state(&installed.state)?;
        added.toolchains = needs.toolchains.clone();
    }

    // Blobs of the HALs just added are known only now.
    let wanted: Vec<&String> = targets.iter().flat_map(|t| &t.hal_modules).collect();
    let candidates: Vec<Candidate> = blob_candidates(&installed.hal_modules()?, &installed.state)
        .into_iter()
        .filter(|c| wanted.contains(&&c.project))
        .collect();
    let decision = blobs::decide(candidates, accept, ask)?;
    if !decision.accepted.is_empty() {
        let modules: Vec<&str> = decision
            .accepted
            .iter()
            .map(|c| c.module.as_str())
            .collect();
        // The candidates are the modules whose blob files are missing: fetch them even if
        // the workspace's marker says they were fetched once.
        store.ensure_blobs(&modules, true)?;
        for c in &decision.accepted {
            report(&format!("blobs of {}", c.project));
            if !installed.state.blobs.contains(&c.module) {
                installed.state.blobs.push(c.module.clone());
            }
            added.blobs.push(c.module.clone());
        }
        vdir.write_state(&installed.state)?;
    }
    added.declined = decision.declined;
    Ok(added)
}

/// One row of `zem board list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardRow {
    /// The board, with its SoC when the board has several.
    pub target: String,
    pub soc: String,
    pub status: BoardStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardStatus {
    Ready,
    Needs(Vec<String>),
    /// zem cannot resolve it (no vendor profile, unknown architecture, ...).
    Unsupported(String),
}

/// Every board target of the catalog (a board per SoC), with what it needs here. `filter`
/// matches the board name, its SoC, or the vendor directory it is in.
pub fn list(
    home: &ZemHome,
    installed: &Installed,
    project_root: Option<&Path>,
    filter: Option<&str>,
) -> Result<Vec<BoardRow>> {
    let catalog = installed.catalog(project_root);
    let filter = filter.map(str::to_ascii_lowercase);
    let version = installed.vdir.version.to_string();
    let mut rows = Vec::new();
    for board in catalog.boards() {
        let vendor_dir = board
            .dir
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        for soc in &board.socs {
            if let Some(f) = &filter
                && !(board.name.to_ascii_lowercase().contains(f.as_str())
                    || soc.name.to_ascii_lowercase().contains(f.as_str())
                    || vendor_dir.contains(f.as_str()))
            {
                continue;
            }
            let target = if board.socs.len() == 1 {
                board.name.clone()
            } else {
                format!("{}/{}", board.name, soc.name)
            };
            let status = match catalog.resolve(&target, &version) {
                Ok(resolved) => {
                    let needs = installed.needs(home, std::slice::from_ref(&resolved))?;
                    if needs.ready() {
                        BoardStatus::Ready
                    } else {
                        BoardStatus::Needs(needs.hals.into_iter().chain(needs.toolchains).collect())
                    }
                }
                Err(e) => BoardStatus::Unsupported(unsupported_reason(&e)),
            };
            rows.push(BoardRow {
                target,
                soc: soc.name.clone(),
                status,
            });
        }
    }
    rows.sort_by(|a, b| a.target.cmp(&b.target));
    rows.dedup_by(|a, b| a.target == b.target);
    Ok(rows)
}

fn unsupported_reason(e: &BoardError) -> String {
    match e {
        BoardError::UnsupportedSoc { soc_dir, .. } => format!("vendor soc/{soc_dir} not supported"),
        BoardError::UnknownArch { .. } => "unknown architecture".to_string(),
        BoardError::NoToolchain { .. } => "no known toolchain".to_string(),
        BoardError::InvalidTarget { .. } => "pick a CPU cluster".to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::fixtures;
    use crate::version::env::STATE_SCHEMA;

    fn state(hals: &[&str], blobs: &[&str]) -> VersionState {
        VersionState {
            schema: STATE_SCHEMA,
            version: "v4.2.0".into(),
            zephyr_commit: "c".into(),
            sdk_version: "0.17.4".into(),
            python: "3.12".into(),
            hals: hals.iter().map(|s| s.to_string()).collect(),
            toolchains: vec![],
            blobs: blobs.iter().map(|s| s.to_string()).collect(),
            freeze: vec![],
            complete: true,
        }
    }

    /// An installed v4.2.0 whose workspace's zephyr is the fixture tree.
    fn installed(home: &ZemHome, hals: &[&str]) -> (Installed, tempfile::TempDir) {
        let tree = fixtures::zephyr_tree();
        let version = ZephyrVersion::parse("v4.2.0").unwrap();
        let vdir = VersionDir::new(home, &version);
        fsutil::create_dir_all(&vdir.workspace()).unwrap();
        let st = state(hals, &[]);
        vdir.write_state(&st).unwrap();
        (
            Installed {
                vdir,
                state: st,
                zephyr_base: tree.path().to_path_buf(),
            },
            tree,
        )
    }

    fn module(name: &str, dir: &Path, has_blobs: bool, present: bool) -> ZephyrModule {
        let blob = dir.join("zephyr/blobs/x.bin");
        if present {
            fsutil::atomic_write(&blob, b"x").unwrap();
        }
        ZephyrModule {
            project: name.into(),
            name: name.into(),
            dir: dir.to_path_buf(),
            board_root: None,
            pip_requirements: vec![],
            has_blobs,
            blob_files: if has_blobs { vec![blob] } else { vec![] },
            blob_licenses: vec![],
            blob_description: None,
        }
    }

    #[test]
    fn blobs_are_offered_once_and_only_when_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let mods = [
            module("hal_a", &tmp.path().join("a"), true, false),
            module("hal_b", &tmp.path().join("b"), true, true),
            module("hal_c", &tmp.path().join("c"), false, false),
        ];
        let names = |c: Vec<Candidate>| c.into_iter().map(|c| c.module).collect::<Vec<_>>();
        assert_eq!(names(blob_candidates(&mods, &state(&[], &[]))), ["hal_a"]);
        assert!(blob_candidates(&mods, &state(&[], &["hal_a"])).is_empty());
    }

    #[test]
    fn needs_lists_missing_hals_and_toolchains() {
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().to_path_buf());
        let (inst, _tree) = installed(&home, &[]);
        let target = inst.resolve("esp32c3_devkitm", None).unwrap();
        let needs = inst.needs(&home, std::slice::from_ref(&target)).unwrap();
        assert_eq!(needs.hals, ["hal_espressif"]);
        assert_eq!(needs.toolchains, ["riscv64-zephyr-elf"]);
        assert!(!needs.ready());

        let (inst, _tree) = installed(&home, &["hal_espressif"]);
        let needs = inst.needs(&home, &[target]).unwrap();
        assert!(needs.hals.is_empty());
    }

    #[test]
    fn list_filters_and_explains_unsupported_boards() {
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().to_path_buf());
        let (inst, _tree) = installed(&home, &[]);
        let rows = list(&home, &inst, None, Some("esp32c3")).unwrap();
        assert!(
            rows.iter().any(|r| r.target == "esp32c3_devkitm"),
            "{rows:?}"
        );
        assert!(
            rows.iter()
                .all(|r| r.target.contains("esp32c3") || r.soc.contains("esp32c3"))
        );
        let all = list(&home, &inst, None, None).unwrap();
        assert!(
            all.iter()
                .any(|r| matches!(&r.status, BoardStatus::Unsupported(why) if why.contains("not supported"))),
            "{all:?}"
        );
    }

    #[test]
    fn hal_path_follows_zephyrs_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("ws/zephyr");
        fsutil::atomic_write(
            &base.join("west.yml"),
            b"manifest:\n  projects:\n    - name: hal_espressif\n      path: modules/hal/espressif\n",
        )
        .unwrap();
        let ws = tmp.path().join("ws");
        assert_eq!(
            hal_path(&ws, &base, "hal_espressif"),
            ws.join("modules/hal/espressif")
        );
        assert_eq!(hal_path(&ws, &base, "other"), ws.join("other"));
    }
}
