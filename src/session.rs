//! The project zem runs in: its Zephyr version's environment, ready to run west or other
//! tools in isolation.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::config::{EnvConfig, LoadedConfig};
use crate::env::{EnvBuilder, EnvLocations, zem_env};
use crate::error::{Result, ZemError};
use crate::fsutil;
use crate::home::ZemHome;
use crate::platform;
use crate::project::data::ProjectData;
use crate::project::west_config::{self, WestConfigInputs};
use crate::project::{ProjectState, STATE_SCHEMA};
use crate::store::{sdk, uses};
use crate::version::boards::Installed;
use crate::version::{self, Resolved};

const BUILD_DIR: &str = "build";

pub struct Session {
    pub home: ZemHome,
    pub resolved: Resolved,
    pub installed: Installed,
    pub data: ProjectData,
}

impl Session {
    /// Never installs implicitly: a version that is not installed is an error pointing at
    /// `zem install`.
    pub fn open(cwd: &Path) -> Result<Self> {
        let session = Self::load(cwd)?;
        session.prepare()?;
        Ok(session)
    }

    /// Writes the project's data and records the use; [`Session::open`] without it is
    /// [`Session::load`].
    pub fn prepare(&self) -> Result<()> {
        let session = self;
        session.write_west_config()?;
        let exe = std::env::current_exe().map_err(ZemError::io("zem"))?;
        session.data.prepare(&exe)?;
        // Only guides cleanup: never fail a command over it.
        let _ = uses::record(
            &session.home,
            session.data.root(),
            &session.resolved.version.to_string(),
        );
        Ok(())
    }

    /// Like [`Session::open`], but writes nothing (for `zem doctor`).
    pub fn load(cwd: &Path) -> Result<Self> {
        let home = ZemHome::resolve()?;
        let resolved = version::require(cwd, &home)?;
        let installed = Installed::open(&home, &resolved.version)?;
        let data = ProjectData::new(&resolved.root, &home)?;
        Ok(Session {
            home,
            resolved,
            installed,
            data,
        })
    }

    pub fn root(&self) -> &Path {
        self.data.root()
    }

    /// The environment for tools zem launches and for the user's shell (`zem env`).
    pub fn env(&self) -> EnvBuilder {
        zem_env(
            &EnvLocations {
                home: &self.home,
                venv_dir: &self.installed.vdir.venv(),
                zephyr_base: Some(&self.installed.zephyr_base),
                sdk_dir: Some(&self.installed.sdk_dir(&self.home)),
                west_config: Some(&self.west_config_path()),
            },
            &EnvConfig::default(),
        )
    }

    pub fn west(&self) -> PathBuf {
        self.installed.vdir.west()
    }

    /// Fixed: pass `west build -d` to build elsewhere.
    pub fn build_dir(&self) -> PathBuf {
        self.root().join(BUILD_DIR)
    }

    pub fn west_config_path(&self) -> PathBuf {
        self.data.west_config_path()
    }

    /// The project's `boards/` when it defines boards (and is a project: see
    /// [`version::Resolved::project_root`]).
    pub fn board_roots(&self) -> Vec<PathBuf> {
        Installed::board_roots(self.resolved.project_root())
    }

    /// Rewritten on every open, so it follows the version and the project's location.
    /// `west build` reuses an existing CMake cache (Zephyr base, board roots) unless told
    /// otherwise, so a changed west config drops the cache to force a reconfigure.
    fn write_west_config(&self) -> Result<()> {
        let text = west_config::render(&WestConfigInputs {
            board: None,
            zephyr_base: &self.installed.zephyr_base,
            build_dir: &self.build_dir(),
            user_cache_dir: &self.home.zephyr_cache_dir(),
            board_roots: &self.board_roots(),
        });
        let path = self.west_config_path();
        if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
            fsutil::atomic_write(&path, text.as_bytes())?;
            let cache = self.build_dir().join("CMakeCache.txt");
            if cache.exists() {
                let board = crate::cli::build_board::cached_board(&cache).unwrap_or_default();
                std::fs::remove_file(&cache).map_err(ZemError::io(&cache))?;
                eprintln!(
                    "{} build settings changed; the next `west build` reconfigures {}{}",
                    console::style("note:").cyan().bold(),
                    self.build_dir().display(),
                    if board.is_empty() {
                        String::new()
                    } else {
                        format!(" (it was for {board}: pass `-b {board}` if west asks)")
                    }
                );
            }
        }
        Ok(())
    }

    /// `west <args>` in the project root with the isolated environment.
    pub fn west_command(&self, env: &EnvBuilder) -> Command {
        let mut cmd = env.command(self.west());
        cmd.current_dir(self.root());
        cmd
    }

    /// Resolve `program` against the isolated PATH, so `zem run west` picks the venv's west.
    pub fn resolve_program(&self, env: &EnvBuilder, program: &str) -> Result<PathBuf> {
        env.which(program)
            .ok_or_else(|| ZemError::CommandNotFound(program.to_string()))
    }
}

/// zem 0.5's check of a synced project (used by `zem doctor` until the project mode goes).
pub fn check(state: &ProjectState, loaded: &LoadedConfig, home: &ZemHome) -> Result<()> {
    let stale = |reason: String| Err(ZemError::NotSynced { reason });
    if state.schema != STATE_SCHEMA {
        return stale("the project state was written by an incompatible zem version".into());
    }
    if state.config_hash != loaded.content_hash {
        return stale("zem.toml or west.yml changed since the last sync".into());
    }
    if state.zem_home != home.root() {
        return stale(format!(
            "the project was synced with ZEM_HOME={}, but ZEM_HOME is now {}",
            state.zem_home.display(),
            home.root().display()
        ));
    }
    let sdk = &state.sdk;
    let mut required = vec![
        state.zephyr_base.clone(),
        platform::venv_python(&state.venv.path),
        crate::store::venv::west_bin(&state.venv.path),
    ];
    required.extend(state.modules.values().cloned());
    required.extend(
        state
            .toolchains()
            .into_iter()
            .map(|tc| sdk::toolchain_gcc(&sdk.path, tc)),
    );
    match required.iter().find(|p| !p.exists()) {
        Some(missing) => stale(format!("{} is missing", missing.display())),
        None => Ok(()),
    }
}
