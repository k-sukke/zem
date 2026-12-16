//! Usage accounting and garbage collection under ZEM_HOME (design §9.2).
//!
//! - A Zephyr version is in use while the global default names it, or a project zem knows
//!   (`project-uses.json`) still exists and its `.zephyr-version` names it.
//! - An SDK (and each of its toolchains) is in use while a version that stays uses it.
//! - A project's data (`projects/<name>-<hash>/`) goes once its root no longer exists.
//! - What zem 0.5 kept (shared workspaces, venvs, checkouts, ...), interrupted installs,
//!   staging directories and the trash always go.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::sdk;
use super::uses;
use super::{STAGING_LOCK_FILE, STAGING_PREFIX};
use crate::error::{Result, ZemError};
use crate::fsutil;
use crate::home::{SDK_DIR_PREFIX, ZemHome};
use crate::project::data;
use crate::store::FileLock;
use crate::version::env::{self as version_env, VersionDir, VersionState};
use crate::version::{self, VERSION_ENV, ZephyrVersion};

/// Staging prefix used by older zem versions during SDK extraction.
const LEGACY_EXTRACT_PREFIX: &str = ".zem-extract-";
/// Staging directories younger than this may belong to an install that is still running.
const LEFTOVER_AGE: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Version,
    Sdk,
    Toolchain,
    Project,
    /// What zem 0.5 kept and nothing reads anymore.
    Legacy,
    Leftover,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Version => "version",
            Kind::Sdk => "sdk",
            Kind::Toolchain => "toolchain",
            Kind::Project => "project",
            Kind::Legacy => "zem 0.5",
            Kind::Leftover => "leftover",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Store {
    pub kind: Kind,
    pub name: String,
    pub path: PathBuf,
    /// For an SDK, the size without its toolchains (they are listed separately).
    pub size: u64,
    /// Who keeps it: project roots, the global default file, ...
    pub users: Vec<String>,
    /// For a version: its HALs and toolchains.
    pub detail: Option<String>,
    /// Lock guarding writes to this store, if any.
    lock: Option<String>,
}

impl Store {
    pub fn in_use(&self) -> bool {
        !self.users.is_empty()
    }
}

#[derive(Debug, Default)]
pub struct Usage {
    pub stores: Vec<Store>,
    /// Shared directories gc never touches (uv, uv-managed Python, caches).
    pub shared: Vec<(String, u64)>,
    /// Project roots zem knows that still exist.
    pub projects: Vec<String>,
    /// Recorded project roots that no longer exist.
    pub stale: Vec<String>,
}

impl Usage {
    pub fn total(&self) -> u64 {
        self.stores.iter().map(|s| s.size).sum::<u64>()
            + self.shared.iter().map(|(_, size)| size).sum::<u64>()
    }
}

fn subdirs(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut dirs: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    dirs.sort();
    dirs
}

fn is_old(path: &Path) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age >= LEFTOVER_AGE)
}

fn leftover(kind: Kind, name: String, path: PathBuf, lock: Option<String>) -> Store {
    let size = if path.is_dir() {
        fsutil::dir_size(&path)
    } else {
        fs::metadata(&path).map(|m| m.len()).unwrap_or(0)
    };
    Store {
        kind,
        size,
        name,
        path,
        users: Vec::new(),
        detail: None,
        lock,
    }
}

/// Staging directories of `dir` that an interrupted run left behind. Only the old ones are
/// reported; collect still skips any whose lock another process holds.
fn staging_leftovers(dir: &Path, label: &str) -> Vec<Store> {
    subdirs(dir)
        .into_iter()
        .filter(|(name, path)| name.starts_with(STAGING_PREFIX) && is_old(path))
        .map(|(name, path)| leftover(Kind::Leftover, format!("{label}/{name}"), path, None))
        .collect()
}

/// Where each installed version is used.
struct Versions {
    /// Complete installs, with who uses them.
    complete: Vec<(VersionDir, VersionState, Vec<String>)>,
    /// Installs whose state another zem release wrote: kept, their SDK unknown.
    unreadable: Vec<VersionDir>,
    /// Interrupted installs.
    incomplete: Vec<VersionDir>,
}

/// The project roots that use each version, from the record checked against each
/// `.zephyr-version`, plus the global default and `ZEM_ZEPHYR_VERSION` of this shell.
fn version_users(home: &ZemHome, recorded: &uses::ProjectUses) -> BTreeMap<String, Vec<String>> {
    let mut users: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let global = home.global_version_path();
    if let Ok(Some(v)) = version::read_file(&global) {
        users
            .entry(v.to_string())
            .or_default()
            .push(format!("global default ({})", global.display()));
    }
    if let Some(value) = version::env_value()
        && let Some(v) = ZephyrVersion::parse(&value)
    {
        users
            .entry(v.to_string())
            .or_default()
            .push(format!("{VERSION_ENV} in this shell"));
    }
    for root in recorded.projects.keys() {
        let file = Path::new(root).join(version::VERSION_FILE);
        if let Ok(Some(v)) = version::read_file(&file) {
            users.entry(v.to_string()).or_default().push(root.clone());
        }
    }
    users
}

fn versions(home: &ZemHome, recorded: &uses::ProjectUses) -> Versions {
    let users = version_users(home, recorded);
    let mut out = Versions {
        complete: Vec::new(),
        unreadable: Vec::new(),
        incomplete: Vec::new(),
    };
    for (name, _) in subdirs(&home.versions_dir()) {
        let Some(v) = ZephyrVersion::parse(&name) else {
            continue;
        };
        let vdir = VersionDir::new(home, &v);
        match vdir.read_state() {
            Ok(Some(state)) => {
                let users = users.get(&name).cloned().unwrap_or_default();
                out.complete.push((vdir, state, users));
            }
            Ok(None) => out.incomplete.push(vdir),
            Err(ZemError::CorruptState { message, .. }) if message.contains("schema") => {
                out.unreadable.push(vdir)
            }
            Err(_) => out.incomplete.push(vdir),
        }
    }
    out
}

fn scan(home: &ZemHome, recorded: &uses::ProjectUses) -> Vec<Store> {
    let mut stores = Vec::new();
    let versions = versions(home, recorded);

    // SDKs and toolchains of the versions that stay.
    let mut sdk_users: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut toolchain_users: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for (vdir, state, users) in &versions.complete {
        let name = vdir.version.to_string();
        if !users.is_empty() {
            sdk_users
                .entry(state.sdk_version.clone())
                .or_default()
                .push(name.clone());
            for tc in &state.toolchains {
                toolchain_users
                    .entry((state.sdk_version.clone(), tc.clone()))
                    .or_default()
                    .push(name.clone());
            }
        }
        let mut detail = Vec::new();
        if !state.hals.is_empty() {
            detail.push(format!("HAL {}", state.hals.join(", ")));
        }
        if !state.toolchains.is_empty() {
            detail.push(state.toolchains.join(", "));
        }
        stores.push(Store {
            kind: Kind::Version,
            name,
            size: fsutil::dir_size(&vdir.dir),
            users: users.clone(),
            detail: (!detail.is_empty()).then(|| detail.join("; ")),
            lock: Some(version_env::lock_name(&vdir.version)),
            path: vdir.dir.clone(),
        });
    }
    let whole_sdks = !versions.unreadable.is_empty();
    for vdir in versions.unreadable {
        stores.push(Store {
            kind: Kind::Version,
            name: vdir.version.to_string(),
            size: fsutil::dir_size(&vdir.dir),
            users: vec!["installed by another zem release".to_string()],
            detail: None,
            lock: Some(version_env::lock_name(&vdir.version)),
            path: vdir.dir,
        });
    }
    for vdir in versions.incomplete {
        let lock = Some(version_env::lock_name(&vdir.version));
        stores.push(leftover(
            Kind::Leftover,
            format!("versions/{} (interrupted install)", vdir.version),
            vdir.dir,
            lock,
        ));
    }

    stores.extend(staging_leftovers(&home.sdk_dir(), "sdk"));
    stores.extend(staging_leftovers(&home.tools_dir().join("uv"), "uv"));
    for (name, path) in subdirs(&home.sdk_dir()) {
        if name.starts_with(STAGING_PREFIX) {
            continue;
        }
        if name.starts_with(LEGACY_EXTRACT_PREFIX) {
            if is_old(&path) {
                stores.push(leftover(Kind::Leftover, format!("sdk/{name}"), path, None));
            }
            continue;
        }
        let Some(version) = name.strip_prefix(SDK_DIR_PREFIX) else {
            continue;
        };
        let lock = Some(format!("sdk-{version}"));
        // With a version whose state cannot be read, any SDK may be its.
        let kept_anyway = || {
            if whole_sdks {
                vec!["a version installed by another zem release".to_string()]
            } else {
                Vec::new()
            }
        };
        let mut toolchain_size = 0;
        let toolchains = sdk::toolchain_home(&path).unwrap_or_else(|| path.clone());
        for (tc, tc_path) in subdirs(&toolchains) {
            if tc.starts_with(STAGING_PREFIX) || tc.starts_with(LEGACY_EXTRACT_PREFIX) {
                if is_old(&tc_path) {
                    stores.push(leftover(
                        Kind::Leftover,
                        format!("{name}/{tc}"),
                        tc_path,
                        lock.clone(),
                    ));
                }
                continue;
            }
            if !sdk::toolchain_gcc(&path, &tc).is_file() {
                continue;
            }
            let size = fsutil::dir_size(&tc_path);
            toolchain_size += size;
            let mut users = toolchain_users
                .get(&(version.to_string(), tc.clone()))
                .cloned()
                .unwrap_or_default();
            users.extend(kept_anyway());
            stores.push(Store {
                kind: Kind::Toolchain,
                name: format!("{version}/{tc}"),
                path: tc_path,
                size,
                users,
                detail: None,
                lock: lock.clone(),
            });
        }
        let mut users = sdk_users.get(version).cloned().unwrap_or_default();
        users.extend(kept_anyway());
        stores.push(Store {
            kind: Kind::Sdk,
            name: version.to_string(),
            size: fsutil::dir_size(&path).saturating_sub(toolchain_size),
            users,
            detail: None,
            path,
            lock,
        });
    }

    for (name, path) in subdirs(&home.projects_dir()) {
        let root = data::root_of(&path);
        let users = match &root {
            Some(root) if root.is_dir() => vec![root.display().to_string()],
            _ => Vec::new(),
        };
        stores.push(Store {
            kind: Kind::Project,
            size: fsutil::dir_size(&path),
            name: root.map_or(name, |r| r.display().to_string()),
            path,
            users,
            detail: None,
            lock: None,
        });
    }

    for path in home.legacy_paths() {
        if path.exists() {
            let name = path
                .strip_prefix(home.root())
                .unwrap_or(&path)
                .display()
                .to_string();
            stores.push(leftover(Kind::Legacy, name, path, None));
        }
    }
    for (name, path) in subdirs(&home.trash_dir()) {
        stores.push(leftover(
            Kind::Leftover,
            format!("trash/{name}"),
            path,
            None,
        ));
    }
    stores.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
    stores
}

fn shared(home: &ZemHome) -> Vec<(String, u64)> {
    let legacy = home.legacy_paths();
    let mut dirs = vec![
        ("python".to_string(), home.python_dir()),
        ("tools/uv".to_string(), home.tools_dir().join("uv")),
    ];
    dirs.extend(
        subdirs(&home.cache_dir())
            .into_iter()
            .filter(|(_, path)| !legacy.contains(path))
            .map(|(name, path)| (format!("cache/{name}"), path)),
    );
    dirs.into_iter()
        .map(|(name, path)| (name, fsutil::dir_size(&path)))
        .filter(|(_, size)| *size > 0)
        .collect()
}

fn split_projects(recorded: &uses::ProjectUses) -> (Vec<String>, Vec<String>) {
    recorded
        .projects
        .keys()
        .cloned()
        .partition(|root| Path::new(root).is_dir())
}

pub fn usage(home: &ZemHome) -> Result<Usage> {
    let recorded = uses::load(home);
    let (projects, stale) = split_projects(&recorded);
    Ok(Usage {
        stores: scan(home, &recorded),
        shared: shared(home),
        projects,
        stale,
    })
}

#[derive(Debug, Default)]
pub struct GcReport {
    /// Recorded project roots that no longer exist (forgotten).
    pub pruned: Vec<String>,
    pub removed: Vec<Store>,
    /// Unused stores another zem process is currently writing to.
    pub busy: Vec<Store>,
    /// Stores that could not be removed (on Windows, a file another program holds open),
    /// with why. Left for the next gc.
    pub failed: Vec<(Store, String)>,
}

impl GcReport {
    pub fn freed(&self) -> u64 {
        self.removed.iter().map(|s| s.size).sum()
    }
}

/// Locks every version directory that has one free; `false` when one is busy (an install or
/// a `zem board add` may be between fetching an SDK or a toolchain and recording it).
fn lock_versions(home: &ZemHome) -> Result<(Vec<(String, FileLock)>, bool)> {
    let mut guards = Vec::new();
    let mut settled = true;
    for (name, _) in subdirs(&home.versions_dir()) {
        let Some(version) = ZephyrVersion::parse(&name) else {
            continue;
        };
        let name = version_env::lock_name(&version);
        match super::try_lock(home, &name)? {
            Some(guard) => guards.push((name, guard)),
            None => settled = false,
        }
    }
    Ok((guards, settled))
}

/// Remove everything nothing uses. With `dry_run`, only report.
pub fn collect(home: &ZemHome, dry_run: bool) -> Result<GcReport> {
    // Held throughout, so no install or board add records an SDK or a toolchain while we
    // decide; a busy version keeps itself, and every SDK and toolchain, this time.
    let (version_locks, settled) = lock_versions(home)?;
    let recorded = uses::load(home);
    let (_, stale) = split_projects(&recorded);
    let mut report = GcReport::default();
    if !stale.is_empty() {
        if !dry_run {
            uses::forget(home, &stale)?;
        }
        report.pruned = stale;
    }

    let held: Vec<&str> = version_locks.iter().map(|(n, _)| n.as_str()).collect();
    let stores = scan(home, &recorded);
    // A version that appeared after the locks were taken may be recording an SDK right now.
    let settled = settled
        && !stores.iter().any(|s| {
            s.lock
                .as_deref()
                .is_some_and(|n| n.starts_with("version-") && !held.contains(&n))
        });
    for store in stores.into_iter().filter(|s| !s.in_use()) {
        if !settled && matches!(store.kind, Kind::Sdk | Kind::Toolchain) {
            report.busy.push(store);
            continue;
        }
        // SDKs come first: their toolchains go with them.
        if store.kind == Kind::Toolchain
            && report
                .removed
                .iter()
                .any(|s| s.kind == Kind::Sdk && store.path.starts_with(&s.path))
        {
            report.removed.push(store);
            continue;
        }
        let guard = match &store.lock {
            // The version locks are already ours, or busy.
            Some(name) if name.starts_with("version-") => {
                if held.contains(&name.as_str()) {
                    None
                } else {
                    report.busy.push(store);
                    continue;
                }
            }
            Some(name) => match super::try_lock(home, name)? {
                Some(guard) => Some(guard),
                None => {
                    report.busy.push(store);
                    continue;
                }
            },
            None if is_staging(home, &store.path) => {
                match FileLock::try_exclusive(&store.path.join(STAGING_LOCK_FILE))? {
                    Some(guard) => Some(guard),
                    None => {
                        report.busy.push(store);
                        continue;
                    }
                }
            }
            None => None,
        };
        if !dry_run {
            let removed = if store.kind == Kind::Version {
                VersionDir::new(
                    home,
                    &ZephyrVersion::parse(&store.name).unwrap_or_else(|| {
                        unreachable!("version stores are named by their version")
                    }),
                )
                .discard(home)
            } else if store.path.is_file() {
                fs::remove_file(&store.path).map_err(ZemError::io(&store.path))
            } else {
                discard(home, &store.path)
            };
            if let Err(e) = removed {
                report.failed.push((store, e.to_string()));
                continue;
            }
        }
        drop(guard);
        report.removed.push(store);
    }
    drop(version_locks);
    Ok(report)
}

/// A staging directory outside the trash, whose producer may still hold its lock.
fn is_staging(home: &ZemHome, path: &Path) -> bool {
    !path.starts_with(home.trash_dir())
        && path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(STAGING_PREFIX))
}

/// Move `path` into the trash first, so an interrupted delete never leaves a half-removed
/// store behind under its original name.
pub fn discard(home: &ZemHome, path: &Path) -> Result<()> {
    let trash = home.trash_dir();
    if path.starts_with(&trash) {
        return fsutil::remove_dir_all_if_exists(path);
    }
    fsutil::create_dir_all(&trash)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let target = trash.join(format!("{name}-{stamp}"));
    match fsutil::rename_retrying(path, &target) {
        Ok(()) => fsutil::remove_dir_all_if_exists(&target),
        Err(_) => {
            let _ = fs::remove_file(super::marker_path(path));
            fs::remove_dir_all(path).map_err(ZemError::io(path))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _tmp: tempfile::TempDir,
        home: ZemHome,
        work: PathBuf,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().join("home"));
        let work = tmp.path().join("work");
        fs::create_dir_all(&work).unwrap();
        Fixture {
            _tmp: tmp,
            home,
            work,
        }
    }

    impl Fixture {
        fn version(&self, v: &str, sdk: &str, toolchains: &[&str]) {
            let dir = self.home.version_dir(v);
            fs::create_dir_all(dir.join("venv")).unwrap();
            let state = serde_json::json!({
                "schema": version_env::STATE_SCHEMA,
                "version": v,
                "zephyr_commit": "a".repeat(40),
                "sdk_version": sdk,
                "python": "3.12",
                "hals": ["hal_espressif"],
                "toolchains": toolchains,
                "complete": true,
            });
            fs::write(dir.join("state.json"), state.to_string()).unwrap();
            let sdk_dir = self.home.sdk_install_dir(sdk);
            fs::create_dir_all(sdk_dir.join("cmake")).unwrap();
            for tc in toolchains {
                let gcc = sdk::toolchain_gcc(&sdk_dir, tc);
                fs::create_dir_all(gcc.parent().unwrap()).unwrap();
                fs::write(gcc, "").unwrap();
            }
        }

        /// A project at `work/<name>` pinned to `v`, as `zem use` leaves it.
        fn project(&self, name: &str, v: &str) -> PathBuf {
            let root = self.work.join(name);
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join(version::VERSION_FILE), format!("{v}\n")).unwrap();
            let data = data::ProjectData::new(&root, &self.home).unwrap();
            data.prepare(Path::new("/bin/zem")).unwrap();
            uses::record(&self.home, data.root(), v).unwrap();
            data.root().to_path_buf()
        }

        fn names(&self, kind: Kind, removed: &GcReport) -> Vec<String> {
            removed
                .removed
                .iter()
                .filter(|s| s.kind == kind)
                .map(|s| s.name.clone())
                .collect()
        }
    }

    #[test]
    fn keeps_what_projects_and_the_global_default_use() {
        let f = fixture();
        f.version("v4.2.0", "0.17.4", &["riscv64-zephyr-elf"]);
        f.version("v4.1.0", "0.17.0", &["arm-zephyr-eabi"]);
        f.version("v4.0.0", "0.17.0", &["arm-zephyr-eabi"]);
        f.project("a", "v4.2.0");
        version::write_file(
            &f.home.global_version_path(),
            &ZephyrVersion::parse("v4.1.0").unwrap(),
        )
        .unwrap();

        let report = collect(&f.home, true).unwrap();
        assert_eq!(f.names(Kind::Version, &report), ["v4.0.0"]);
        assert!(f.names(Kind::Sdk, &report).is_empty(), "{report:?}");
        assert!(
            f.home.version_dir("v4.0.0").exists(),
            "dry run removes nothing"
        );

        let report = collect(&f.home, false).unwrap();
        assert_eq!(f.names(Kind::Version, &report), ["v4.0.0"]);
        assert!(!f.home.version_dir("v4.0.0").exists());
        assert!(f.home.version_dir("v4.1.0").exists());
        assert!(f.home.sdk_install_dir("0.17.0").exists());
    }

    #[test]
    fn a_project_that_moved_on_frees_its_version_and_sdk() {
        let f = fixture();
        f.version("v4.2.0", "0.17.4", &["riscv64-zephyr-elf"]);
        f.version("v4.1.0", "0.17.0", &["arm-zephyr-eabi"]);
        let root = f.project("a", "v4.1.0");
        fs::write(root.join(version::VERSION_FILE), "v4.2.0\n").unwrap();
        let report = collect(&f.home, false).unwrap();
        assert_eq!(f.names(Kind::Version, &report), ["v4.1.0"]);
        assert_eq!(f.names(Kind::Sdk, &report), ["0.17.0"]);
        assert_eq!(
            f.names(Kind::Toolchain, &report),
            ["0.17.0/arm-zephyr-eabi"]
        );
        assert!(f.home.sdk_install_dir("0.17.4").exists());
    }

    #[test]
    fn removed_projects_lose_their_data_and_record() {
        let f = fixture();
        f.version("v4.2.0", "0.17.4", &[]);
        let root = f.project("gone", "v4.2.0");
        f.project("kept", "v4.2.0");
        fs::remove_dir_all(&root).unwrap();
        let report = collect(&f.home, false).unwrap();
        assert_eq!(report.pruned, [root.display().to_string()]);
        assert_eq!(
            f.names(Kind::Project, &report),
            [root.display().to_string()]
        );
        assert_eq!(uses::load(&f.home).projects.len(), 1);
        // The version the remaining project uses stays.
        assert!(f.names(Kind::Version, &report).is_empty());
    }

    #[test]
    fn zem_05_leftovers_and_interrupted_installs_go() {
        let f = fixture();
        for path in f.home.legacy_paths() {
            if path.extension().is_some() {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, "{}").unwrap();
            } else {
                fs::create_dir_all(path.join("x")).unwrap();
            }
        }
        fs::create_dir_all(f.home.version_dir("v4.3.0").join("workspace")).unwrap();
        let report = collect(&f.home, false).unwrap();
        assert_eq!(
            f.names(Kind::Legacy, &report).len(),
            f.home.legacy_paths().len()
        );
        assert!(f.home.legacy_paths().iter().all(|p| !p.exists()));
        assert!(!f.home.version_dir("v4.3.0").exists());
    }

    #[test]
    fn a_busy_version_keeps_itself_and_every_sdk() {
        let f = fixture();
        f.version("v4.2.0", "0.17.4", &["riscv64-zephyr-elf"]);
        let v = ZephyrVersion::parse("v4.2.0").unwrap();
        let _held = super::super::lock(&f.home, &version_env::lock_name(&v)).unwrap();
        let report = collect(&f.home, false).unwrap();
        assert!(report.removed.is_empty(), "{report:?}");
        assert!(f.home.version_dir("v4.2.0").exists());
        assert!(f.home.sdk_install_dir("0.17.4").exists());
        assert_eq!(report.busy.len(), 3);
    }

    #[test]
    fn versions_from_other_releases_keep_every_sdk() {
        let f = fixture();
        f.version("v4.2.0", "0.17.4", &[]);
        fs::write(
            f.home.version_dir("v4.2.0").join("state.json"),
            r#"{"schema": 99, "complete": true}"#,
        )
        .unwrap();
        let report = collect(&f.home, false).unwrap();
        assert!(report.removed.is_empty(), "{report:?}");
    }

    #[test]
    fn usage_lists_versions_with_their_users_and_parts() {
        let f = fixture();
        f.version("v4.2.0", "0.17.4", &["riscv64-zephyr-elf"]);
        let root = f.project("a", "v4.2.0");
        let usage = usage(&f.home).unwrap();
        let v = usage
            .stores
            .iter()
            .find(|s| s.kind == Kind::Version)
            .unwrap();
        assert_eq!(v.users, [root.display().to_string()]);
        assert_eq!(
            v.detail.as_deref(),
            Some("HAL hal_espressif; riscv64-zephyr-elf")
        );
        assert_eq!(usage.projects, [root.display().to_string()]);
    }
}
