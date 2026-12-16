use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use crate::vendor;

/// Besides these, every vendor profile adds the variables of its own SDK (`crate::vendor`).
pub const DENY_PREFIXES: &[&str] = &["ZEPHYR_", "CONDA_", "PIP_", "UV_", "WEST_CONFIG_"];

pub const DENY_EXACT: &[&str] = &[
    "VIRTUAL_ENV",
    "PYTHONPATH",
    "PYTHONHOME",
    "OPENOCD_SCRIPTS",
    "GNUARMEMB_TOOLCHAIN_PATH",
    "CROSS_COMPILE",
];

/// Variables that point git at another repository. Set inside git hooks, they would redirect
/// every git command west runs on the workspace, so zem drops them there (`zem west`, installs).
/// `zem run`, `zem shell` and activation keep them: a hook may run tools through zem.
pub const GIT_REPOSITORY_VARS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
];

pub fn is_denied(key: &OsStr) -> bool {
    let Some(key) = key.to_str() else {
        return false;
    };
    let upper = key.to_ascii_uppercase();
    DENY_EXACT
        .iter()
        .copied()
        .chain(vendor::env_vars())
        .any(|v| v == upper)
        || DENY_PREFIXES
            .iter()
            .copied()
            .chain(vendor::env_prefixes())
            .any(|p| upper.starts_with(p))
}

/// PATH entries that belong to a vendor SDK (ESP-IDF, ...), another Zephyr SDK, or a foreign
/// virtualenv/conda env.
pub fn is_polluting_path_entry(entry: &Path, foreign_prefixes: &[PathBuf]) -> bool {
    if foreign_prefixes
        .iter()
        .any(|prefix| entry.starts_with(prefix))
    {
        return true;
    }
    entry.components().any(|c| match c {
        Component::Normal(name) => {
            let name = name.to_string_lossy().to_ascii_lowercase();
            name.starts_with(crate::home::SDK_DIR_PREFIX) || vendor::is_vendor_path_component(&name)
        }
        _ => false,
    })
}

/// The `bin`/`Scripts` directory of some other virtualenv or conda environment, recognised by
/// the marker files next to it rather than by name.
pub fn is_python_env_bin(entry: &Path) -> bool {
    entry
        .parent()
        .is_some_and(|env| env.join("pyvenv.cfg").is_file() || env.join("conda-meta").is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_python_environments_by_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let venv = tmp.path().join("venv");
        let conda = tmp.path().join("anaconda3");
        std::fs::create_dir_all(venv.join("bin")).unwrap();
        std::fs::write(venv.join("pyvenv.cfg"), "").unwrap();
        std::fs::create_dir_all(conda.join("conda-meta")).unwrap();
        assert!(is_python_env_bin(&venv.join("bin")));
        assert!(is_python_env_bin(&conda.join("bin")));
        assert!(!is_python_env_bin(tmp.path()));
    }

    #[test]
    fn denies_known_variables() {
        for key in [
            "IDF_PATH",
            "IDF_TOOLS_PATH",
            "ZEPHYR_BASE",
            "VIRTUAL_ENV",
            "CONDA_PREFIX",
            "WEST_CONFIG_LOCAL",
            "UV_INDEX_URL",
        ] {
            assert!(is_denied(OsStr::new(key)), "{key}");
        }
        for key in ["HOME", "PATH", "HTTPS_PROXY", "ZEM_HOME", "IDFX"] {
            assert!(!is_denied(OsStr::new(key)), "{key}");
        }
    }

    #[test]
    fn detects_polluting_paths() {
        let none: &[PathBuf] = &[];
        assert!(is_polluting_path_entry(
            Path::new("/u/.espressif/tools/bin"),
            none
        ));
        assert!(is_polluting_path_entry(
            Path::new("/opt/esp-idf-v5.3/tools"),
            none
        ));
        assert!(is_polluting_path_entry(
            Path::new("/u/zephyr-sdk-0.17.0/arm/bin"),
            none
        ));
        assert!(is_polluting_path_entry(
            Path::new("/venv/bin"),
            &[PathBuf::from("/venv")]
        ));
        assert!(!is_polluting_path_entry(Path::new("/usr/local/bin"), none));
        assert!(!is_polluting_path_entry(
            Path::new("/u/.zem/venvs/py3.12-x/bin"),
            none
        ));
    }
}
