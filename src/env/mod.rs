mod sanitize;
pub mod shell;

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

pub use sanitize::{GIT_REPOSITORY_VARS, is_denied, is_polluting_path_entry, is_python_env_bin};

use crate::home::ZemHome;
use crate::platform;

const PATH: &str = "PATH";
const PATHEXT: &str = "PATHEXT";

/// The complete environment handed to child processes. Children never inherit zem's own
/// environment directly; [`EnvBuilder::apply`] clears it first.
#[derive(Debug, Clone, Default)]
pub struct EnvBuilder {
    vars: Vec<(OsString, OsString)>,
}

impl EnvBuilder {
    pub fn from_vars<K: Into<OsString>, V: Into<OsString>>(
        vars: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        let mut env = EnvBuilder::default();
        for (k, v) in vars {
            env.set(k, v);
        }
        env
    }

    pub fn from_current() -> Self {
        Self::from_vars(std::env::vars_os())
    }

    fn position(&self, key: &OsStr) -> Option<usize> {
        self.vars
            .iter()
            .position(|(k, _)| platform::env_key_eq(k, key))
    }

    pub fn get(&self, key: impl AsRef<OsStr>) -> Option<&OsStr> {
        self.position(key.as_ref())
            .map(|i| self.vars[i].1.as_os_str())
    }

    /// `program` as this environment's PATH resolves it (PATHEXT applies on Windows).
    pub fn which(&self, program: &str) -> Option<PathBuf> {
        let path = self.get("PATH").unwrap_or(OsStr::new(""));
        let cwd = std::env::current_dir().ok()?;
        which::which_in(program, Some(path), cwd).ok()
    }

    pub fn set(&mut self, key: impl Into<OsString>, value: impl Into<OsString>) {
        let key = key.into();
        let value = value.into();
        match self.position(&key) {
            Some(i) => self.vars[i].1 = value,
            None => self.vars.push((key, value)),
        }
    }

    pub fn remove(&mut self, key: impl AsRef<OsStr>) {
        let key = key.as_ref();
        self.vars.retain(|(k, _)| !platform::env_key_eq(k, key));
    }

    pub fn vars(&self) -> impl Iterator<Item = (&OsStr, &OsStr)> {
        self.vars
            .iter()
            .map(|(k, v)| (k.as_os_str(), v.as_os_str()))
    }

    pub fn path_entries(&self) -> Vec<PathBuf> {
        self.get(PATH)
            .map(|p| std::env::split_paths(p).collect())
            .unwrap_or_default()
    }

    fn set_path_entries(&mut self, entries: Vec<PathBuf>) {
        if let Ok(joined) = std::env::join_paths(entries) {
            self.set(PATH, joined);
        }
    }

    /// Drop variables from vendor SDKs (ESP-IDF, ...), other Zephyr and Python setups and their
    /// PATH entries.
    pub fn sanitize(&mut self) {
        let foreign_prefixes: Vec<PathBuf> = ["VIRTUAL_ENV", "CONDA_PREFIX"]
            .iter()
            .filter_map(|k| self.get(k).filter(|v| !v.is_empty()).map(PathBuf::from))
            .collect();

        self.vars.retain(|(k, _)| !is_denied(k));

        let entries = self
            .path_entries()
            .into_iter()
            .filter(|p| !is_polluting_path_entry(p, &foreign_prefixes) && !is_python_env_bin(p))
            .collect();
        self.set_path_entries(entries);
    }

    /// Drop the variables that point git at another repository (`GIT_DIR`, ...), for commands
    /// that run git on the workspace.
    pub fn without_git_repository(mut self) -> Self {
        for key in GIT_REPOSITORY_VARS {
            self.remove(key);
        }
        self
    }

    pub fn prepend_path(&mut self, dir: &Path) {
        let mut entries = vec![dir.to_path_buf()];
        entries.extend(self.path_entries().into_iter().filter(|p| p != dir));
        self.set_path_entries(entries);
    }

    /// Append `exts` to the `;`-separated `PATHEXT` (starting from `default` when it is unset),
    /// skipping extensions it already lists, compared case-insensitively as Windows does.
    pub fn append_pathext(&mut self, exts: &[&str], default: &str) {
        if exts.is_empty() {
            return;
        }
        let mut value = self
            .get(PATHEXT)
            .filter(|v| !v.is_empty())
            .map(|v| v.to_string_lossy().into_owned())
            .unwrap_or_else(|| default.to_string());
        for ext in exts {
            if !value.split(';').any(|e| e.eq_ignore_ascii_case(ext)) {
                if !value.is_empty() && !value.ends_with(';') {
                    value.push(';');
                }
                value.push_str(ext);
            }
        }
        self.set(PATHEXT, value);
    }

    pub fn apply(&self, cmd: &mut Command) {
        cmd.env_clear();
        cmd.envs(self.vars.iter().map(|(k, v)| (k, v)));
    }

    pub fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut cmd = Command::new(program);
        self.apply(&mut cmd);
        cmd
    }
}

/// Locations the isolated environment points at. Fields that are not known yet stay `None`.
pub struct EnvLocations<'a> {
    pub home: &'a ZemHome,
    pub venv_dir: &'a Path,
    pub zephyr_base: Option<&'a Path>,
    pub sdk_dir: Option<&'a Path>,
    /// The project's west configuration. Installs leave it unset so west manages the
    /// version's workspace with its own `.west/config`.
    pub west_config: Option<&'a Path>,
}

pub fn zem_env(locations: &EnvLocations<'_>) -> EnvBuilder {
    zem_env_from(EnvBuilder::from_current(), locations)
}

pub fn zem_env_from(mut env: EnvBuilder, loc: &EnvLocations<'_>) -> EnvBuilder {
    let home = loc.home;
    env.sanitize();
    env.prepend_path(&platform::venv_bin_dir(loc.venv_dir));
    env.append_pathext(platform::script_pathext(), platform::default_pathext());

    env.set("ZEM_ACTIVE", "1");
    env.set("ZEM_HOME", home.root());
    env.set("VIRTUAL_ENV", loc.venv_dir);
    env.set("WEST_CONFIG_GLOBAL", home.westconfig_path());
    env.set("WEST_CONFIG_SYSTEM", home.westconfig_path());
    env.set("PYTHONNOUSERSITE", "1");
    env.set("UV_CACHE_DIR", home.uv_cache_dir());
    env.set("UV_PYTHON_INSTALL_DIR", home.python_dir());
    env.set("CCACHE_DIR", home.ccache_dir());
    if let Some(base) = loc.zephyr_base {
        env.set("ZEPHYR_BASE", base);
    }
    if let Some(sdk) = loc.sdk_dir {
        env.set("ZEPHYR_SDK_INSTALL_DIR", sdk);
        env.set("ZEPHYR_TOOLCHAIN_VARIANT", "zephyr");
    }
    if let Some(west_config) = loc.west_config {
        env.set("WEST_CONFIG_LOCAL", west_config);
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn polluted() -> EnvBuilder {
        let path = std::env::join_paths([
            PathBuf::from("/home/me/.espressif/tools/xtensa/bin"),
            PathBuf::from("/opt/esp-idf/tools"),
            PathBuf::from("/old/venv/bin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/home/me/zephyr-sdk-0.16.8/arm-zephyr-eabi/bin"),
        ])
        .unwrap();
        EnvBuilder::from_vars([
            ("PATH", path),
            ("IDF_PATH", "/opt/esp-idf".into()),
            ("ZEPHYR_BASE", "/other/zephyr".into()),
            ("VIRTUAL_ENV", "/old/venv".into()),
            ("PIP_INDEX_URL", "https://mirror".into()),
            ("HTTPS_PROXY", "http://proxy".into()),
            ("HOME", "/home/me".into()),
        ])
    }

    #[test]
    fn sanitize_removes_foreign_setups() {
        let mut env = polluted();
        env.sanitize();
        for gone in ["IDF_PATH", "ZEPHYR_BASE", "VIRTUAL_ENV", "PIP_INDEX_URL"] {
            assert!(env.get(gone).is_none(), "{gone} should be removed");
        }
        assert!(env.get("HOME").is_some());
        assert!(env.get("HTTPS_PROXY").is_some());
        assert_eq!(env.path_entries(), [PathBuf::from("/usr/bin")]);
    }

    #[test]
    fn pathext_gets_missing_extensions_once() {
        let mut env = EnvBuilder::from_vars([("PATHEXT", ".COM;.EXE;.BAT")]);
        env.append_pathext(&[".PY"], ".COM;.EXE");
        assert_eq!(env.get("PATHEXT"), Some(OsStr::new(".COM;.EXE;.BAT;.PY")));
        env.append_pathext(&[".py"], ".COM;.EXE");
        assert_eq!(env.get("PATHEXT"), Some(OsStr::new(".COM;.EXE;.BAT;.PY")));

        let mut unset = EnvBuilder::default();
        unset.append_pathext(&[".PY"], ".COM;.EXE");
        assert_eq!(unset.get("PATHEXT"), Some(OsStr::new(".COM;.EXE;.PY")));

        let mut untouched = EnvBuilder::default();
        untouched.append_pathext(&[], ".COM;.EXE");
        assert!(untouched.get("PATHEXT").is_none());
    }

    #[test]
    fn zem_env_points_at_zem_locations() {
        let home = ZemHome::new(PathBuf::from("/zh"));
        let venv = PathBuf::from("/zh/venvs/py3.12-x");
        let base = PathBuf::from("/zh/workspaces/w/zephyr");
        let env = zem_env_from(
            polluted(),
            &EnvLocations {
                home: &home,
                venv_dir: &venv,
                zephyr_base: Some(&base),
                sdk_dir: None,
                west_config: None,
            },
        );
        assert_eq!(env.path_entries()[0], platform::venv_bin_dir(&venv));
        assert!(env.get("WEST_CONFIG_LOCAL").is_none());
        assert_eq!(env.get("ZEPHYR_BASE"), Some(base.as_os_str()));
        assert_eq!(env.get("VIRTUAL_ENV"), Some(venv.as_os_str()));
        assert!(env.get("ZEPHYR_SDK_INSTALL_DIR").is_none());
        assert!(env.get("IDF_PATH").is_none());
        // Only Windows adds extensions (`.PY`), so west runners find `esptool.py`.
        let pathext = env
            .get("PATHEXT")
            .map(|v| v.to_string_lossy().to_uppercase());
        for ext in platform::script_pathext() {
            let pathext = pathext.as_deref().unwrap_or_default();
            assert!(pathext.split(';').any(|e| e == *ext), "{pathext}");
        }
    }

    #[test]
    fn set_replaces_existing_key() {
        let mut env = EnvBuilder::from_vars([("A", "1")]);
        env.set("A", "2");
        assert_eq!(env.vars().count(), 1);
        assert_eq!(env.get("A"), Some(OsStr::new("2")));
    }
}
