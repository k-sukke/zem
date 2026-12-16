//! The Zephyr version a folder uses: `.zephyr-version`, `ZEM_ZEPHYR_VERSION` and the global
//! default in `ZEM_HOME/version` (see docs/version-mode-design.md §3, §4).

pub mod blobs;
pub mod boards;
pub mod env;
pub mod tags;

use std::cmp::Ordering;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::error::{Result, ZemError};
use crate::fsutil;
use crate::home::ZemHome;
use crate::platform;

/// The file a project pins its Zephyr version in. Not zem-specific on purpose: other tools may
/// read it too.
pub const VERSION_FILE: &str = ".zephyr-version";
pub const VERSION_ENV: &str = "ZEM_ZEPHYR_VERSION";
/// zem 0.5 project files, no longer read.
pub const LEGACY_FILES: &[&str] = &["zem.toml", "zem.lock"];
pub const MIN_ZEPHYR_MAJOR: u32 = 4;

/// A Zephyr release tag: `vX.Y.Z` or `vX.Y.Z-rcN`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Release {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    pub rc: Option<u32>,
}

impl Release {
    /// Only the exact spelling Zephyr tags with: `parse(s).to_string() == s`.
    pub fn parse(s: &str) -> Option<Self> {
        let rest = s.strip_prefix('v')?;
        let (numbers, rc) = match rest.split_once("-rc") {
            Some((numbers, rc)) => (numbers, Some(number(rc)?)),
            None => (rest, None),
        };
        let mut parts = numbers.split('.');
        let release = Release {
            major: number(parts.next()?)?,
            minor: number(parts.next()?)?,
            patch: number(parts.next()?)?,
            rc,
        };
        (parts.next().is_none() && release.to_string() == s).then_some(release)
    }

    pub fn is_stable(&self) -> bool {
        self.rc.is_none()
    }

    pub fn is_supported(&self) -> bool {
        self.major >= MIN_ZEPHYR_MAJOR
    }
}

fn number(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

impl fmt::Display for Release {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "v{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(rc) = self.rc {
            write!(f, "-rc{rc}")?;
        }
        Ok(())
    }
}

impl Ord for Release {
    /// Release candidates come before the release.
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.rc, other.rc) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => a.cmp(&b),
            })
    }
}

impl PartialOrd for Release {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// What `.zephyr-version` may hold: a release tag or a full commit SHA, never a branch.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ZephyrVersion {
    Release(Release),
    /// 40 lowercase hex digits.
    Commit(String),
}

impl ZephyrVersion {
    pub fn parse(s: &str) -> Option<Self> {
        if let Some(release) = Release::parse(s) {
            return Some(ZephyrVersion::Release(release));
        }
        is_full_sha(s).then(|| ZephyrVersion::Commit(s.to_ascii_lowercase()))
    }

    /// Parses a value from `origin` (a file or a variable), refusing old releases.
    pub fn parse_from(value: &str, origin: &str) -> Result<Self> {
        let version = ZephyrVersion::parse(value).ok_or_else(|| ZemError::VersionInvalid {
            origin: origin.to_string(),
            value: value.to_string(),
        })?;
        version.ensure_supported()?;
        Ok(version)
    }

    pub fn ensure_supported(&self) -> Result<()> {
        match self {
            ZephyrVersion::Release(r) if !r.is_supported() => Err(ZemError::VersionTooOld {
                version: r.to_string(),
            }),
            _ => Ok(()),
        }
    }

    pub fn release(&self) -> Option<&Release> {
        match self {
            ZephyrVersion::Release(r) => Some(r),
            ZephyrVersion::Commit(_) => None,
        }
    }
}

pub fn is_full_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

impl fmt::Display for ZephyrVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ZephyrVersion::Release(r) => r.fmt(f),
            ZephyrVersion::Commit(sha) => f.write_str(sha),
        }
    }
}

impl ZephyrVersion {
    /// For listing: releases newest first, then commits. Deliberately not `Ord`, whose
    /// `max()` would then be the oldest release.
    pub fn cmp_newest_first(&self, other: &Self) -> Ordering {
        match (self, other) {
            (ZephyrVersion::Release(a), ZephyrVersion::Release(b)) => b.cmp(a),
            (ZephyrVersion::Release(_), ZephyrVersion::Commit(_)) => Ordering::Less,
            (ZephyrVersion::Commit(_), ZephyrVersion::Release(_)) => Ordering::Greater,
            (ZephyrVersion::Commit(a), ZephyrVersion::Commit(b)) => a.cmp(b),
        }
    }
}

/// The contents of a version file: one line, surrounding whitespace and blank lines ignored.
/// A UTF-8 byte order mark (Notepad, PowerShell 5.1's `-Encoding utf8`) is ignored too.
pub fn parse_file(path: &Path, text: &str) -> Result<ZephyrVersion> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let invalid = |message: String| ZemError::VersionFileInvalid {
        path: path.to_path_buf(),
        message,
    };
    match lines.as_slice() {
        [] => Err(invalid("the file is empty".to_string())),
        [line] => ZephyrVersion::parse_from(line, &path.display().to_string()),
        _ => Err(invalid(format!(
            "expected one line, found {} (comments are not allowed)",
            lines.len()
        ))),
    }
}

/// Reads and parses a version file; `None` when there is none.
pub fn read_file(path: &Path) -> Result<Option<ZephyrVersion>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(ZemError::io(path)(e)),
    };
    match String::from_utf8(bytes) {
        Ok(text) => parse_file(path, &text).map(Some),
        // PowerShell 5.1's `echo v4.2.0 > .zephyr-version` writes UTF-16.
        Err(_) => Err(ZemError::VersionFileInvalid {
            path: path.to_path_buf(),
            message: "the file is not UTF-8 text (save it as UTF-8, or run `zem use`)".to_string(),
        }),
    }
}

/// Writes `<version>\n`, the only form zem writes.
pub fn write_file(path: &Path, version: &ZephyrVersion) -> Result<()> {
    if let Some(parent) = path.parent() {
        fsutil::create_dir_all(parent)?;
    }
    fsutil::atomic_write(path, format!("{version}\n").as_bytes())
}

/// The first directory, walking up from the start, that pins a version or is a zem 0.5
/// project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// `dir` has `.zephyr-version` and no legacy file.
    Version {
        dir: PathBuf,
    },
    /// `dir` has `file` (zem.toml or zem.lock), with or without `.zephyr-version`.
    Legacy {
        dir: PathBuf,
        file: PathBuf,
    },
    None,
}

/// Walks up from `start`, never past the home directory (like the zem 0.5 project search).
/// `.zephyr-version` in the home directory itself is an error.
pub fn find(start: &Path) -> Result<Found> {
    let start = platform::canonicalize(start).map_err(ZemError::io(start))?;
    let home = platform::home_dir().map(|h| platform::canonicalize_lenient(&h));

    for dir in start.ancestors() {
        if home.as_deref() == Some(dir) {
            if dir.join(VERSION_FILE).is_file() {
                return Err(ZemError::VersionFileInHome {
                    path: dir.join(VERSION_FILE),
                });
            }
            return Ok(Found::None);
        }
        if let Some(file) = legacy_file(dir) {
            return Ok(Found::Legacy {
                dir: dir.to_path_buf(),
                file,
            });
        }
        if dir.join(VERSION_FILE).is_file() {
            return Ok(Found::Version {
                dir: dir.to_path_buf(),
            });
        }
    }
    Ok(Found::None)
}

pub fn legacy_file(dir: &Path) -> Option<PathBuf> {
    LEGACY_FILES
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

/// Where the version came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Env,
    File(PathBuf),
    Global(PathBuf),
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::Env => f.write_str(VERSION_ENV),
            Source::File(path) | Source::Global(path) => write!(f, "{}", path.display()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub version: ZephyrVersion,
    pub source: Source,
    /// The directory of `.zephyr-version` if there is one, else the start directory.
    pub root: PathBuf,
}

impl Resolved {
    /// The root when it is a project (has `.zephyr-version`), so its `boards/` count. A folder
    /// on the global default may be anything, a clone of Zephyr included.
    pub fn project_root(&self) -> Option<&Path> {
        self.root
            .join(VERSION_FILE)
            .is_file()
            .then_some(self.root.as_path())
    }
}

/// `ZEM_ZEPHYR_VERSION` when set and not empty.
pub fn env_value() -> Option<String> {
    std::env::var(VERSION_ENV)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// The version used in `start`: `ZEM_ZEPHYR_VERSION`, else the nearest `.zephyr-version`,
/// else the global default. `None` when none is set.
pub fn resolve(start: &Path, home: &ZemHome) -> Result<Option<Resolved>> {
    resolve_with(start, home, env_value())
}

fn resolve_with(start: &Path, home: &ZemHome, env: Option<String>) -> Result<Option<Resolved>> {
    let found = find(start)?;
    let file_dir = match found {
        Found::Legacy { dir, file } => return Err(ZemError::LegacyProject { root: dir, file }),
        Found::Version { dir } => Some(dir),
        Found::None => None,
    };
    let root = match &file_dir {
        Some(dir) => dir.clone(),
        None => platform::canonicalize(start).map_err(ZemError::io(start))?,
    };

    if let Some(value) = env {
        let version = ZephyrVersion::parse_from(&value, VERSION_ENV)?;
        return Ok(Some(Resolved {
            version,
            source: Source::Env,
            root,
        }));
    }
    if let Some(dir) = file_dir {
        let path = dir.join(VERSION_FILE);
        if let Some(version) = read_file(&path)? {
            return Ok(Some(Resolved {
                version,
                source: Source::File(path),
                root,
            }));
        }
    }
    let global = home.global_version_path();
    Ok(read_file(&global)?.map(|version| Resolved {
        version,
        source: Source::Global(global),
        root,
    }))
}

/// Like [`resolve`], but an unset version is an error.
pub fn require(start: &Path, home: &ZemHome) -> Result<Resolved> {
    resolve(start, home)?.ok_or_else(|| ZemError::VersionNotSet {
        start: start.to_path_buf(),
    })
}

/// A version is installed once its environment is complete (`state.json` says so).
pub fn is_installed(home: &ZemHome, version: &ZephyrVersion) -> bool {
    // A state another zem release wrote still counts: the environment is there.
    match env::VersionDir::new(home, version).read_state() {
        Ok(state) => state.is_some(),
        Err(ZemError::CorruptState { message, .. }) => message.contains("schema"),
        Err(_) => false,
    }
}

/// Installed versions, releases newest first, then commits.
pub fn installed(home: &ZemHome) -> Vec<ZephyrVersion> {
    let Ok(entries) = fs::read_dir(home.versions_dir()) else {
        return Vec::new();
    };
    let mut versions: Vec<ZephyrVersion> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| ZephyrVersion::parse(&e.file_name().to_string_lossy()))
        .filter(|v| is_installed(home, v))
        .collect();
    versions.sort_by(ZephyrVersion::cmp_newest_first);
    versions
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "413b789deb391d3a37d06b463288a5fe765ee57e";

    fn r(s: &str) -> Release {
        Release::parse(s).unwrap()
    }

    #[test]
    fn parses_only_exact_release_tags() {
        assert_eq!(
            r("v4.2.0"),
            Release {
                major: 4,
                minor: 2,
                patch: 0,
                rc: None
            }
        );
        assert_eq!(r("v4.3.0-rc1").rc, Some(1));
        for bad in [
            "4.2.0",
            "v4.2",
            "v4",
            "v4.2.0.1",
            "v04.2.0",
            "v4.2.0-rc",
            "v4.2.0-rc01",
            "v4.2.0-alpha",
            "main",
            "v4.2.x",
            "",
            "v",
        ] {
            assert_eq!(Release::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn release_candidates_sort_before_the_release() {
        let mut v = [
            r("v4.2.0"),
            r("v4.3.0-rc2"),
            r("v4.3.0"),
            r("v4.3.0-rc1"),
            r("v4.10.0"),
        ];
        v.sort();
        let names: Vec<String> = v.iter().map(ToString::to_string).collect();
        assert_eq!(
            names,
            ["v4.2.0", "v4.3.0-rc1", "v4.3.0-rc2", "v4.3.0", "v4.10.0"]
        );
    }

    #[test]
    fn versions_are_tags_or_full_shas() {
        assert!(matches!(
            ZephyrVersion::parse("v4.2.0"),
            Some(ZephyrVersion::Release(_))
        ));
        assert_eq!(
            ZephyrVersion::parse(&SHA.to_ascii_uppercase()),
            Some(ZephyrVersion::Commit(SHA.to_string()))
        );
        assert_eq!(ZephyrVersion::parse(&SHA[..12]), None);
        assert_eq!(ZephyrVersion::parse("main"), None);
    }

    #[test]
    fn old_releases_are_refused() {
        let err = ZephyrVersion::parse_from("v3.7.0", "x").unwrap_err();
        assert!(matches!(err, ZemError::VersionTooOld { .. }), "{err:?}");
    }

    #[test]
    fn version_file_is_one_line() {
        let p = Path::new(".zephyr-version");
        assert_eq!(
            parse_file(p, "  v4.2.0  \n\n").unwrap().to_string(),
            "v4.2.0"
        );
        assert_eq!(parse_file(p, "\nv4.2.0").unwrap().to_string(), "v4.2.0");
        assert!(matches!(
            parse_file(p, "v4.2.0\nv4.1.0\n"),
            Err(ZemError::VersionFileInvalid { .. })
        ));
        assert!(matches!(
            parse_file(p, "v4.2.0 # pinned\n"),
            Err(ZemError::VersionInvalid { .. })
        ));
        assert!(matches!(
            parse_file(p, "# pinned\nv4.2.0\n"),
            Err(ZemError::VersionFileInvalid { .. })
        ));
        assert!(matches!(
            parse_file(p, " \n"),
            Err(ZemError::VersionFileInvalid { .. })
        ));
    }

    #[test]
    fn windows_encodings_of_the_version_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(VERSION_FILE);
        fs::write(&path, "\u{feff}v4.2.0\r\n").unwrap();
        assert_eq!(read_file(&path).unwrap().unwrap().to_string(), "v4.2.0");
        let utf16: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("v4.2.0\r\n".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        fs::write(&path, utf16).unwrap();
        let err = read_file(&path).unwrap_err();
        assert!(err.to_string().contains("not UTF-8"), "{err}");
        assert_eq!(read_file(&tmp.path().join("none")).unwrap(), None);
    }

    #[test]
    fn find_stops_at_the_nearest_version_or_legacy_file() {
        let tmp = tempfile::tempdir().unwrap();
        let root = platform::canonicalize(tmp.path()).unwrap();
        let app = root.join("app");
        let sub = app.join("src");
        fs::create_dir_all(&sub).unwrap();
        assert_eq!(find(&sub).unwrap(), Found::None);

        fs::write(root.join(VERSION_FILE), "v4.1.0\n").unwrap();
        fs::write(app.join(VERSION_FILE), "v4.2.0\n").unwrap();
        assert_eq!(find(&sub).unwrap(), Found::Version { dir: app.clone() });

        fs::write(app.join("zem.toml"), "").unwrap();
        assert_eq!(
            find(&sub).unwrap(),
            Found::Legacy {
                dir: app.clone(),
                file: app.join("zem.toml")
            }
        );
    }

    #[test]
    fn resolve_prefers_env_then_file_then_global() {
        let tmp = tempfile::tempdir().unwrap();
        let base = platform::canonicalize(tmp.path()).unwrap();
        let home = ZemHome::new(base.join("zem-home"));
        let app = base.join("app");
        let sub = app.join("src");
        fs::create_dir_all(&sub).unwrap();

        assert_eq!(resolve_with(&sub, &home, None).unwrap(), None);

        write_file(
            &home.global_version_path(),
            &ZephyrVersion::parse("v4.0.0").unwrap(),
        )
        .unwrap();
        let global = resolve_with(&sub, &home, None).unwrap().unwrap();
        assert_eq!(global.version.to_string(), "v4.0.0");
        assert_eq!(global.source, Source::Global(home.global_version_path()));
        assert_eq!(global.root, sub);

        fs::write(app.join(VERSION_FILE), "v4.2.0\n").unwrap();
        let file = resolve_with(&sub, &home, None).unwrap().unwrap();
        assert_eq!(file.version.to_string(), "v4.2.0");
        assert_eq!(file.source, Source::File(app.join(VERSION_FILE)));
        assert_eq!(file.root, app);

        let env = resolve_with(&sub, &home, Some("v4.1.0".into()))
            .unwrap()
            .unwrap();
        assert_eq!(env.version.to_string(), "v4.1.0");
        assert_eq!(env.source, Source::Env);
        assert_eq!(env.root, app, "the file still decides the root");

        assert!(matches!(
            resolve_with(&sub, &home, Some("main".into())),
            Err(ZemError::VersionInvalid { .. })
        ));

        fs::write(app.join("zem.lock"), "").unwrap();
        assert!(matches!(
            resolve_with(&sub, &home, Some("v4.1.0".into())),
            Err(ZemError::LegacyProject { .. })
        ));
    }

    #[test]
    fn installed_needs_a_complete_state() {
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().to_path_buf());
        let v = ZephyrVersion::parse("v4.2.0").unwrap();
        let dir = home.version_dir("v4.2.0");
        fs::create_dir_all(&dir).unwrap();
        assert!(!is_installed(&home, &v));
        fs::write(dir.join("state.json"), r#"{"complete": false}"#).unwrap();
        assert!(!is_installed(&home, &v));
        fs::write(dir.join("state.json"), r#"{"complete": true}"#).unwrap();
        assert!(is_installed(&home, &v));
        fs::create_dir_all(home.versions_dir().join("not-a-version")).unwrap();
        assert_eq!(installed(&home), vec![v]);
    }
}
