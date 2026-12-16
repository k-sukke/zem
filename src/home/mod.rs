pub mod keys;

use std::path::{Path, PathBuf};

pub use keys::{VenvKey, WestVenvKey, WorkspaceKey};

use crate::error::{Result, ZemError};
use crate::platform;

pub const ZEM_HOME_ENV: &str = "ZEM_HOME";

/// Name prefix of an installed Zephyr SDK (`zephyr-sdk-<version>`), as the SDK's own
/// archives name their top directory.
pub const SDK_DIR_PREFIX: &str = "zephyr-sdk-";

/// The single global root for everything zem downloads or builds outside a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZemHome {
    root: PathBuf,
}

impl ZemHome {
    /// Canonical, so paths derived from it match what west and CMake report
    /// (e.g. `/tmp` vs `/private/tmp` on macOS).
    pub fn resolve() -> Result<Self> {
        let root = match std::env::var_os(ZEM_HOME_ENV).filter(|v| !v.is_empty()) {
            Some(value) => {
                let path = PathBuf::from(value);
                if path.is_absolute() {
                    path
                } else {
                    std::env::current_dir()
                        .map_err(ZemError::io("."))?
                        .join(path)
                }
            }
            None => platform::default_zem_home()?,
        };
        Ok(Self::new(platform::canonicalize_lenient(&root)))
    }

    pub fn new(root: PathBuf) -> Self {
        ZemHome { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn workspaces_dir(&self) -> PathBuf {
        self.root.join("workspaces")
    }

    /// Project checkouts shared between workspaces, one per URL and commit.
    pub fn checkouts_dir(&self) -> PathBuf {
        self.root.join("checkouts")
    }

    pub fn venvs_dir(&self) -> PathBuf {
        self.root.join("venvs")
    }

    pub fn sdk_dir(&self) -> PathBuf {
        self.root.join("sdk")
    }

    pub fn python_dir(&self) -> PathBuf {
        self.root.join("python")
    }

    pub fn tools_dir(&self) -> PathBuf {
        self.root.join("tools")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }

    pub fn uv_cache_dir(&self) -> PathBuf {
        self.cache_dir().join("uv")
    }

    pub fn ccache_dir(&self) -> PathBuf {
        self.cache_dir().join("ccache")
    }

    pub fn zephyr_cache_dir(&self) -> PathBuf {
        self.cache_dir().join("zephyr")
    }

    /// Sparse checkouts of Zephyr's board and SoC metadata that `zem init` reads to find a
    /// board's modules before any workspace exists.
    pub fn zephyr_index_dir(&self) -> PathBuf {
        self.cache_dir().join("zephyr-index")
    }

    /// Stores are moved here before deletion, so an interrupted delete never leaves a
    /// half-removed store that still has a valid marker.
    pub fn trash_dir(&self) -> PathBuf {
        self.root.join("trash")
    }

    pub fn locks_dir(&self) -> PathBuf {
        self.root.join("locks")
    }

    pub fn westconfig_path(&self) -> PathBuf {
        self.root.join("westconfig")
    }

    /// The global default Zephyr version (`zem use --global`).
    pub fn global_version_path(&self) -> PathBuf {
        self.root.join("version")
    }

    /// One environment per Zephyr version (`zem install`).
    pub fn versions_dir(&self) -> PathBuf {
        self.root.join("versions")
    }

    /// `version` is a release tag or a full SHA, both valid directory names as they are.
    pub fn version_dir(&self, version: &str) -> PathBuf {
        self.versions_dir().join(version)
    }

    /// Per-project data (west config, activate scripts, logs), one directory per project root.
    pub fn projects_dir(&self) -> PathBuf {
        self.root.join("projects")
    }

    /// Which project roots used which Zephyr version, and when (for `zem cache gc` and
    /// `zem uninstall`).
    pub fn project_uses_path(&self) -> PathBuf {
        self.root.join("project-uses.json")
    }

    /// Zephyr's release tags, refreshed daily (`zem list`).
    pub fn zephyr_tags_cache_path(&self) -> PathBuf {
        self.cache_dir().join("zephyr-tags.json")
    }

    pub fn registry_path(&self) -> PathBuf {
        self.root.join("projects.json")
    }

    pub fn workspace_dir(&self, key: &WorkspaceKey) -> PathBuf {
        self.workspaces_dir().join(key.dir_name())
    }

    pub fn venv_dir(&self, key: &VenvKey) -> PathBuf {
        self.venvs_dir().join(key.dir_name())
    }

    pub fn sdk_install_dir(&self, version: &str) -> PathBuf {
        self.sdk_dir().join(format!("{SDK_DIR_PREFIX}{version}"))
    }

    /// Verified release downloads waiting to be unpacked (sdk, uv).
    pub fn downloads_dir(&self) -> PathBuf {
        self.cache_dir().join("downloads")
    }

    /// Directory holding the uv release `version` (contains `uv` and `uvx`).
    pub fn uv_dir(&self, version: &str) -> PathBuf {
        self.tools_dir().join("uv").join(version)
    }

    pub fn uv_bin(&self, version: &str) -> PathBuf {
        self.uv_dir(version).join(crate::platform::exe_name("uv"))
    }

    /// Shared, read-mostly venvs for west (never garbage-collected as project venvs are).
    pub fn west_venv_dir(&self, key: &WestVenvKey) -> PathBuf {
        self.tools_dir().join("west").join(key.dir_name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_rooted() {
        let home = ZemHome::new(PathBuf::from("zh"));
        assert_eq!(
            home.uv_cache_dir(),
            Path::new("zh").join("cache").join("uv")
        );
        assert_eq!(
            home.sdk_install_dir("0.17.4"),
            Path::new("zh").join("sdk").join("zephyr-sdk-0.17.4")
        );
        let ws = WorkspaceKey::new("{}", &Default::default());
        assert!(home.workspace_dir(&ws).starts_with(home.workspaces_dir()));
    }
}
