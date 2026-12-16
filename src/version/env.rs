//! One environment per Zephyr version under `ZEM_HOME/versions/<version>/`
//! (docs/version-mode-design.md §6): a west workspace with Zephyr and only the HALs fetched so
//! far, a venv with west and Zephyr's requirements, and `state.json`.
//!
//! Environments only grow: installing never updates or removes what is there. A version is
//! installed once `state.json` says `complete`; anything else in its directory is an
//! interrupted install, which the next install discards.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::ZephyrVersion;
use crate::config::{DEFAULT_PYTHON_VERSION, EnvConfig, SdkVersion};
use crate::env::{EnvBuilder, EnvLocations, zem_env};
use crate::error::{Result, ZemError};
use crate::fsutil;
use crate::home::ZemHome;
use crate::manifest::template::{ZEPHYR_REMOTE, ZEPHYR_URL_BASE};
use crate::manifest::{MANIFEST_DIR, ZEPHYR_PROJECT};
use crate::platform;
use crate::process::Runner;
use crate::progress::Steps;
use crate::store::sdk::{self, SdkStore};
use crate::store::uv::{self, UV_VERSION};
use crate::store::venv::{self, Builder, REQUIREMENTS, WEST_REQUIREMENT};
use crate::store::workspace::{Source, WorkspaceStore};
use crate::store::{self as stores, FileLock, gc};
use crate::tools;

pub const STATE_FILE: &str = "state.json";
pub const STATE_SCHEMA: u32 = 1;
/// Installed into every version's venv next to Zephyr's requirements.
pub const BUILD_PACKAGES: &[&str] = &["cmake", "ninja"];
const LOG_FILE: &str = "install.log";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionState {
    pub schema: u32,
    pub version: String,
    pub zephyr_commit: String,
    pub sdk_version: String,
    pub python: String,
    /// West projects of Zephyr's manifest fetched so far (the manifest's allowlist).
    #[serde(default)]
    pub hals: Vec<String>,
    /// SDK toolchains added for this version.
    #[serde(default)]
    pub toolchains: Vec<String>,
    /// Modules whose blobs were fetched.
    #[serde(default)]
    pub blobs: Vec<String>,
    /// `uv pip freeze` of the venv.
    #[serde(default)]
    pub freeze: Vec<String>,
    #[serde(default)]
    pub complete: bool,
}

/// The paths of one version's environment.
#[derive(Debug, Clone)]
pub struct VersionDir {
    pub version: ZephyrVersion,
    pub dir: PathBuf,
}

impl VersionDir {
    pub fn new(home: &ZemHome, version: &ZephyrVersion) -> Self {
        VersionDir {
            version: version.clone(),
            dir: home.version_dir(&version.to_string()),
        }
    }

    pub fn workspace(&self) -> PathBuf {
        self.dir.join("workspace")
    }

    pub fn venv(&self) -> PathBuf {
        self.dir.join("venv")
    }

    pub fn state_path(&self) -> PathBuf {
        self.dir.join(STATE_FILE)
    }

    pub fn log_path(&self) -> PathBuf {
        self.dir.join(LOG_FILE)
    }

    pub fn west(&self) -> PathBuf {
        venv::west_bin(&self.venv())
    }

    /// The state of a complete install; `None` for a missing or interrupted one. A state
    /// from another zem (another schema) is an error, so nothing discards that environment.
    pub fn read_state(&self) -> Result<Option<VersionState>> {
        let path = self.state_path();
        let Some(raw) = fsutil::read_json::<serde_json::Value>(&path)? else {
            return Ok(None);
        };
        if raw.get("complete").and_then(|c| c.as_bool()) != Some(true) {
            return Ok(None);
        }
        let schema = raw.get("schema").and_then(|s| s.as_u64());
        if schema != Some(u64::from(STATE_SCHEMA)) {
            return Err(ZemError::CorruptState {
                path,
                message: format!(
                    "schema {} is not {STATE_SCHEMA}; another zem release installed this version",
                    schema.map_or("missing".to_string(), |s| s.to_string())
                ),
            });
        }
        serde_json::from_value(raw)
            .map(Some)
            .map_err(|e| ZemError::CorruptState {
                path,
                message: e.to_string(),
            })
    }

    /// Unmarks the install first, so an environment a failed removal leaves behind never
    /// counts as installed.
    fn discard(&self, home: &ZemHome) -> Result<()> {
        match std::fs::remove_file(self.state_path()) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(ZemError::io(self.state_path())(e)),
        }
        gc::discard(home, &self.dir)
    }

    pub fn write_state(&self, state: &VersionState) -> Result<()> {
        fsutil::write_json(&self.state_path(), state)
    }

    /// Held while the environment changes (install, adding boards, uninstall).
    pub fn lock(&self, home: &ZemHome) -> Result<FileLock> {
        stores::lock(home, &lock_name(&self.version))
    }
}

pub fn lock_name(version: &ZephyrVersion) -> String {
    format!("version-{version}")
}

/// The internal manifest: Zephyr at `revision` (the version, or once installed its commit, so
/// `west update` never fetches Zephyr again), importing only `hals` from Zephyr's own
/// west.yml. Without any HAL there is no `import` at all, since west reads an empty
/// `name-allowlist` as "no filter" and would import every module.
pub fn render_manifest(revision: &str, hals: &[String]) -> String {
    let mut out = String::from("# Generated by zem for this Zephyr version; do not edit.\n");
    let _ = write!(
        out,
        "manifest:\n  remotes:\n    - name: {ZEPHYR_REMOTE}\n      url-base: {ZEPHYR_URL_BASE}\n  \
         projects:\n    - name: {ZEPHYR_PROJECT}\n      remote: {ZEPHYR_REMOTE}\n      revision: {revision}\n"
    );
    if hals.is_empty() {
        out.push_str("      west-commands: scripts/west-commands.yml\n");
    } else {
        out.push_str("      import:\n        name-allowlist:\n");
        for hal in hals {
            let _ = writeln!(out, "          - {hal}");
        }
    }
    let _ = write!(out, "  self:\n    path: {MANIFEST_DIR}\n");
    out
}

/// The isolated environment for commands run on behalf of the version's venv.
pub fn tool_env(home: &ZemHome, venv_dir: &Path) -> EnvBuilder {
    zem_env(
        &EnvLocations {
            home,
            venv_dir,
            zephyr_base: None,
            sdk_dir: None,
            west_config: None,
        },
        &EnvConfig::default(),
    )
    .without_git_repository(&[])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallOutcome {
    AlreadyInstalled,
    Installed,
}

/// Make sure `version` is installed. Callers print nothing else while this runs: it reports
/// its own steps on stderr.
pub fn install(home: &ZemHome, version: &ZephyrVersion, verbose: bool) -> Result<InstallOutcome> {
    platform::ensure_supported("zem install")?;
    let vdir = VersionDir::new(home, version);
    if vdir.read_state()?.is_some() {
        return Ok(InstallOutcome::AlreadyInstalled);
    }
    let _lock = vdir.lock(home)?;
    // Another zem may have finished it while this one waited for the lock. An unparsable
    // state (not another schema, which read_state refuses) is an interrupted install.
    match vdir.read_state() {
        Ok(Some(_)) => return Ok(InstallOutcome::AlreadyInstalled),
        Ok(None) => {}
        Err(ZemError::CorruptState { message, .. }) if !message.contains("schema") => {}
        Err(e) => return Err(e),
    }
    if vdir.dir.exists() {
        vdir.discard(home)?;
    }
    fsutil::create_dir_all(&vdir.dir)?;
    for dir in [home.locks_dir(), home.cache_dir()] {
        fsutil::create_dir_all(&dir)?;
    }
    fsutil::touch(&home.westconfig_path())?;

    let mut steps = Steps::new(4);
    let result = install_steps(home, &vdir, verbose, &mut steps);
    if result.is_err() && steps.started() {
        steps.fail();
        eprintln!("full log: {}", vdir.log_path().display());
    }
    result.map(|()| InstallOutcome::Installed)
}

fn install_steps(
    home: &ZemHome,
    vdir: &VersionDir,
    verbose: bool,
    steps: &mut Steps,
) -> Result<()> {
    let runner = Runner::new(Some(vdir.log_path()), verbose)?;
    let venv_dir = vdir.venv();
    let env = tool_env(home, &venv_dir);
    tools::require_in_env(&env, &tools::GIT)?;
    let python = DEFAULT_PYTHON_VERSION;

    steps.begin("Python environment");
    let uv = uv::ensure(home)?;
    let builder = Builder {
        home,
        uv: &uv.path,
        env: &env,
        runner: &runner,
    };
    builder.create(python, &venv_dir)?;
    builder.install(&venv_dir, &[], None, &[WEST_REQUIREMENT.to_string()])?;
    steps.done(format!(
        "uv {UV_VERSION} {}, Python {python} with west",
        if uv.fetched { "downloaded" } else { "ready" },
    ));

    steps.begin(&format!("Zephyr {}", vdir.version));
    let ws_dir = vdir.workspace();
    fsutil::create_dir_all(&ws_dir)?;
    let west = vdir.west();
    let ws = WorkspaceStore {
        dir: &ws_dir,
        west: &west,
        env: &env,
        runner: &runner,
        checkouts: None,
    }
    .ensure(
        Source::Frozen(&render_manifest(&vdir.version.to_string(), &[])),
        false,
    )?;
    let zephyr_commit = ws
        .projects
        .get(ZEPHYR_PROJECT)
        .map(|p| p.commit.clone())
        .filter(|c| !c.is_empty())
        .ok_or_else(|| ZemError::CorruptState {
            path: ws_dir.clone(),
            message: "west resolved no zephyr commit".to_string(),
        })?;
    steps.done(format!(
        "zephyr @ {}",
        &zephyr_commit[..zephyr_commit.len().min(12)]
    ));

    steps.begin("Python requirements");
    let requirements: Vec<PathBuf> = REQUIREMENTS
        .iter()
        .map(|r| ws.zephyr_base.join(r))
        .collect();
    let packages: Vec<String> = BUILD_PACKAGES.iter().map(|p| p.to_string()).collect();
    builder.install(&venv_dir, &requirements, None, &packages)?;
    let freeze = builder.freeze(&venv_dir)?;
    steps.done(format!("installed {} packages", freeze.len()));

    let sdk_version = sdk::resolve_version(&SdkVersion::Auto, &ws.zephyr_base)?;
    steps.begin(&format!("Zephyr SDK {sdk_version}"));
    let out = SdkStore {
        home,
        version: &sdk_version,
    }
    .ensure::<&str>(&[])?;
    steps.done(if out.installed.is_empty() {
        "ready (toolchains come with boards)".to_string()
    } else {
        "installed (toolchains come with boards)".to_string()
    });

    vdir.write_state(&VersionState {
        schema: STATE_SCHEMA,
        version: vdir.version.to_string(),
        zephyr_commit,
        sdk_version,
        python: python.to_string(),
        hals: Vec::new(),
        toolchains: Vec::new(),
        blobs: Vec::new(),
        freeze,
        complete: true,
    })
}

/// What still uses `version`, as reasons for `zem uninstall` to refuse.
pub fn users(home: &ZemHome, version: &ZephyrVersion) -> Vec<String> {
    let mut users = Vec::new();
    let global = home.global_version_path();
    if let Ok(text) = std::fs::read_to_string(&global)
        && super::parse_file(&global, &text).ok().as_ref() == Some(version)
    {
        users.push(format!("the global default ({})", global.display()));
    }
    // Projects zem ran in, whose `.zephyr-version` still names the version: the record may
    // be stale (the file edited, the project moved), so the file decides.
    for root in crate::store::uses::load(home).projects.keys() {
        let file = std::path::Path::new(root).join(super::VERSION_FILE);
        if let Ok(text) = std::fs::read_to_string(&file)
            && super::parse_file(&file, &text).ok().as_ref() == Some(version)
        {
            users.push(root.clone());
        }
    }
    users
}

/// Remove an installed (or partly installed) version. The SDK stays: other versions may
/// share it, and `zem cache gc` removes it once none does.
pub fn uninstall(home: &ZemHome, version: &ZephyrVersion) -> Result<()> {
    let vdir = VersionDir::new(home, version);
    if !vdir.dir.exists() {
        return Err(ZemError::VersionNotInstalled {
            version: version.to_string(),
        });
    }
    let _lock = vdir.lock(home)?;
    // Another zem may have removed it while this one waited for the lock.
    if !vdir.dir.exists() {
        return Err(ZemError::VersionNotInstalled {
            version: version.to_string(),
        });
    }
    vdir.discard(home)
}

/// Every version directory with a complete install, with its state.
pub fn installed_states(home: &ZemHome) -> Vec<(VersionDir, VersionState)> {
    super::installed(home)
        .into_iter()
        .filter_map(|v| {
            let vdir = VersionDir::new(home, &v);
            let state = vdir.read_state().ok().flatten()?;
            Some((vdir, state))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_from_other_releases_are_kept_and_uninstall_unmarks_first() {
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().to_path_buf());
        let v = ZephyrVersion::parse("v4.2.0").unwrap();
        let vdir = VersionDir::new(&home, &v);
        fsutil::create_dir_all(&vdir.dir).unwrap();
        let write = |text: &str| std::fs::write(vdir.state_path(), text).unwrap();

        write(r#"{"complete": false}"#);
        assert!(vdir.read_state().unwrap().is_none());
        assert!(!super::super::is_installed(&home, &v));
        // Another schema: an error, yet installed (nothing may discard it).
        write(r#"{"schema": 2, "complete": true}"#);
        assert!(vdir.read_state().is_err());
        assert!(super::super::is_installed(&home, &v));
        assert!(installed_states(&home).is_empty());
        // Unparsable: not installed.
        write("{");
        assert!(!super::super::is_installed(&home, &v));

        uninstall(&home, &v).unwrap();
        assert!(!vdir.dir.exists());
        assert!(matches!(
            uninstall(&home, &v),
            Err(ZemError::VersionNotInstalled { .. })
        ));
    }

    #[test]
    fn manifest_imports_nothing_until_a_hal_is_added() {
        let empty = render_manifest("v4.2.0", &[]);
        assert!(!empty.contains("import"), "{empty}");
        assert!(empty.contains("revision: v4.2.0\n"), "{empty}");
        assert!(
            empty.contains("west-commands: scripts/west-commands.yml"),
            "{empty}"
        );
        let parsed =
            crate::manifest::ProjectManifest::parse(Path::new("west.yml"), &empty).unwrap();
        assert_eq!(parsed.projects()[0].name, "zephyr");

        let with = render_manifest("v4.2.0", &["hal_espressif".to_string()]);
        assert!(
            with.contains("import:\n        name-allowlist:\n          - hal_espressif\n"),
            "{with}"
        );
        crate::manifest::ProjectManifest::parse(Path::new("west.yml"), &with).unwrap();
    }

    #[test]
    fn interrupted_installs_are_not_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().to_path_buf());
        let v = ZephyrVersion::parse("v4.2.0").unwrap();
        let vdir = VersionDir::new(&home, &v);
        let mut state = VersionState {
            schema: STATE_SCHEMA,
            version: "v4.2.0".into(),
            zephyr_commit: "x".into(),
            sdk_version: "0.17.4".into(),
            python: "3.12".into(),
            hals: vec![],
            toolchains: vec![],
            blobs: vec![],
            freeze: vec![],
            complete: false,
        };
        fsutil::create_dir_all(&vdir.dir).unwrap();
        vdir.write_state(&state).unwrap();
        assert!(vdir.read_state().unwrap().is_none());
        assert!(!super::super::is_installed(&home, &v));
        state.complete = true;
        vdir.write_state(&state).unwrap();
        assert!(vdir.read_state().unwrap().is_some());
        assert!(super::super::is_installed(&home, &v));
    }

    #[test]
    fn the_global_default_keeps_a_version() {
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().to_path_buf());
        let v = ZephyrVersion::parse("v4.2.0").unwrap();
        assert!(users(&home, &v).is_empty());
        super::super::write_file(&home.global_version_path(), &v).unwrap();
        assert_eq!(users(&home, &v).len(), 1);
    }
}
