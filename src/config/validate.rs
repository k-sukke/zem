use super::ZemConfig;
use crate::board::BoardId;
use crate::error::{Result, ZemError};

const MIN_ZEPHYR_MAJOR: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RevisionKind {
    Release {
        major: u32,
        minor: u32,
        patch: u32,
        prerelease: Option<String>,
    },
    Commit,
    /// Anything else; treated as a moving branch name.
    Branch,
}

impl RevisionKind {
    pub fn is_immutable(&self) -> bool {
        !matches!(self, RevisionKind::Branch)
    }
}

pub fn classify_revision(rev: &str) -> RevisionKind {
    let rev = rev.trim();
    if rev.len() == 40 && rev.chars().all(|c| c.is_ascii_hexdigit()) {
        return RevisionKind::Commit;
    }
    let body = rev.strip_prefix('v').unwrap_or(rev);
    let (version, prerelease) = match body.split_once('-') {
        Some((v, pre)) => (v, Some(pre.to_string())),
        None => (body, None),
    };
    let parts: Vec<_> = version.split('.').collect();
    if !(2..=3).contains(&parts.len()) {
        return RevisionKind::Branch;
    }
    let nums: Option<Vec<u32>> = parts.iter().map(|p| p.parse().ok()).collect();
    match nums.as_deref() {
        Some([major, minor]) => RevisionKind::Release {
            major: *major,
            minor: *minor,
            patch: 0,
            prerelease,
        },
        Some([major, minor, patch]) => RevisionKind::Release {
            major: *major,
            minor: *minor,
            patch: *patch,
            prerelease,
        },
        _ => RevisionKind::Branch,
    }
}

/// The oldest Zephyr release zem supports (HWMv2 board metadata).
pub fn check_zephyr_revision(rev: &str) -> std::result::Result<(), String> {
    match classify_revision(rev) {
        RevisionKind::Release { major, .. } if major < MIN_ZEPHYR_MAJOR => Err(format!(
            "Zephyr `{rev}` is not supported; zem requires Zephyr v{MIN_ZEPHYR_MAJOR}.0 or later"
        )),
        _ => Ok(()),
    }
}

/// Checks that need nothing but zem.toml.
pub fn validate(cfg: &ZemConfig) -> Result<()> {
    let mut problems = Vec::new();

    let boards = &cfg.target.boards;
    if boards.is_empty() {
        problems.push("[target].boards is empty; list at least one board".to_string());
    }
    // Several boards are accepted by the format but not provisioned yet.
    if boards.len() > 1 {
        problems.push("[target].boards: more than one board is not supported yet".to_string());
    }
    let mut seen = std::collections::BTreeSet::new();
    for board in boards {
        if !seen.insert(board.trim()) {
            problems.push(format!(
                "[target].boards lists `{}` more than once",
                board.trim()
            ));
        }
    }
    for toolchain in &cfg.sdk.toolchains {
        if !is_module_name(toolchain) {
            problems.push(format!(
                "[sdk].toolchains entry `{toolchain}` is not a valid toolchain name"
            ));
        }
    }

    if !is_python_version(&cfg.python.version) {
        problems.push(format!(
            "[python].version `{}` must look like `3.12`",
            cfg.python.version
        ));
    }

    for key in cfg.env.passthrough.iter().chain(cfg.env.set.keys()) {
        if !crate::env::shell::is_portable_name(key) {
            problems.push(format!(
                "[env] variable name {key:?} is invalid (use letters, digits and `_`, not starting with a digit)"
            ));
        }
    }

    if !problems.is_empty() {
        return Err(ZemError::ConfigInvalid { problems });
    }

    // Only the form of the names: the boards themselves are looked up in the Zephyr tree by sync.
    for board in &cfg.target.boards {
        BoardId::parse(board)?;
    }
    Ok(())
}

fn is_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn is_module_name(s: &str) -> bool {
    is_name(s) && s.starts_with(|c: char| c.is_ascii_alphanumeric())
}

fn is_python_version(s: &str) -> bool {
    let parts: Vec<_> = s.split('.').collect();
    (2..=3).contains(&parts.len())
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::config::parse;

    fn config(board: &str) -> ZemConfig {
        let text = format!("[target]\nboards = [\"{board}\"]\n");
        parse(Path::new("zem.toml"), &text).unwrap()
    }

    #[test]
    fn classifies_revisions() {
        assert_eq!(
            classify_revision("v4.2.0"),
            RevisionKind::Release {
                major: 4,
                minor: 2,
                patch: 0,
                prerelease: None
            }
        );
        assert_eq!(
            classify_revision("v4.3.0-rc1"),
            RevisionKind::Release {
                major: 4,
                minor: 3,
                patch: 0,
                prerelease: Some("rc1".into())
            }
        );
        assert_eq!(classify_revision(&"a".repeat(40)), RevisionKind::Commit);
        assert_eq!(classify_revision("main"), RevisionKind::Branch);
        assert_eq!(classify_revision("v4-branch"), RevisionKind::Branch);
    }

    #[test]
    fn rejects_env_names_shells_cannot_set() {
        let mut cfg = config("esp32c3_devkitm");
        cfg.env.set.insert("X\necho INJECTED".into(), "1".into());
        cfg.env.passthrough.push("A;B".into());
        cfg.env.passthrough.push("MY_TOKEN".into());
        match validate(&cfg) {
            Err(ZemError::ConfigInvalid { problems }) => {
                assert_eq!(problems.len(), 2, "{problems:?}");
                assert!(problems[0].contains(r#""A;B""#), "{problems:?}");
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn zephyr_v4_or_later() {
        assert!(check_zephyr_revision("v4.2.0").is_ok());
        assert!(check_zephyr_revision("main").is_ok());
        let err = check_zephyr_revision("v3.7.0").unwrap_err();
        assert!(err.contains("v4.0 or later"), "{err}");
    }

    #[test]
    fn checks_only_the_form_of_the_board_name() {
        // Any well-formed name passes; sync looks it up in the tree.
        assert!(validate(&config("nrf52840dk/nrf52840")).is_ok());
        assert!(validate(&config("my board")).is_err());
    }

    fn with_boards(boards: &[&str]) -> ZemConfig {
        let mut cfg = config("esp32c3_devkitm");
        cfg.target.boards = boards.iter().map(|b| b.to_string()).collect();
        cfg
    }

    #[test]
    fn boards_must_be_one_distinct_list() {
        let problem = |boards: &[&str]| match validate(&with_boards(boards)).unwrap_err() {
            ZemError::ConfigInvalid { problems } => problems.join("\n"),
            other => panic!("unexpected: {other:?}"),
        };
        assert!(problem(&[]).contains("is empty"));
        assert!(problem(&["a", "b"]).contains("not supported yet"));
        assert!(problem(&["a", " a "]).contains("more than once"));
        assert!(validate(&with_boards(&[""])).is_err());
        assert!(validate(&with_boards(&["a"])).is_ok());
    }

    #[test]
    fn collects_multiple_problems() {
        let mut cfg = config("esp32c3_devkitm");
        cfg.sdk.toolchains.push("bad name".into());
        cfg.python.version = "three".into();
        match validate(&cfg).unwrap_err() {
            ZemError::ConfigInvalid { problems } => assert_eq!(problems.len(), 2),
            other => panic!("unexpected: {other:?}"),
        }
    }
}
