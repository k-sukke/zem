//! A sparse, shallow checkout of a Zephyr revision with only its board and SoC metadata, so
//! `zem init` can resolve a board (and learn its modules) before any workspace exists.

use std::path::PathBuf;

use super::{FileLock, StagedDir, lock};
use crate::config::{RevisionKind, classify_revision};
use crate::env::EnvBuilder;
use crate::error::{Result, ZemError};
use crate::home::ZemHome;
use crate::home::keys::{normalize_git_url, sha256_hex};
use crate::process::Runner;

/// What `board_yml::resolve` reads: board.yml, twister metadata, soc.yml, and Zephyr's own
/// west.yml (the modules a release has).
const PATTERNS: &[&str] = &[
    "/west.yml",
    "/boards/**/*.yml",
    "/boards/**/*.yaml",
    "/soc/**/*.yml",
    "/soc/**/*.yaml",
];

/// Marks a complete index; written last. Holds the URL and revision, for `zem cache list`.
pub const COMPLETE: &str = ".zem-index-complete";

pub fn dir(home: &ZemHome, url: &str, revision: &str) -> PathBuf {
    let digest = sha256_hex(
        format!(
            "zem-zephyr-index-v1\0{}\0{}",
            normalize_git_url(url),
            revision.trim()
        )
        .as_bytes(),
    );
    home.zephyr_index_dir().join(&digest[..16])
}

/// The index for `revision` (a branch, tag or commit) of Zephyr at `url`, fetched on first use,
/// with the lock that keeps `zem cache gc` (and another init) away while the caller reads it.
pub fn ensure(
    home: &ZemHome,
    env: &EnvBuilder,
    runner: &Runner,
    url: &str,
    revision: &str,
) -> Result<(PathBuf, FileLock)> {
    let dest = dir(home, url, revision);
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let held = lock(home, &format!("zephyr-index-{name}"))?;
    // A branch moves, so its index is fetched again; tags and commits are reused.
    let fixed = !matches!(classify_revision(revision), RevisionKind::Branch);
    if fixed && dest.join(COMPLETE).is_file() {
        return Ok((dest, held));
    }
    let staged = StagedDir::new_in(&home.zephyr_index_dir())?;
    let repo = staged.path().join("zephyr");
    let git = |args: &[&str]| -> Result<()> {
        let mut cmd = env.command("git");
        cmd.arg("-C").arg(&repo).args(args);
        runner.run(&mut cmd)
    };
    std::fs::create_dir_all(&repo).map_err(ZemError::io(&repo))?;
    git(&["init", "-q"])?;
    git(&["remote", "add", "origin", url])?;
    git(&[
        "fetch",
        "-q",
        "--depth",
        "1",
        "--filter=blob:none",
        "origin",
        revision.trim(),
    ])?;
    let mut sparse = vec!["sparse-checkout", "set", "--no-cone"];
    sparse.extend(PATTERNS);
    git(&sparse)?;
    git(&["checkout", "-q", "--detach", "FETCH_HEAD"])?;
    std::fs::write(
        repo.join(COMPLETE),
        format!("{} {}\n", url.trim(), revision.trim()),
    )
    .map_err(ZemError::io(&repo))?;
    if dest.exists() {
        crate::store::gc::discard(home, &dest)?;
    }
    std::fs::rename(&repo, &dest).map_err(ZemError::io(&dest))?;
    Ok((dest, held))
}
