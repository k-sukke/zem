use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use console::style;

use super::SyncPlan;
use super::plan::{pin_from_lock, short};
use crate::board::{ResolvedTarget, board_yml};
use crate::config::{LoadedConfig, RelPath, ZemConfig};
use crate::env::{EnvBuilder, EnvLocations, zem_env};
use crate::error::{Result, ZemError};
use crate::fsutil;
use crate::home::keys::sha256_hex;
use crate::home::{VenvKey, WorkspaceKey, ZemHome};
use crate::lockfile::{self, Lockfile, ManifestLock, Pins, ProjectLock, PythonLock, SdkLock};
use crate::manifest::{ZEPHYR_PROJECT, override_revisions};
use crate::platform;
use crate::process::Runner;
use crate::project::{ProjectState, STATE_SCHEMA, StoreRef, TargetState};
use crate::store::registry::{self, ProjectEntry};
use crate::store::sdk::{self, SdkStore};
use crate::store::uv::{self, UV_VERSION};
use crate::store::venv::{self, Builder, Outcome};
use crate::store::workspace::{Source, WorkspaceState, WorkspaceStore, resolve_revision};
use crate::store::{self as stores, FileLock};
use crate::tools;

#[derive(Debug, Clone, Default)]
pub struct SyncOptions {
    pub verbose: bool,
    /// Resolve west.yml's branches and tags again instead of taking zem.lock's commits, and
    /// re-run `west update` and blob fetching even if the markers say everything is present.
    pub update: bool,
    /// Fail instead of updating `zem.lock` when the result would differ from it.
    pub locked: bool,
}

struct Steps {
    total: usize,
    current: usize,
    title: String,
    started: Instant,
}

impl Steps {
    fn begin(&mut self, title: &str) {
        self.current += 1;
        self.title = title.to_string();
        self.started = Instant::now();
        eprintln!(
            "{} {title}",
            style(format!("[{}/{}]", self.current, self.total)).dim()
        );
    }

    fn done(&self, detail: impl AsRef<str>) {
        eprintln!(
            "      {} {} {}",
            style("✓").green(),
            detail.as_ref(),
            style(format!("({:.1}s)", self.started.elapsed().as_secs_f64())).dim()
        );
    }

    fn warn(&self, message: impl AsRef<str>) {
        eprintln!(
            "      {} {}",
            style("warning:").yellow().bold(),
            message.as_ref()
        );
    }

    fn fail(&self) {
        eprintln!(
            "      {} {} failed {}\n",
            style("✗").red().bold(),
            style(&self.title).red(),
            style(format!(
                "(step {}/{}, {:.1}s)",
                self.current,
                self.total,
                self.started.elapsed().as_secs_f64()
            ))
            .dim()
        );
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn outcome(o: Outcome, reused: &str, created: &str) -> String {
    match o {
        Outcome::Reused => reused.to_string(),
        Outcome::Created => created.to_string(),
    }
}

/// The isolated environment for commands run on behalf of a venv: its `bin` leads `PATH`.
fn sync_env(home: &ZemHome, venv_dir: &Path, cfg: &ZemConfig) -> EnvBuilder {
    zem_env(
        &EnvLocations {
            home,
            venv_dir,
            zephyr_base: None,
            sdk_dir: None,
            west_config: None,
        },
        &cfg.env,
    )
}

/// Check the frozen packages of a new project venv against `zem.lock` before it is published.
fn verify_packages(pins: &Pins, packages: &[String]) -> Result<()> {
    match &pins.packages {
        Some(locked) if locked.as_slice() != packages => {
            let (removed, added) = package_diff(locked, packages);
            pins.verify("python packages", Some(&removed), &added)
        }
        _ => Ok(()),
    }
}

/// Pins only in `locked` and pins only in `actual`, for a readable mismatch message.
fn package_diff(locked: &[String], actual: &[String]) -> (String, String) {
    let only = |a: &[String], b: &[String]| {
        let pins: Vec<_> = a.iter().filter(|p| !b.contains(p)).cloned().collect();
        if pins.is_empty() {
            "nothing".to_string()
        } else {
            pins.join(", ")
        }
    };
    (only(locked, actual), only(actual, locked))
}

pub fn run(
    loaded: &LoadedConfig,
    home: &ZemHome,
    plan: &SyncPlan,
    opts: &SyncOptions,
) -> Result<ProjectState> {
    let mut steps = Steps {
        total: 8,
        current: 0,
        title: String::new(),
        started: Instant::now(),
    };
    let result = run_steps(loaded, home, plan, opts, &mut steps);
    if result.is_err() && steps.current > 0 {
        steps.fail();
    }
    result
}

/// The project's own requirements files, and a digest of their content.
fn project_requirements(loaded: &LoadedConfig) -> Result<(Vec<PathBuf>, String)> {
    let mut digest = String::from("zem-project-requirements-v1");
    let mut paths = Vec::new();
    for rel in &loaded.config.python.requirements {
        let path = rel.to_path(&loaded.root);
        let text = std::fs::read_to_string(&path).map_err(ZemError::io(&path))?;
        digest.push('\0');
        digest.push_str(rel.as_str());
        digest.push('\0');
        digest.push_str(&text);
        paths.push(path);
    }
    Ok((paths, sha256_hex(digest.as_bytes())))
}

/// Modules the board usually builds with that Zephyr's west.yml has but the resolved manifest
/// does not import. zem never adds them: west.yml decides.
fn missing_board_modules(target: &ResolvedTarget, ws: &WorkspaceState) -> Vec<String> {
    let available = board_yml::manifest_projects(&ws.zephyr_base);
    target
        .hal_modules
        .iter()
        .filter(|m| !ws.projects.contains_key(*m) && available.contains(m))
        .cloned()
        .collect()
}

fn run_steps(
    loaded: &LoadedConfig,
    home: &ZemHome,
    plan: &SyncPlan,
    opts: &SyncOptions,
    steps: &mut Steps,
) -> Result<ProjectState> {
    platform::ensure_supported("zem sync")?;
    let cfg = &loaded.config;
    let pins = if opts.update {
        Pins::default()
    } else {
        Pins::new(
            plan.lock.as_ref(),
            cfg,
            &loaded.manifest_sha256,
            opts.locked,
        )?
    };
    let project = plan.project.clone();
    project.ensure_state_dir()?;
    let runner = Runner::new(Some(project.log_path("sync")), opts.verbose)?;

    for dir in [
        home.workspaces_dir(),
        home.venvs_dir(),
        home.locks_dir(),
        home.cache_dir(),
    ] {
        fsutil::create_dir_all(&dir)?;
    }
    fsutil::touch(&home.westconfig_path())?;

    // Until the project venv exists, commands run with the shared west venv on PATH.
    let west_env = sync_env(home, &plan.west_dir, cfg);
    tools::require_in_env(&west_env, &tools::GIT)?;
    let constraints = match &pins.packages {
        Some(packages) => {
            let path = project.state_dir().join("constraints.txt");
            fsutil::atomic_write(&path, format!("{}\n", packages.join("\n")).as_bytes())?;
            Some(path)
        }
        None => None,
    };
    let (requirements, requirements_sha256) = project_requirements(loaded)?;

    steps.begin("Python environment");
    let uv = uv::ensure(home)?;
    let west_built = venv::ensure_west(
        &Builder {
            home,
            uv: &uv.path,
            env: &west_env,
            runner: &runner,
        },
        &cfg.python.version,
    )?;
    steps.done(format!(
        "uv {UV_VERSION} {}, west venv {}",
        if uv.fetched { "downloaded" } else { "ready" },
        outcome(west_built, "reused", "created")
    ));

    // Branches and tags become commits, so a workspace never follows a moving revision.
    steps.begin("Resolve west.yml");
    let mut manifest = plan.manifest.clone();
    let moving = manifest.unpinned().count();
    pin_from_lock(&mut manifest, &pins);
    let from_lock = moving - manifest.unpinned().count();
    let unpinned: Vec<_> = manifest.unpinned().cloned().collect();
    let mut pinned = Vec::new();
    for top in &unpinned {
        let commit = resolve_revision(&west_env, &runner, &top.name, &top.url, &top.revision)?;
        pinned.push(format!(
            "{} {} → {}",
            top.name,
            top.revision,
            short(&commit)
        ));
        manifest.pin(&top.name, &commit);
    }
    if from_lock > 0 {
        pinned.push(format!("{from_lock} from zem.lock"));
    }
    steps.done(if pinned.is_empty() {
        "every revision is a commit".to_string()
    } else {
        format!("pinned {}", pinned.join(", "))
    });

    steps.begin("West workspace");
    let west = venv::west_bin(&plan.west_dir);
    let mut ws_key = WorkspaceKey::new(&manifest.canonical(), &BTreeMap::new());
    let mut ws_locks: Vec<FileLock> = vec![stores::lock(
        home,
        &format!("workspace-{}", ws_key.dir_name()),
    )?];
    let mut ws_dir = home.workspace_dir(&ws_key);
    let mut ws = WorkspaceStore {
        dir: &ws_dir,
        west: &west,
        env: &west_env,
        runner: &runner,
    }
    .ensure(Source::Pinned(&manifest.to_yaml()), opts.update)?;
    let mut ws_note = if ws.created { "created" } else { "reused" };
    // Projects an import pulls in at a branch were frozen when the workspace was created;
    // zem.lock may pin them elsewhere, which needs a workspace of its own.
    if !pins.projects.is_empty() {
        let frozen = WorkspaceStore {
            dir: &ws_dir,
            west: &west,
            env: &west_env,
            runner: &runner,
        }
        .manifest_text()?;
        let (text, changed) = override_revisions(&frozen, &pins.projects)?;
        if !changed.is_empty() {
            ws_key = WorkspaceKey::new(&manifest.canonical(), &changed);
            ws_locks.push(stores::lock(
                home,
                &format!("workspace-{}", ws_key.dir_name()),
            )?);
            ws_dir = home.workspace_dir(&ws_key);
            ws = WorkspaceStore {
                dir: &ws_dir,
                west: &west,
                env: &west_env,
                runner: &runner,
            }
            .ensure(Source::Frozen(&text), opts.update)?;
            ws_note = if ws.created {
                "created (zem.lock pins imported projects)"
            } else {
                "reused (zem.lock pins imported projects)"
            };
        }
    }
    let ws_name = ws_key.dir_name();
    steps.done(format!(
        "{ws_note} {ws_name}, {} projects",
        ws.projects.len()
    ));
    let projects: Vec<ProjectLock> = ws
        .projects
        .iter()
        .map(|(name, p)| ProjectLock {
            name: name.clone(),
            url: p.url.clone(),
            commit: p.commit.clone(),
        })
        .collect();
    pins.verify_projects(&projects)?;

    // The board is looked up in the fetched tree and the project's boards/.
    steps.begin("Board");
    let (board_roots, root_paths): (Vec<_>, Vec<PathBuf>) = board_yml::unique_roots(
        board_yml::defines_boards(&loaded.root)
            .then(RelPath::default)
            .into_iter()
            .map(|r| {
                let path = r.to_path(&loaded.root);
                (r, path)
            }),
        &ws.zephyr_base,
    )?
    .into_iter()
    .unzip();
    let zephyr_revision = manifest
        .projects()
        .iter()
        .find(|p| p.name == ZEPHYR_PROJECT)
        .map(|p| short(&p.revision).to_string())
        .unwrap_or_else(|| "(imported)".to_string());
    let target = board_yml::resolve(&ws.zephyr_base, &root_paths, &plan.board, &zephyr_revision)?;
    let mut board_detail = format!("{} ({} / {})", target.board, target.soc, target.arch);
    if !target.board_dir.starts_with(&ws.zephyr_base) {
        let dir = &target.board_dir;
        let shown = dir.strip_prefix(&loaded.root).unwrap_or(dir);
        board_detail.push_str(&format!(", custom board in {}", shown.display()));
    }
    steps.done(board_detail);
    for module in missing_board_modules(&target, &ws) {
        steps.warn(format!(
            "board {} usually needs {module}, which west.yml does not include; add it to \
             `import: name-allowlist:` of the zephyr project in west.yml",
            target.board
        ));
    }

    steps.begin("Python requirements");
    let venv_key = VenvKey::new(
        &ws_key,
        &cfg.python.version,
        cfg.python.build_tools,
        &requirements_sha256,
    );
    // Held until the end of the sync: the venv must not change under the steps that use it.
    let selected = venv::select_project(home, &venv_key.dir_name(), pins.packages.as_deref())?;
    let env = sync_env(home, &selected.dir, cfg);
    let (created, packages) = venv::ensure_project(
        &Builder {
            home,
            uv: &uv.path,
            env: &env,
            runner: &runner,
        },
        &cfg.python,
        &selected,
        &ws.zephyr_base,
        &requirements,
        pins.packages.as_deref().zip(constraints.as_deref()),
        |packages| verify_packages(&pins, packages),
    )?;
    steps.done(outcome(
        created,
        &format!("up to date ({} packages)", packages.len()),
        &format!("installed {} packages", packages.len()),
    ));

    let sdk_version = sdk::resolve_version(&cfg.sdk.version, &ws.zephyr_base)?;
    pins.verify("SDK version", pins.sdk.as_deref(), &sdk_version)?;
    let mut toolchains = target.toolchains.clone();
    for extra in &cfg.sdk.toolchains {
        if !toolchains.contains(extra) {
            toolchains.push(extra.clone());
        }
    }
    steps.begin(&format!("Zephyr SDK {sdk_version}"));
    let sdk_out = SdkStore {
        home,
        version: &sdk_version,
    }
    .ensure(&toolchains)?;
    steps.done(if sdk_out.installed.is_empty() {
        format!("up to date ({})", toolchains.join(", "))
    } else {
        format!("installed {}", sdk_out.installed.join(", "))
    });

    steps.begin("Binary blobs");
    for module in &cfg.blobs.accept {
        if !ws.projects.contains_key(module) {
            return Err(ZemError::BlobModule {
                module: module.clone(),
                reason: "which is not a project of the resolved west.yml".to_string(),
            });
        }
    }
    let mut blob_env = env.clone();
    blob_env.set("ZEPHYR_BASE", &ws.zephyr_base);
    // The project venv's west, not the shared one: `west blobs` needs Zephyr's requirements
    // (requests and friends) that only the project venv has.
    let project_west = venv::west_bin(&selected.dir);
    let fetched = WorkspaceStore {
        dir: &ws_dir,
        west: &project_west,
        env: &blob_env,
        runner: &runner,
    }
    .ensure_blobs(&cfg.blobs.accept, opts.update)?;
    steps.done(if cfg.blobs.accept.is_empty() {
        "none accepted".to_string()
    } else if fetched.is_empty() {
        "up to date".to_string()
    } else {
        format!("fetched {}", fetched.join(", "))
    });
    for module in target.vendor.blob_modules {
        if ws.projects.contains_key(*module) && !cfg.blobs.accept.iter().any(|a| a == module) {
            steps.warn(format!(
                "{module} has binary blobs that the board may need; review their licenses and \
                 add \"{module}\" to [blobs].accept to fetch them"
            ));
        }
    }

    steps.begin("Project state");
    let synced_at = now();
    let state = ProjectState {
        schema: STATE_SCHEMA,
        zem_version: env!("CARGO_PKG_VERSION").to_string(),
        config_hash: loaded.content_hash.clone(),
        zem_home: home.root().to_path_buf(),
        target: TargetState {
            board: target.board.clone(),
            soc: target.soc.to_string(),
            arch: target.arch,
            toolchains: toolchains.clone(),
            board_roots: board_roots.clone(),
        },
        workspace: StoreRef {
            key: ws_name.clone(),
            path: ws_dir.clone(),
        },
        zephyr_base: ws.zephyr_base.clone(),
        modules: ws
            .projects
            .iter()
            .filter(|(name, _)| name.as_str() != ZEPHYR_PROJECT)
            .map(|(name, p)| (name.clone(), p.path.clone()))
            .collect(),
        venv: StoreRef {
            key: selected.name.clone(),
            path: selected.dir.clone(),
        },
        sdk: StoreRef {
            key: sdk_version.clone(),
            path: sdk_out.dir.clone(),
        },
        synced_at,
    };
    let lock = Lockfile {
        version: lockfile::LOCK_VERSION,
        manifest: ManifestLock {
            sha256: loaded.manifest_sha256.clone(),
        },
        projects,
        sdk: SdkLock {
            version: sdk_version.clone(),
            toolchains,
        },
        python: PythonLock {
            version: cfg.python.version.trim().to_string(),
            packages,
        },
    };
    if opts.locked && plan.lock.as_ref() != Some(&lock) {
        let locked = plan.lock.as_ref().map(|l| &l.sdk.toolchains);
        return Err(ZemError::LockMismatch {
            what: "SDK toolchains".to_string(),
            expected: locked.map(|t| t.join(", ")).unwrap_or_default(),
            actual: lock.sdk.toolchains.join(", "),
        });
    }
    let lock_note = if opts.locked || plan.lock.as_ref() == Some(&lock) {
        "zem.lock unchanged"
    } else {
        lockfile::write(project.root(), &lock)?;
        if plan.lock.is_some() {
            "updated zem.lock"
        } else {
            "created zem.lock"
        }
    };
    registry::record(
        home,
        project.root(),
        ProjectEntry {
            workspace: ws_name,
            venv: selected.name.clone(),
            sdk: sdk_version,
            last_sync: synced_at,
        },
    )?;
    project.write_state(&state)?;
    if let Ok(exe) = std::env::current_exe() {
        project.write_activate_scripts(&exe)?;
    }
    steps.done(format!("{lock_note}, {}", project.state_path().display()));
    drop(ws_locks);

    Ok(state)
}
