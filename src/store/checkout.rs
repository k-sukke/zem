//! Project checkouts shared between workspaces, one per URL and commit, under
//! `ZEM_HOME/checkouts/<name>-<url hash>/<commit>/`.
//!
//! A new workspace first gets copies of what the store has, so west fetches only the rest;
//! once frozen, what it fetched is copied into the store. A project directory stays a real
//! directory in its workspace, so west and Zephyr see ordinary paths (a symlinked `zephyr/`
//! breaks both: see docs/checkout-sharing-design.md §3.3), while copies share their disk:
//! APFS clones on macOS (independent files, shared blocks), hard links elsewhere.
//!
//! With hard links, writing a file in place (as vim does for files with several links, or a
//! `>>` from the shell) changes it for every workspace with that commit, while tools that
//! replace files (git checkout, many editors) only break their own copy's link. Zephyr and
//! HALs in `~/.zem` are not meant to be edited; a shared copy that was changed anyway is
//! never copied again (it is replaced from the next workspace with that commit). In `.git`,
//! only `objects/` is hard-linked; the index, HEAD and refs are written per workspace and
//! copied (a clone copies everything anyway).
//!
//! The store holds no state the workspaces depend on: removing a checkout from it leaves the
//! workspaces' copies intact (each file lives as long as one of its links does).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_yaml_ng::Value;

use super::{StagedDir, lock};
use crate::env::EnvBuilder;
use crate::error::{Result, ZemError};
use crate::fsutil;
use crate::home::ZemHome;
use crate::home::keys::checkout_dir_name;
use crate::process::Runner;
use crate::store::workspace::{WorkspaceProject, WorkspaceState};

/// The workspace's projects that are copies of shared checkouts: project path in the
/// workspace → checkout, relative to `checkouts/`. Read by `zem cache`.
pub const CHECKOUTS_FILE: &str = ".zem-checkouts.json";

/// Path of the checkout of `url` at `commit`, relative to `checkouts/`.
pub fn key(url: &str, commit: &str) -> PathBuf {
    let (repo, commit) = checkout_dir_name(url, commit);
    Path::new(&repo).join(commit)
}

/// Lock guarding one checkout while it is created or copied.
pub fn lock_name(key: &Path) -> String {
    format!(
        "checkout-{}",
        key.to_string_lossy().replace(['/', '\\'], "-")
    )
}

/// The workspace's projects that are copies of shared checkouts (path → checkout).
pub fn linked(workspace: &Path) -> BTreeMap<PathBuf, PathBuf> {
    fsutil::read_json::<BTreeMap<PathBuf, PathBuf>>(&workspace.join(CHECKOUTS_FILE))
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn record(workspace: &Path, rel: &Path, key: &Path) -> Result<()> {
    let mut copies = linked(workspace);
    copies.insert(rel.to_path_buf(), key.to_path_buf());
    fsutil::write_json(&workspace.join(CHECKOUTS_FILE), &copies)
}

/// Copy the tree at `src` to `dst` (which must not exist). On macOS the whole tree is cloned
/// in one call (APFS copy-on-write: blocks are shared, files are independent); elsewhere, or
/// if that fails, files are hard-linked by [`link_tree`].
pub fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    if crate::platform::clone_tree(src, dst) {
        return Ok(());
    }
    link_tree(src, dst).map(|_| ())
}

/// Projects that keep a checkout of their own: those whose directory holds another project
/// or lies inside one (one project's copy would contain the other's files), and those with
/// submodules (not checked yet).
fn unshared(projects: &BTreeMap<String, WorkspaceProject>, frozen: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for (name, p) in projects {
        if projects.iter().any(|(other, o)| {
            other != name && (o.rel.starts_with(&p.rel) || p.rel.starts_with(&o.rel))
        }) {
            out.insert(name.clone());
        }
    }
    out.extend(with_submodules(frozen));
    out
}

/// Whether `dir` is a git checkout of `commit`.
fn at_commit(env: &EnvBuilder, runner: &Runner, dir: &Path, commit: &str) -> bool {
    let mut cmd = env.command("git");
    cmd.arg("-C").arg(dir).args(["rev-parse", "HEAD"]);
    runner
        .output(&mut cmd)
        .is_ok_and(|out| out.trim() == commit)
}

/// Whether `rel` (relative to a checkout) is a file each workspace gets a copy of rather than a
/// hard link: git metadata written per workspace (everything in `.git` but the immutable
/// `objects/`), and blobs, which `west blobs fetch` rewrites in place when a hash is wrong.
fn per_workspace(rel: &Path) -> bool {
    if rel.starts_with(BLOBS_DIR) {
        return true;
    }
    let mut parts = rel.components();
    parts.next().is_some_and(|c| c.as_os_str() == ".git")
        && parts.next().is_none_or(|c| c.as_os_str() != "objects")
}

/// Copy the tree at `src` to `dst` (which must not exist) as hard links, except the files each
/// workspace gets its own copy of ([`per_workspace`]). Returns the number of files linked.
pub fn link_tree(src: &Path, dst: &Path) -> Result<usize> {
    let mut linked = 0;
    let mut pending = vec![PathBuf::new()];
    while let Some(rel) = pending.pop() {
        let dir = dst.join(&rel);
        fs::create_dir(&dir).map_err(ZemError::io(&dir))?;
        let from = src.join(&rel);
        for entry in fs::read_dir(&from).map_err(ZemError::io(&from))? {
            let entry = entry.map_err(ZemError::io(&from))?;
            let rel = rel.join(entry.file_name());
            let (s, d) = (src.join(&rel), dst.join(&rel));
            let kind = entry.file_type().map_err(ZemError::io(&s))?;
            if kind.is_dir() {
                pending.push(rel);
            } else if kind.is_symlink() {
                let target = fs::read_link(&s).map_err(ZemError::io(&s))?;
                let to_dir = crate::platform::is_dir_symlink(&kind, &s);
                crate::platform::copy_symlink(&target, &d, to_dir).map_err(ZemError::io(&d))?;
            } else if per_workspace(&rel) {
                fs::copy(&s, &d).map_err(ZemError::io(&d))?;
            } else {
                fs::hard_link(&s, &d).map_err(ZemError::io(&d))?;
                linked += 1;
            }
        }
    }
    Ok(linked)
}

/// Whether `dir` is a checkout of `commit` with no changes to its tracked files, so it can be
/// copied for another workspace. A file edited in place through a hard link shows up here.
fn is_clean_at(env: &EnvBuilder, runner: &Runner, dir: &Path, commit: &str) -> bool {
    if !at_commit(env, runner, dir, commit) {
        return false;
    }
    let mut cmd = env.command("git");
    cmd.arg("-C")
        .arg(dir)
        .args(["status", "--porcelain", "--untracked-files=no"]);
    runner
        .output(&mut cmd)
        .is_ok_and(|out| out.trim().is_empty())
}

/// A staging directory in `parent`. gc may remove an empty repository directory between
/// creating `parent` and the staging directory in it, so that is tried twice.
fn staged_in(parent: &Path) -> Result<StagedDir> {
    StagedDir::new_in(parent).or_else(|_| StagedDir::new_in(parent))
}

enum Shared {
    /// This workspace's checkout became the shared one.
    Stored,
    /// This workspace's checkout was replaced with a copy of the shared one.
    Reused,
}

/// Share one project. `Err` is returned only when the workspace's checkout may have been left
/// damaged; any other failure keeps the workspace's own checkout (`Ok(None)`).
fn share_project(
    home: &ZemHome,
    env: &EnvBuilder,
    runner: &Runner,
    workspace: &Path,
    at: &Path,
    key: &Path,
    commit: &str,
) -> Result<std::result::Result<Shared, String>> {
    let dest = home.checkouts_dir().join(key);
    let _lock = lock(home, &lock_name(key))?;
    if is_clean_at(env, runner, &dest, commit) {
        // Copy the shared checkout, then swap it in with two renames; the workspace's own
        // checkout goes with the staging directory.
        let staged = match staged_in(workspace) {
            Ok(staged) => staged,
            Err(e) => return Ok(Err(e.to_string())),
        };
        let (copy, old) = (staged.path().join("copy"), staged.path().join("old"));
        if let Err(e) = copy_tree(&dest, &copy) {
            return Ok(Err(e.to_string()));
        }
        if let Err(e) = fsutil::rename_retrying(at, &old) {
            return Ok(Err(e.to_string()));
        }
        if let Err(e) = fsutil::rename_retrying(&copy, at) {
            if fsutil::rename_retrying(&old, at).is_err() {
                // Keep the workspace's own checkout rather than drop it with the staging
                // directory; the next sync fetches the project again either way.
                let kept = staged.keep().join("old");
                return Err(ZemError::io(at)(std::io::Error::other(format!(
                    "{e}; its checkout was left at {}",
                    kept.display()
                ))));
            }
            return Ok(Err(e.to_string()));
        }
        return Ok(Ok(Shared::Reused));
    }
    // The first workspace with this commit (or the shared copy was changed): this checkout
    // becomes the shared one. Only the store is touched.
    let parent = dest.parent().unwrap_or(&dest);
    let result = (|| -> Result<()> {
        fsutil::create_dir_all(parent)?;
        let staged = staged_in(parent)?;
        let copy = staged.path().join("checkout");
        copy_tree(at, &copy)?;
        if dest.exists() {
            super::gc::discard(home, &dest)?;
        }
        fsutil::rename_retrying(&copy, &dest).map_err(ZemError::io(&dest))
    })();
    Ok(result.map(|()| Shared::Stored).map_err(|e| e.to_string()))
}

/// A project the manifest names at a commit, before anything is fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub name: String,
    pub url: String,
    pub commit: String,
    /// Where west puts it, relative to the workspace.
    pub rel: PathBuf,
}

/// Before `west update`: give the workspace a copy of every wanted project the store has a
/// clean checkout of, so west finds it cloned at its commit and fetches only the rest.
/// Returns the projects copied, with where they were put. `skip` names projects that must not
/// be shared (submodules). Callers must hold the workspace lock.
pub fn prelink(
    home: &ZemHome,
    env: &EnvBuilder,
    runner: &Runner,
    workspace: &Path,
    wanted: &[Wanted],
    skip: &BTreeSet<String>,
) -> Result<BTreeMap<String, PathBuf>> {
    let mut copied = BTreeMap::new();
    if !crate::platform::shares_checkouts() {
        return Ok(copied);
    }
    // Outer directories first: a project nested in another is then copied into the outer
    // one's copy rather than making the outer one look present.
    let mut wanted: Vec<&Wanted> = wanted.iter().collect();
    wanted.sort_by_key(|p| p.rel.components().count());
    for project in wanted {
        let at = workspace.join(&project.rel);
        if skip.contains(&project.name) || at.exists() || !crate::manifest::is_sha(&project.commit)
        {
            continue;
        }
        let key = key(&project.url, &project.commit);
        let dest = home.checkouts_dir().join(&key);
        let _lock = lock(home, &lock_name(&key))?;
        if !is_clean_at(env, runner, &dest, &project.commit) {
            continue;
        }
        // Copy in a staging directory and rename into place, so an interruption never leaves
        // a half copy where west expects a checkout.
        let result = (|| -> Result<()> {
            let staged = staged_in(workspace)?;
            let copy = staged.path().join("copy");
            copy_tree(&dest, &copy)?;
            if let Some(parent) = at.parent() {
                fsutil::create_dir_all(parent)?;
            }
            fsutil::rename_retrying(&copy, &at).map_err(ZemError::io(&at))
        })();
        match result {
            Ok(()) => {
                runner.note(&format!("{}: copied from {}", project.name, key.display()));
                copied.insert(project.name.clone(), project.rel.clone());
                record(workspace, &project.rel, &key)?;
            }
            Err(e) => runner.note(&format!("{}: fetched instead ({e})", project.name)),
        }
    }
    Ok(copied)
}

/// After `west update`: keep only the copies that are where west put their project. A copy
/// elsewhere (a path zem got wrong, or a project west left inactive) is removed with its
/// record. Returns the names whose copies stand.
pub fn keep_copies_west_uses(
    workspace: &Path,
    copied: &BTreeMap<String, PathBuf>,
    projects: &BTreeMap<String, WorkspaceProject>,
) -> Result<BTreeSet<String>> {
    let mut kept = BTreeSet::new();
    for (name, rel) in copied {
        if projects.get(name).is_some_and(|p| &p.rel == rel) {
            kept.insert(name.clone());
            continue;
        }
        let mut copies = linked(workspace);
        copies.remove(rel);
        fsutil::write_json(&workspace.join(CHECKOUTS_FILE), &copies)?;
        // Leave it if some project lives there or under it after all.
        if !projects.values().any(|p| p.rel.starts_with(rel)) {
            fsutil::remove_dir_all_if_exists(&workspace.join(rel))?;
        }
    }
    Ok(kept)
}

/// Projects with submodules in `manifest`, which are not shared.
pub fn with_submodules(manifest: &str) -> BTreeSet<String> {
    let value: Value = serde_yaml_ng::from_str(manifest).unwrap_or(Value::Null);
    value
        .get("manifest")
        .and_then(|m| m.get("projects"))
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
        .filter(|p| {
            p.get("submodules")
                .is_some_and(|s| !matches!(s, Value::Bool(false) | Value::Null))
        })
        .filter_map(|p| p.get("name").and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// Share the projects of a freshly fetched workspace through the store. Run before the
/// workspace's marker is written, so an interrupted share is redone by the next sync.
/// `copied` names the projects [`prelink`] already copied from the store.
/// Project paths do not change: each stays a real directory in the workspace.
pub fn share(
    home: &ZemHome,
    env: &EnvBuilder,
    runner: &Runner,
    workspace: &Path,
    frozen: &str,
    copied: &BTreeSet<String>,
    state: WorkspaceState,
) -> Result<WorkspaceState> {
    if !crate::platform::shares_checkouts() {
        return Ok(state);
    }
    // Leftovers of an earlier, interrupted share of this workspace.
    for entry in fs::read_dir(workspace).into_iter().flatten().flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(super::STAGING_PREFIX)
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    let keep = unshared(&state.projects, frozen);
    for (name, project) in &state.projects {
        if keep.contains(name) || copied.contains(name) {
            continue;
        }
        let at = workspace.join(&project.rel);
        let key = key(&project.url, &project.commit);
        match share_project(home, env, runner, workspace, &at, &key, &project.commit)? {
            Ok(Shared::Reused) => runner.note(&format!("{name}: copied from {}", key.display())),
            Ok(Shared::Stored) => runner.note(&format!("{name}: stored as {}", key.display())),
            Err(why) => {
                runner.note(&format!("{name}: keeps its own checkout ({why})"));
                continue;
            }
        }
        record(workspace, &project.rel, &key)?;
    }
    Ok(state)
}

/// Where a Zephyr module keeps its blobs, relative to the module (`MODULE_BLOBS_PATH` of
/// Zephyr's `zephyr_module.py`).
pub const BLOBS_DIR: &str = "zephyr/blobs";

/// After `west blobs fetch`: add the blobs of copies of shared checkouts to those
/// checkouts, so the next workspace with the same commit gets them with its copy, and `west
/// blobs fetch` there finds them present. Each entry is a project's path in the workspace and
/// its blobs (module.yml's `blobs:`), relative to the project. Files a checkout has are not
/// replaced; west checks every blob's hash in each workspace, and a failure here is only
/// noted. Returns the files added. Callers must hold the workspace lock.
pub fn share_blobs(
    home: &ZemHome,
    runner: &Runner,
    workspace: &Path,
    projects: &[(&Path, Vec<PathBuf>)],
) -> usize {
    let copies = linked(workspace);
    let mut added = 0;
    for (rel, blobs) in projects {
        let Some(key) = copies.get(*rel) else {
            continue;
        };
        let result = lock(home, &lock_name(key)).and_then(|_lock| {
            // Checked under the lock: gc may have removed the checkout, which must not come
            // back as a bare blobs directory.
            let checkout = home.checkouts_dir().join(key);
            if !checkout.is_dir() {
                return Ok(0);
            }
            add_missing_files(&workspace.join(rel), &checkout, blobs)
        });
        match result {
            Ok(n) => added += n,
            Err(e) => runner.note(&format!("blobs of {} not shared ({e})", rel.display())),
        }
    }
    if added > 0 {
        runner.note(&format!("added {added} blob files to shared checkouts"));
    }
    added
}

/// Copy each of `files` (relative paths) that is in `src` but not in `dst` into `dst`: cloned
/// where the file system can, else copied (never hard-linked, so a blob west rewrites in place
/// stays this workspace's), at a temporary name renamed into place. Returns the files copied.
fn add_missing_files(src: &Path, dst: &Path, files: &[PathBuf]) -> Result<usize> {
    let mut added = 0;
    for rel in files {
        let (s, d) = (src.join(rel), dst.join(rel));
        if !s.is_file() || d.exists() {
            continue;
        }
        let parent = d.parent().unwrap_or(dst);
        fsutil::create_dir_all(parent)?;
        // A unique name that does not exist yet, as clonefile(2) requires.
        let tmp = parent.join(format!(
            "{}{}-{}",
            super::STAGING_PREFIX,
            std::process::id(),
            added
        ));
        let _ = fs::remove_file(&tmp);
        let result = if crate::platform::clone_tree(&s, &tmp) {
            Ok(())
        } else {
            fs::copy(&s, &tmp).map(|_| ())
        }
        .and_then(|()| fs::rename(&tmp, &d));
        if let Err(e) = result {
            let _ = fs::remove_file(&tmp);
            return Err(ZemError::io(&d)(e));
        }
        added += 1;
    }
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(rel: &str) -> WorkspaceProject {
        WorkspaceProject {
            url: format!("https://x/{rel}"),
            commit: "a".repeat(40),
            path: PathBuf::from(rel),
            rel: PathBuf::from(rel),
        }
    }

    #[test]
    fn blobs_are_added_to_the_shared_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().join("zh"));
        let runner = Runner::new(None, false).unwrap();
        let workspace = home.workspaces_dir().join("ws");
        let rel = Path::new("modules/hal");
        let key = key("https://example.com/hal", &"a".repeat(40));
        let blobs = workspace.join(rel).join(BLOBS_DIR);
        fs::create_dir_all(blobs.join("lib/esp32")).unwrap();
        fs::write(blobs.join("lib/esp32/a.a"), "new").unwrap();
        fs::write(blobs.join("b.bin"), "b").unwrap();
        fs::write(blobs.join(".DS_Store"), "junk").unwrap();
        let listed: Vec<PathBuf> = ["lib/esp32/a.a", "b.bin", "missing.bin"]
            .iter()
            .map(|f| Path::new(BLOBS_DIR).join(f))
            .collect();
        let projects = [(rel, listed)];
        let shared = home.checkouts_dir().join(&key).join(BLOBS_DIR);
        fs::create_dir_all(&shared).unwrap();
        fs::write(shared.join("b.bin"), "kept").unwrap();

        // Not a copy of a shared checkout: nothing is added.
        assert_eq!(share_blobs(&home, &runner, &workspace, &projects), 0);
        record(&workspace, rel, &key).unwrap();
        assert_eq!(share_blobs(&home, &runner, &workspace, &projects), 1);
        assert_eq!(
            fs::read_to_string(shared.join("lib/esp32/a.a")).unwrap(),
            "new"
        );
        // An independent file, not a link to the workspace's.
        if let (Some(a), Some(b)) = (
            crate::platform::file_identity(&shared.join("lib/esp32/a.a")),
            crate::platform::file_identity(&blobs.join("lib/esp32/a.a")),
        ) {
            assert_ne!(a, b);
        }
        // Files the checkout has are left alone (west checks hashes in each workspace), and
        // only listed blobs are shared.
        assert_eq!(fs::read_to_string(shared.join("b.bin")).unwrap(), "kept");
        assert!(!shared.join(".DS_Store").exists());
        assert_eq!(share_blobs(&home, &runner, &workspace, &projects), 0);
        let names: Vec<_> = fs::read_dir(shared.join("lib/esp32"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["a.a"]);

        // A checkout gc removed is not brought back as a bare blobs directory.
        fs::remove_dir_all(home.checkouts_dir().join(&key)).unwrap();
        assert_eq!(share_blobs(&home, &runner, &workspace, &projects), 0);
        assert!(!home.checkouts_dir().join(&key).exists());
    }

    #[test]
    fn nested_projects_and_submodules_are_not_shared() {
        let projects: BTreeMap<String, WorkspaceProject> = [
            ("zephyr", "zephyr"),
            ("hal", "modules/hal/espressif"),
            ("outer", "lib"),
            ("inner", "lib/inner"),
            ("subs", "modules/subs"),
            // A shared prefix of characters is not nesting.
            ("libx", "libx"),
        ]
        .into_iter()
        .map(|(n, r)| (n.to_string(), project(r)))
        .collect();
        let frozen = "manifest:\n  projects:\n  - name: subs\n    submodules: true\n  - name: hal\n    submodules: false\n";
        let kept: Vec<_> = unshared(&projects, frozen).into_iter().collect();
        assert_eq!(kept, ["inner", "outer", "subs"]);
    }

    #[test]
    fn keys_are_per_url_and_commit() {
        let a = key(
            "https://github.com/zephyrproject-rtos/zephyr",
            &"a".repeat(40),
        );
        assert_eq!(a.file_name().unwrap(), "a".repeat(40).as_str());
        assert_eq!(
            a,
            key(
                "https://github.com/zephyrproject-rtos/zephyr.git",
                &"a".repeat(40)
            )
        );
        assert_ne!(a, key("https://example.com/zephyr", &"a".repeat(40)));
        assert!(!lock_name(&a).contains('/'));
    }

    fn inode(path: &Path) -> Option<(u64, u64)> {
        crate::platform::file_identity(path)
    }

    /// The one checkout the store holds in these tests.
    fn store_checkout(home: &ZemHome) -> PathBuf {
        let repo = std::fs::read_dir(home.checkouts_dir())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        std::fs::read_dir(repo)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| !p.file_name().unwrap().to_string_lossy().starts_with('.'))
            .unwrap()
    }

    fn store_file(home: &ZemHome) -> PathBuf {
        store_checkout(home).join("f")
    }

    #[test]
    fn link_tree_links_files_and_copies_git_metadata() {
        if !crate::platform::shares_checkouts() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        std::fs::create_dir_all(src.join(".git").join("objects").join("pack")).unwrap();
        std::fs::create_dir_all(src.join("kernel")).unwrap();
        std::fs::write(src.join("kernel").join("sched.c"), "c").unwrap();
        std::fs::write(src.join(".git").join("index"), "i").unwrap();
        std::fs::write(
            src.join(".git").join("objects").join("pack").join("p.pack"),
            "p",
        )
        .unwrap();
        crate::platform::copy_symlink(Path::new("kernel/sched.c"), &src.join("link"), false)
            .unwrap();
        crate::platform::copy_symlink(Path::new("kernel"), &src.join("dirlink"), true).unwrap();
        let dst = tmp.path().join("dst");
        assert_eq!(link_tree(&src, &dst).unwrap(), 2);
        assert_eq!(
            fs::read_to_string(dst.join("dirlink").join("sched.c")).unwrap(),
            "c"
        );
        // Where file identities are known (not on Windows), links share them.
        if inode(&src.join("kernel/sched.c")).is_some() {
            let same = |rel: &str| inode(&src.join(rel)) == inode(&dst.join(rel));
            assert!(same("kernel/sched.c") && same(".git/objects/pack/p.pack"));
            assert!(!same(".git/index"));
        }
        assert_eq!(
            std::fs::read_link(dst.join("link")).unwrap(),
            Path::new("kernel/sched.c")
        );
    }

    #[test]
    fn only_objects_of_git_are_linked() {
        assert!(per_workspace(Path::new(".git/index")));
        assert!(per_workspace(Path::new(".git/refs/heads/main")));
        assert!(!per_workspace(Path::new(".git/objects/pack/p.pack")));
        assert!(!per_workspace(Path::new("kernel/sched.c")));
        assert!(!per_workspace(Path::new("x/.git/index")));
        assert!(per_workspace(Path::new("zephyr/blobs/lib/a.a")));
        assert!(!per_workspace(Path::new("zephyr/module.yml")));
    }

    /// A git repository with one commit, and that commit.
    fn repo(dir: &Path) -> String {
        std::fs::create_dir_all(dir).unwrap();
        git(dir, &["init", "-q"]);
        std::fs::write(dir.join("f"), "x").unwrap();
        git(dir, &["add", "f"]);
        git(dir, &["commit", "-qm", "c"]);
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    /// A workspace with a fresh clone of `url` at `modules/lib`, shared.
    fn share_clone(home: &ZemHome, ws: &str, url: &str, commit: &str) -> PathBuf {
        let workspace = home.workspaces_dir().join(ws);
        std::fs::create_dir_all(workspace.join("modules")).unwrap();
        let at = workspace.join("modules").join("lib");
        git(&workspace, &["clone", "-q", url, at.to_str().unwrap()]);
        let state = WorkspaceState {
            zephyr_base: PathBuf::new(),
            projects: BTreeMap::from([(
                "lib".to_string(),
                WorkspaceProject {
                    url: url.to_string(),
                    commit: commit.to_string(),
                    path: at.clone(),
                    rel: PathBuf::from("modules/lib"),
                },
            )]),
            created: true,
        };
        let env = EnvBuilder::from_current();
        let runner = Runner::new(None, false).unwrap();
        share(home, &env, &runner, &workspace, "", &BTreeSet::new(), state).unwrap();
        at
    }

    #[test]
    fn a_shared_copy_changed_in_place_is_not_copied_again() {
        if !crate::platform::shares_checkouts() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().join("zh"));
        let remote = tmp.path().join("remote");
        let commit = repo(&remote);
        let url = format!("file://{}", remote.display());
        share_clone(&home, "ws-a", &url, &commit);
        // An in-place write through a hard link (or straight into the store) changes it.
        std::fs::write(store_file(&home), "edited").unwrap();
        let b = share_clone(&home, "ws-b", &url, &commit);
        assert_eq!(std::fs::read_to_string(b.join("f")).unwrap(), "x");
        // ws-b's clean checkout replaced the changed shared copy.
        assert_eq!(std::fs::read_to_string(store_file(&home)).unwrap(), "x");
    }

    #[test]
    fn prelink_copies_only_clean_checkouts_at_commits() {
        if !crate::platform::shares_checkouts() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().join("zh"));
        let remote = tmp.path().join("remote");
        let commit = repo(&remote);
        let url = format!("file://{}", remote.display());
        share_clone(&home, "ws-a", &url, &commit);

        let workspace = home.workspaces_dir().join("ws-b");
        std::fs::create_dir_all(&workspace).unwrap();
        let wanted = |name: &str, commit: &str, rel: &str| Wanted {
            name: name.into(),
            url: url.clone(),
            commit: commit.into(),
            rel: PathBuf::from(rel),
        };
        let env = EnvBuilder::from_current();
        let runner = Runner::new(None, false).unwrap();
        let copied = prelink(
            &home,
            &env,
            &runner,
            &workspace,
            &[
                wanted("lib", &commit, "deps/lib"),
                // Not in the store, a branch, and a project with submodules: west fetches.
                wanted("other", &"0".repeat(40), "other"),
                wanted("branch", "main", "branch"),
                wanted("subs", &commit, "subs"),
            ],
            &BTreeSet::from(["subs".to_string()]),
        )
        .unwrap();
        assert_eq!(
            copied,
            BTreeMap::from([("lib".to_string(), PathBuf::from("deps/lib"))])
        );
        let at = workspace.join("deps").join("lib");
        assert_eq!(std::fs::read_to_string(at.join("f")).unwrap(), "x");
        assert_eq!(
            linked(&workspace).get(Path::new("deps/lib")),
            Some(&key(&url, &commit))
        );
        assert!(!workspace.join("other").exists() && !workspace.join("subs").exists());
        assert_eq!(linked(&workspace).len(), 1);
        // A directory that is already there is left to west.
        let again = prelink(
            &home,
            &env,
            &runner,
            &workspace,
            &[wanted("lib", &commit, "deps/lib")],
            &BTreeSet::new(),
        )
        .unwrap();
        assert!(again.is_empty());
    }

    #[test]
    fn prelink_skips_a_changed_shared_copy() {
        if !crate::platform::shares_checkouts() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().join("zh"));
        let remote = tmp.path().join("remote");
        let commit = repo(&remote);
        let url = format!("file://{}", remote.display());
        share_clone(&home, "ws-a", &url, &commit);
        std::fs::write(store_file(&home), "edited").unwrap();
        let workspace = home.workspaces_dir().join("ws-b");
        std::fs::create_dir_all(&workspace).unwrap();
        let env = EnvBuilder::from_current();
        let runner = Runner::new(None, false).unwrap();
        let wanted = [Wanted {
            name: "lib".into(),
            url: url.clone(),
            commit: commit.clone(),
            rel: PathBuf::from("lib"),
        }];
        let copied = prelink(&home, &env, &runner, &workspace, &wanted, &BTreeSet::new()).unwrap();
        assert!(copied.is_empty() && !workspace.join("lib").exists());
    }

    #[test]
    fn copies_west_did_not_use_are_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let workspace = tmp.path();
        for dir in ["imp", "zephyr", "pre/imp"] {
            std::fs::create_dir_all(workspace.join(dir)).unwrap();
        }
        let copied = BTreeMap::from([
            ("zephyr".to_string(), PathBuf::from("zephyr")),
            // zem copied `imp` to `imp`, but west put it under its path-prefix.
            ("imp".to_string(), PathBuf::from("imp")),
            // A project west left inactive.
            ("gone".to_string(), PathBuf::from("gone")),
        ]);
        record(workspace, Path::new("zephyr"), Path::new("zephyr-1/a")).unwrap();
        record(workspace, Path::new("imp"), Path::new("imp-1/a")).unwrap();
        let projects: BTreeMap<String, WorkspaceProject> =
            [("zephyr", "zephyr"), ("imp", "pre/imp")]
                .into_iter()
                .map(|(n, r)| (n.to_string(), project(r)))
                .collect();
        let kept = keep_copies_west_uses(workspace, &copied, &projects).unwrap();
        assert_eq!(kept, BTreeSet::from(["zephyr".to_string()]));
        assert!(!workspace.join("imp").exists() && workspace.join("pre/imp").is_dir());
        assert_eq!(
            linked(workspace).into_keys().collect::<Vec<_>>(),
            [PathBuf::from("zephyr")]
        );
    }

    #[test]
    fn submodule_projects_are_found_in_a_manifest() {
        let manifest = "manifest:\n  projects:\n  - name: a\n    submodules: true\n  - name: b\n    submodules: false\n  - name: c\n    submodules:\n    - path: x\n  - name: d\n";
        let found: Vec<_> = with_submodules(manifest).into_iter().collect();
        assert_eq!(found, ["a", "c"]);
    }

    #[test]
    fn a_failed_link_keeps_the_workspace_checkout() {
        if !crate::platform::shares_checkouts() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().join("zh"));
        let remote = tmp.path().join("remote");
        let commit = repo(&remote);
        let url = format!("file://{}", remote.display());
        // `checkouts/` cannot be created: a file is in the way.
        std::fs::create_dir_all(home.root()).unwrap();
        std::fs::write(home.checkouts_dir(), "").unwrap();
        let at = share_clone(&home, "ws-a", &url, &commit);
        assert!(at.join("f").is_file() && at.join(".git").is_dir());
        assert!(linked(&home.workspaces_dir().join("ws-a")).is_empty());
    }

    #[test]
    fn shares_a_commit_once_and_links_both_workspaces() {
        if !crate::platform::shares_checkouts() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().join("zh"));
        let remote = tmp.path().join("remote");
        let git = |dir: &Path, args: &[&str]| {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        std::fs::create_dir_all(&remote).unwrap();
        git(&remote, &["init", "-q"]);
        std::fs::write(remote.join("f"), "x").unwrap();
        git(&remote, &["add", "f"]);
        git(&remote, &["commit", "-qm", "c"]);
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&remote)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        let commit = String::from_utf8(out.stdout).unwrap().trim().to_string();
        let url = format!("file://{}", remote.display());

        let env = EnvBuilder::from_current();
        let runner = Runner::new(None, false).unwrap();
        let mut stored = Vec::new();
        for ws in ["ws-a", "ws-b"] {
            let workspace = home.workspaces_dir().join(ws);
            std::fs::create_dir_all(workspace.join("modules")).unwrap();
            let at = workspace.join("modules").join("lib");
            git(tmp.path(), &["clone", "-q", &url, at.to_str().unwrap()]);
            let state = WorkspaceState {
                zephyr_base: PathBuf::new(),
                projects: BTreeMap::from([(
                    "lib".to_string(),
                    WorkspaceProject {
                        url: url.clone(),
                        commit: commit.clone(),
                        path: at.clone(),
                        rel: PathBuf::from("modules/lib"),
                    },
                )]),
                created: true,
            };
            let state = share(
                &home,
                &env,
                &runner,
                &workspace,
                "",
                &BTreeSet::new(),
                state,
            )
            .unwrap();
            // A real directory, with files shared with the store.
            assert!(std::fs::symlink_metadata(&at).unwrap().is_dir());
            assert_eq!(state.projects["lib"].path, at);
            assert_eq!(linked(&workspace).len(), 1);
            stored.push(std::fs::read_to_string(at.join("f")).unwrap());
        }
        assert_eq!(stored, ["x", "x"]);
        assert_eq!(std::fs::read_to_string(store_file(&home)).unwrap(), "x");
        // git sees a clean checkout through the links.
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(
                home.workspaces_dir()
                    .join("ws-b")
                    .join("modules")
                    .join("lib"),
            )
            .args(["status", "--porcelain"])
            .output()
            .unwrap();
        assert!(
            out.stdout.is_empty(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
}
