use std::fs;
use std::path::{Path, PathBuf};

use miette::{NamedSource, SourceSpan};

use super::ZemConfig;
use crate::error::{ConfigParseError, Result, ZemError};
use crate::home::keys::sha256_hex;
use crate::platform;

pub const CONFIG_FILE_NAME: &str = "zem.toml";
/// The project's west manifest. Always at the project root, next to zem.toml.
pub const MANIFEST_FILE_NAME: &str = "west.yml";

/// Top-level keys of zem.toml before v0.4, when zem generated west.yml itself.
const OLD_KEYS: &[&str] = &["schema", "project", "zephyr", "modules"];

#[derive(Debug, Clone)]
pub struct LoadedConfig {
    pub root: PathBuf,
    pub path: PathBuf,
    pub config: ZemConfig,
    pub manifest_path: PathBuf,
    /// The project's west.yml as written.
    pub manifest_text: String,
    /// sha256 of west.yml's bytes, as `zem.lock` records it.
    pub manifest_sha256: String,
    /// sha256 of zem.toml and west.yml; compared with `.zem/state.json` to detect stale syncs.
    pub content_hash: String,
}

/// Walk up from `start` looking for zem.toml, never past the home directory: a zem.toml in
/// `~` itself is an error because the project's `.zem/` would collide with the global one.
pub fn find_project_root(start: &Path) -> Result<Option<PathBuf>> {
    let start = platform::canonicalize(start).map_err(ZemError::io(start))?;
    let home = platform::home_dir().map(|h| platform::canonicalize_lenient(&h));

    for dir in start.ancestors() {
        if home.as_deref() == Some(dir) {
            if dir.join(CONFIG_FILE_NAME).is_file() {
                return Err(ZemError::ProjectIsHome(dir.to_path_buf()));
            }
            return Ok(None);
        }
        if dir.join(CONFIG_FILE_NAME).is_file() {
            return Ok(Some(dir.to_path_buf()));
        }
    }
    Ok(None)
}

pub fn load(start: &Path) -> Result<LoadedConfig> {
    let root = find_project_root(start)?.ok_or_else(|| ZemError::ConfigNotFound {
        start: start.to_path_buf(),
    })?;
    let path = root.join(CONFIG_FILE_NAME);
    let text = fs::read_to_string(&path).map_err(ZemError::io(&path))?;
    let config = parse(&path, &text)?;
    let manifest_path = root.join(MANIFEST_FILE_NAME);
    let manifest_text = match fs::read_to_string(&manifest_path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(ZemError::ManifestNotFound(path));
        }
        Err(e) => return Err(ZemError::io(&manifest_path)(e)),
    };
    Ok(LoadedConfig {
        root,
        content_hash: content_hash(&text, &manifest_text),
        manifest_sha256: manifest_sha256(&manifest_text),
        manifest_path,
        manifest_text,
        path,
        config,
    })
}

/// sha256 of west.yml as zem.lock records it: with LF line endings and no BOM, so a checkout
/// with `core.autocrlf` matches a lock written elsewhere.
pub fn manifest_sha256(text: &str) -> String {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    sha256_hex(text.replace("\r\n", "\n").as_bytes())
}

/// The hash `state.json` records for a project's zem.toml and west.yml.
pub fn content_hash(config: &str, manifest: &str) -> String {
    sha256_hex(format!("zem-config-v2\0{config}\0{manifest}").as_bytes())
}

pub fn parse(path: &Path, text: &str) -> Result<ZemConfig> {
    toml::from_str(text).map_err(|e| {
        let old_format = OLD_KEYS
            .iter()
            .any(|k| e.message().contains(&format!("unknown field `{k}`")));
        let old_board = e.message().contains("unknown field `board`");
        let help = if old_format {
            Some(
                "this zem.toml is from zem 0.3 or older; sources now live in the project's \
                 west.yml. Recreate it with `zem init --force` (west.yml is never overwritten)"
                    .to_string(),
            )
        } else if old_board {
            Some(
                "`[target] board = \"x\"` was replaced by a list: `[target] boards = [\"x\"]` \
                 (this applies to the [target] section)"
                    .to_string(),
            )
        } else {
            None
        };
        ZemError::ConfigParse(Box::new(ConfigParseError {
            path: path.to_path_buf(),
            message: e.message().to_string(),
            help,
            span: e.span().map(|r| SourceSpan::from((r.start, r.len()))),
            src: NamedSource::new(path.display().to_string(), text.to_string()),
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = "[target]\nboards = [\"esp32c3_devkitm\"]\n";
    const WEST_YML: &str = "manifest:\n  projects: []\n";

    #[test]
    fn minimal_config_gets_defaults() {
        let cfg = parse(Path::new("zem.toml"), MINIMAL).unwrap();
        assert_eq!(cfg.python.version, "3.12");
        assert_eq!(cfg.python.build_tools, crate::config::BuildTools::Venv);
    }

    #[test]
    fn unknown_keys_are_rejected_with_span() {
        let text = format!("{MINIMAL}\n[python]\nverison = \"3\"\n");
        let err = parse(Path::new("zem.toml"), &text).unwrap_err();
        match err {
            ZemError::ConfigParse(e) => {
                assert!(e.message.contains("verison"), "{}", e.message);
                assert!(e.span.is_some());
                assert!(e.help.is_none());
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn the_old_board_key_points_to_boards() {
        let text = "[target]\nboard = \"esp32c3_devkitm\"\n";
        match parse(Path::new("zem.toml"), text).unwrap_err() {
            ZemError::ConfigParse(e) => {
                assert!(e.help.unwrap().contains("boards = [\"x\"]"));
                assert!(e.span.is_some());
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn old_format_gets_a_hint() {
        let text = format!("schema = 1\n{MINIMAL}");
        match parse(Path::new("zem.toml"), &text).unwrap_err() {
            ZemError::ConfigParse(e) => assert!(e.help.unwrap().contains("zem init --force")),
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn finds_root_from_subdirectory() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join(CONFIG_FILE_NAME), MINIMAL).unwrap();
        fs::write(tmp.path().join(MANIFEST_FILE_NAME), WEST_YML).unwrap();
        let sub = tmp.path().join("src").join("deep");
        fs::create_dir_all(&sub).unwrap();
        let loaded = load(&sub).unwrap();
        assert_eq!(loaded.root, platform::canonicalize(tmp.path()).unwrap());
        assert_eq!(loaded.content_hash.len(), 64);
        assert_eq!(loaded.manifest_text, WEST_YML);
    }

    #[test]
    fn manifest_hash_ignores_line_endings() {
        let unix = "manifest:\n  projects: []\n";
        assert_eq!(
            manifest_sha256(unix),
            manifest_sha256(&unix.replace('\n', "\r\n"))
        );
        assert_eq!(
            manifest_sha256(unix),
            manifest_sha256(&format!("\u{feff}{unix}"))
        );
        assert_ne!(manifest_sha256(unix), manifest_sha256("manifest:\n"));
    }

    #[test]
    fn west_yml_is_required_and_hashed() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join(CONFIG_FILE_NAME), MINIMAL).unwrap();
        assert!(matches!(
            load(tmp.path()),
            Err(ZemError::ManifestNotFound(_))
        ));
        fs::write(tmp.path().join(MANIFEST_FILE_NAME), WEST_YML).unwrap();
        let before = load(tmp.path()).unwrap().content_hash;
        fs::write(
            tmp.path().join(MANIFEST_FILE_NAME),
            format!("{WEST_YML}# x\n"),
        )
        .unwrap();
        assert_ne!(load(tmp.path()).unwrap().content_hash, before);
    }
}
