use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use crate::platform;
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
/// every git command west runs on the workspace, so zem drops them there (sync, `zem west`).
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

/// Variables west's flash and debug runners read for their own settings. Only the user sets
/// them, so strict mode keeps them like `[env].passthrough` would.
const RUNNER_ENV_VARS: &[&str] = &["ESPTOOL_PORT", "PYOCD_DAPARG", "BMP_GDB_SERIAL", "T32_DIR"];

/// What git needs to reach private repositories (SSH agents and commands, credential helpers
/// and prompts, git configuration from the environment). Kept in strict mode on every OS.
const GIT_AUTH_ENV_VARS: &[&str] = &[
    "SSH_AUTH_SOCK",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "GIT_SSH_VARIANT",
    "GIT_ASKPASS",
    "SSH_ASKPASS",
    "SSH_ASKPASS_REQUIRE",
    "GIT_TERMINAL_PROMPT",
    "GCM_*",
    "GIT_CONFIG_*",
    "GIT_SSL_CAINFO",
    "GIT_SSL_CAPATH",
];

/// Kept in `[env].isolation = "strict"` mode (besides PATH and `[env].passthrough`).
/// A trailing `*` in the platform table matches a prefix.
pub fn is_strict_allowed(key: &OsStr) -> bool {
    let Some(key) = key.to_str() else {
        return false;
    };
    platform::strict_env_allowlist()
        .iter()
        .chain(RUNNER_ENV_VARS)
        .chain(GIT_AUTH_ENV_VARS)
        .any(|entry| match entry.strip_suffix('*') {
            Some(prefix) => key
                .get(..prefix.len())
                .is_some_and(|head| platform::env_key_eq(OsStr::new(head), OsStr::new(prefix))),
            None => platform::env_key_eq(OsStr::new(key), OsStr::new(entry)),
        })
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
    fn strict_keeps_git_authentication() {
        for key in [
            "SSH_AUTH_SOCK",
            "GIT_SSH_COMMAND",
            "GIT_ASKPASS",
            "GCM_INTERACTIVE",
            "GIT_CONFIG_GLOBAL",
            "GIT_CONFIG_KEY_0",
        ] {
            assert!(is_strict_allowed(OsStr::new(key)), "{key}");
        }
        assert!(!is_strict_allowed(OsStr::new("GIT_DIR")));
        // Repository variables are dropped only where west runs git (see GIT_REPOSITORY_VARS).
        assert!(!is_denied(OsStr::new("GIT_DIR")) && !is_denied(OsStr::new("GIT_SSH_COMMAND")));
    }

    #[test]
    fn strict_keeps_runner_settings() {
        assert!(is_strict_allowed(OsStr::new("PYOCD_DAPARG")));
        assert!(is_strict_allowed(OsStr::new("ESPTOOL_PORT")));
        assert!(!is_strict_allowed(OsStr::new("PICO_SDK_PATH")));
    }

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
    fn strict_allowlist_matches_exact_names_and_prefixes() {
        assert!(is_strict_allowed(OsStr::new(
            platform::strict_env_allowlist()[0]
        )));
        assert!(!is_strict_allowed(OsStr::new("EDITOR")));
        assert!(!is_strict_allowed(OsStr::new("IDF_PATH")));
        for prefix in platform::strict_env_allowlist()
            .iter()
            .filter_map(|e| e.strip_suffix('*'))
        {
            assert!(is_strict_allowed(OsStr::new(&format!("{prefix}ALL"))));
            assert!(!is_strict_allowed(OsStr::new(&prefix[..prefix.len() - 1])));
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
