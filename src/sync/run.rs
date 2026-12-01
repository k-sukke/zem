use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use console::style;

use super::SyncPlan;
use super::blobs::{self, Accept, Candidate};
use super::plan::{pin_from_lock, short};
use crate::board::{ResolvedTarget, board_yml};
use crate::config::{LoadedConfig, RelPath, ZemConfig};
use crate::env::{EnvBuilder, EnvLocations, zem_env};
use crate::error::{Result, ZemError};
use crate::fsutil;
use crate::home::keys::sha256_hex;
use crate::home::{VenvKey, WorkspaceKey, ZemHome};
use crate::lockfile::{self, Lockfile, ManifestLock, Pins, ProjectLock, PythonLock, SdkLock};
use crate::manifest::module_yml::{self, ZephyrModule};
use crate::manifest::{ZEPHYR_PROJECT, override_revisions};
use crate::platform;
use crate::process::Runner;
use crate::project::{ProjectState, STATE_SCHEMA, StoreRef, TargetState};
use crate::store::checkout;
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
    /// Blob licenses accepted without asking (`--accept-blobs`).
    pub accept_blobs: Accept,
    /// Whether there is a terminal to ask the user about blob licenses.
    pub interactive: bool,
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

    /// One line of a step that reports several (a board each); `done` ends the step.
    fn item(&self, detail: impl AsRef<str>) {
        eprintln!("      {} {}", style("✓").green(), detail.as_ref());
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
    // Sync runs git on the workspace only.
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
    .without_git_repository(&cfg.env.passthrough)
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

/// The requirements files of the project (`[python].requirements`) and of its modules
/// (module.yml `package-managers: pip:`), and a digest of their content.
fn requirements(loaded: &LoadedConfig, modules: &[ZephyrModule]) -> Result<(Vec<PathBuf>, String)> {
    let mut digest = String::from("zem-project-requirements-v2");
    let mut paths = Vec::new();
    let files = loaded
        .config
        .python
        .requirements
        .iter()
        .map(|rel| (rel.as_str().to_string(), rel.to_path(&loaded.root), None))
        .chain(modules.iter().flat_map(|m| {
            m.pip_requirements.iter().map(move |path| {
                let shown = path.strip_prefix(&m.dir).unwrap_or(path);
                (
                    format!("{}:{}", m.project, shown.display()),
                    path.clone(),
                    Some(m),
                )
            })
        }));
    for (label, path, module) in files {
        let text = match (std::fs::read_to_string(&path), module) {
            (Ok(text), _) => text,
            (Err(e), Some(m)) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(ZemError::ManifestInvalid {
                    path: m.dir.join("zephyr").join("module.yml"),
                    message: format!(
                        "module `{}` lists the pip requirements file {}, which does not exist",
                        m.project,
                        path.display()
                    ),
                    help: "fix `package-managers: pip: requirement-files:` of that module, or pin \
                           it in west.yml to a commit that has the file"
                        .to_string(),
                });
            }
            (Err(e), _) => return Err(ZemError::io(&path)(e)),
        };
        digest.push('\0');
        digest.push_str(&label);
        digest.push('\0');
        digest.push_str(&text);
        paths.push(path);
    }
    Ok((paths, sha256_hex(digest.as_bytes())))
}

fn blobs_present(m: &ZephyrModule) -> bool {
    !m.blob_files.is_empty() && m.blob_files.iter().all(|f| f.is_file())
}

/// The modules whose blobs would be fetched, i.e. to ask about: those of the workspace whose
/// module.yml lists blobs that are not there yet. Decided before any consent, so blobs that
/// are present (or that zem fetched before) are never asked about; `update` fetches again.
fn blob_candidates(
    modules: &[ZephyrModule],
    in_workspace: impl Fn(&str) -> bool,
    fetched_before: impl Fn(&str) -> bool,
    update: bool,
) -> Vec<Candidate> {
    modules
        .iter()
        .filter(|m| m.has_blobs && in_workspace(&m.project))
        .filter(|m| update || !(blobs_present(m) || fetched_before(&m.name)))
        .map(Candidate::new)
        .collect()
}

/// Asks about one module's blob licenses. The answer is for this sync only.
fn ask_blob_license(theme: &dyn dialoguer::theme::Theme, c: &Candidate) -> Result<bool> {
    eprintln!("      {} has binary blobs", style(&c.project).bold());
    if let Some(description) = &c.description {
        eprintln!("      {description}");
    }
    for license in &c.licenses {
        eprintln!("      license: {}", license.display());
    }
    dialoguer::Confirm::with_theme(theme)
        .with_prompt(format!(
            "Accept the license and fetch the blobs of {}?",
            c.project
        ))
        .default(false)
        .interact()
        .map_err(ZemError::Prompt)
}

/// The modules' board roots that hold `boards/`, as (project, canonical root), leaving out
/// roots already searched (`searched`, and Zephyr itself) however they are spelled.
fn module_board_roots(
    modules: &[ZephyrModule],
    searched: &[PathBuf],
    zephyr_base: &Path,
) -> Vec<(String, PathBuf)> {
    let identity = |p: &Path| platform::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let mut seen: Vec<PathBuf> = searched
        .iter()
        .map(|p| identity(p))
        .chain([identity(zephyr_base)])
        .collect();
    let mut roots = Vec::new();
    for module in modules {
        let Some(root) = &module.board_root else {
            continue;
        };
        let root = identity(root);
        if root.join("boards").is_dir() && !seen.contains(&root) {
            seen.push(root.clone());
            roots.push((module.project.clone(), root));
        }
    }
    roots
}

/// The Zephyr modules among the workspace's projects, by project name.
fn zephyr_modules(ws: &WorkspaceState) -> Result<Vec<ZephyrModule>> {
    ws.projects
        .iter()
        .filter_map(|(name, p)| module_yml::read(name, &p.path).transpose())
        .collect()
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

/// Every declared board, each looked up on its own. One that cannot be resolved fails the
/// sync; with several boards the error says which.
fn resolve_boards(
    zephyr_base: &Path,
    roots: &[PathBuf],
    boards: &[String],
    zephyr_revision: &str,
) -> Result<Vec<ResolvedTarget>> {
    boards
        .iter()
        .map(|board| {
            board_yml::resolve(zephyr_base, roots, board, zephyr_revision).map_err(|source| {
                if boards.len() > 1 {
                    ZemError::BoardResolve {
                        board: board.clone(),
                        source,
                    }
                } else {
                    source.into()
                }
            })
        })
        .collect()
}

/// The SDK toolchains for these boards (each board's list, in order) and `[sdk].toolchains`,
/// each once.
fn sdk_toolchains(per_board: &[&[String]], extra: &[String]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for tc in per_board.iter().flat_map(|t| t.iter()).chain(extra) {
        if !all.contains(tc) {
            all.push(tc.clone());
        }
    }
    all
}

/// What the Board step shows for one board: where it was found.
fn board_detail(
    target: &ResolvedTarget,
    module_roots: &[(String, PathBuf)],
    zephyr_base: &Path,
    project_root: &Path,
) -> String {
    let mut detail = format!("{} ({} / {})", target.board, target.soc, target.arch);
    if let Some((project, _)) = module_roots
        .iter()
        .find(|(_, root)| target.board_dir.starts_with(root))
    {
        detail.push_str(&format!(", from module {project}"));
    } else if !target.board_dir.starts_with(zephyr_base) {
        let dir = &target.board_dir;
        let shown = dir.strip_prefix(project_root).unwrap_or(dir);
        detail.push_str(&format!(", custom board in {}", shown.display()));
    }
    detail
}

/// A workspace whose new projects are shared through `home`'s checkouts.
fn workspace_store<'a>(
    home: &'a ZemHome,
    dir: &'a Path,
    west: &'a Path,
    env: &'a EnvBuilder,
    runner: &'a Runner,
) -> WorkspaceStore<'a> {
    WorkspaceStore {
        dir,
        west,
        env,
        runner,
        checkouts: Some(home),
    }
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
    let store = |dir| workspace_store(home, dir, &west, &west_env, &runner);
    let base_key = WorkspaceKey::new(&manifest.canonical(), &BTreeMap::new());
    let mut ws_locks: Vec<FileLock> = vec![stores::lock(
        home,
        &format!("workspace-{}", base_key.dir_name()),
    )?];
    let base_dir = home.workspace_dir(&base_key);
    let mut ws = store(&base_dir).ensure(Source::Pinned(&manifest.to_yaml()), opts.update)?;
    let mut ws_note = if ws.created { "created" } else { "reused" };
    // Projects an import names at a branch were frozen when the workspace was created.
    // zem.lock may pin them elsewhere, and `--update` moves them to the branches' current
    // commits; either needs a workspace of its own, derived from the frozen manifest.
    let wanted: BTreeMap<String, (String, String)> = if opts.update && !ws.created {
        let mut moved = BTreeMap::new();
        for project in store(&base_dir).imported_moving()? {
            let commit = resolve_revision(
                &west_env,
                &runner,
                &project.name,
                &project.url,
                &project.revision,
            )?;
            moved.insert(project.name, (project.url, commit));
        }
        moved
    } else {
        pins.projects.clone()
    };
    let mut ws_key = base_key.clone();
    let mut ws_dir = base_dir.clone();
    let mut base_workspace = None;
    if !wanted.is_empty() {
        let (text, changed) = override_revisions(&store(&base_dir).manifest_text()?, &wanted)?;
        if !changed.is_empty() {
            ws_key = WorkspaceKey::new(&manifest.canonical(), &changed);
            ws_locks.push(stores::lock(
                home,
                &format!("workspace-{}", ws_key.dir_name()),
            )?);
            ws_dir = home.workspace_dir(&ws_key);
            ws = store(&ws_dir).ensure(Source::Frozen(&text), opts.update)?;
            ws_note = if ws.created {
                "created (imported projects at other commits)"
            } else {
                "reused (imported projects at other commits)"
            };
            base_workspace = Some(StoreRef {
                key: base_key.dir_name(),
                path: base_dir.clone(),
            });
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
    let modules = zephyr_modules(&ws)?;

    // Zephyr's order: the project's board roots, then the modules', then Zephyr itself.
    steps.begin("Board");
    let (board_roots, mut root_paths): (Vec<_>, Vec<PathBuf>) = board_yml::unique_roots(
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
    // Zephyr finds the modules' board roots itself, so only the project's go to BOARD_ROOT.
    let module_roots = module_board_roots(&modules, &root_paths, &ws.zephyr_base);
    root_paths.extend(module_roots.iter().map(|(_, root)| root.clone()));
    let zephyr_revision = manifest
        .projects()
        .iter()
        .find(|p| p.name == ZEPHYR_PROJECT)
        .map(|p| short(&p.revision).to_string())
        .unwrap_or_else(|| "(imported)".to_string());
    let targets = resolve_boards(&ws.zephyr_base, &root_paths, &plan.boards, &zephyr_revision)?;
    for (i, target) in targets.iter().enumerate() {
        let detail = board_detail(target, &module_roots, &ws.zephyr_base, &loaded.root);
        if i + 1 == targets.len() {
            steps.done(detail);
        } else {
            steps.item(detail);
        }
    }
    for target in &targets {
        for module in missing_board_modules(target, &ws) {
            steps.warn(format!(
                "board {} usually needs {module}, which west.yml does not include; add it to \
                 `import: name-allowlist:` of the zephyr project in west.yml",
                target.board
            ));
        }
    }

    steps.begin("Python requirements");
    let (requirements, requirements_sha256) = requirements(loaded, &modules)?;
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
    let toolchains = sdk_toolchains(
        &targets
            .iter()
            .map(|t| t.toolchains.as_slice())
            .collect::<Vec<_>>(),
        &cfg.sdk.toolchains,
    );
    pins.verify(
        "SDK toolchains",
        pins.toolchains.as_ref().map(|t| t.join(", ")).as_deref(),
        &toolchains.join(", "),
    )?;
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
    let mut blob_env = env.clone();
    blob_env.set("ZEPHYR_BASE", &ws.zephyr_base);
    // The project venv's west, not the shared one: `west blobs` needs Zephyr's requirements
    // (requests and friends) that only the project venv has.
    let project_west = venv::west_bin(&selected.dir);
    let store = WorkspaceStore {
        dir: &ws_dir,
        west: &project_west,
        env: &blob_env,
        runner: &runner,
        checkouts: None,
    };
    let with_blobs: Vec<&ZephyrModule> = modules
        .iter()
        .filter(|m| m.has_blobs && ws.projects.contains_key(&m.project))
        .collect();
    // Decided before anything is asked: blobs that are already there are not fetched again,
    // so there is nothing to consent to. `--update` fetches them again, and asks again.
    let offered = blob_candidates(
        &modules,
        |p| ws.projects.contains_key(p),
        |m| store.blobs_fetched(m),
        opts.update,
    );
    let theme = dialoguer::theme::ColorfulTheme::default();
    let mut ask = |c: &Candidate| -> Result<bool> { ask_blob_license(&theme, c) };
    let decision = blobs::decide(
        offered,
        &opts.accept_blobs,
        opts.interactive.then_some(&mut ask as &mut blobs::Ask),
    )?;
    // `west blobs` takes module names (module.yml `name:`), not project names.
    let fetch: Vec<&str> = decision
        .accepted
        .iter()
        .map(|c| c.module.as_str())
        .collect();
    let fetched = store.ensure_blobs(&fetch, opts.update)?;
    // Blobs in the workspace from another project's fetch or this one's go to the shared
    // checkouts too.
    let blob_files: Vec<(&Path, Vec<PathBuf>)> = with_blobs
        .iter()
        .filter(|m| blobs_present(m))
        .filter_map(|m| {
            let files = m.blob_files.iter();
            let files = files.filter_map(|f| f.strip_prefix(&m.dir).ok().map(Path::to_path_buf));
            Some((ws.projects.get(&m.project)?.rel.as_path(), files.collect()))
        })
        .collect();
    checkout::share_blobs(home, &runner, &ws_dir, &blob_files);
    let mut done = Vec::new();
    if !fetched.is_empty() {
        let projects: Vec<&str> = decision
            .accepted
            .iter()
            .filter(|c| fetched.contains(&c.module))
            .map(|c| c.project.as_str())
            .collect();
        done.push(format!("fetched {}", projects.join(", ")));
    }
    steps.done(if with_blobs.is_empty() {
        "none of the modules has blobs".to_string()
    } else if done.is_empty() && !decision.declined.is_empty() {
        "nothing fetched".to_string()
    } else if done.is_empty() {
        "up to date".to_string()
    } else {
        done.join("; ")
    });
    // Declined while the blobs are there anyway (`--update`): nothing is lost, nothing to warn about.
    let missing: Vec<&str> = with_blobs
        .iter()
        .filter(|m| !blobs_present(m))
        .filter(|m| decision.declined.iter().any(|c| c.project == m.project))
        .map(|m| m.project.as_str())
        .collect();
    if !missing.is_empty() {
        let projects = missing;
        steps.warn(format!(
            "binary blobs not fetched, their licenses are not accepted: {}. Builds that need \
             them fail. Run `zem sync` in a terminal to review and accept them, or pass \
             `--accept-blobs`",
            projects.join(", ")
        ));
    }

    steps.begin("Project state");
    let synced_at = now();
    let state = ProjectState {
        schema: STATE_SCHEMA,
        zem_version: env!("CARGO_PKG_VERSION").to_string(),
        config_hash: loaded.content_hash.clone(),
        zem_home: home.root().to_path_buf(),
        targets: targets
            .iter()
            .map(|target| TargetState {
                board: target.board.clone(),
                soc: target.soc.to_string(),
                arch: target.arch,
                toolchains: sdk_toolchains(&[target.toolchains.as_slice()], &cfg.sdk.toolchains),
                board_roots: board_roots.clone(),
            })
            .collect(),
        workspace: StoreRef {
            key: ws_name.clone(),
            path: ws_dir.clone(),
        },
        base_workspace: base_workspace.clone(),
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
    // Every part was verified on the way; this only guards against a part added later.
    if opts.locked && plan.lock.as_ref() != Some(&lock) {
        return Err(ZemError::LockStale {
            reason: "the resolved environment differs from it".to_string(),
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
            base_workspace: base_workspace.map(|b| b.key),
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

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn module(project: &str, dir: &Path, board_root: Option<PathBuf>) -> ZephyrModule {
        ZephyrModule {
            project: project.into(),
            name: project.into(),
            dir: dir.to_path_buf(),
            board_root,
            pip_requirements: Vec::new(),
            has_blobs: false,
            blob_files: Vec::new(),
            blob_licenses: Vec::new(),
            blob_description: None,
        }
    }

    fn boards(names: &[&str]) -> Vec<String> {
        names.iter().map(|b| b.to_string()).collect()
    }

    #[test]
    fn all_boards_resolve_in_declared_order() {
        let tree = crate::board::fixtures::zephyr_tree();
        let targets = resolve_boards(
            tree.path(),
            &[],
            &boards(&["rpi_pico", "esp32c3_devkitm"]),
            "v4.2.0",
        )
        .unwrap();
        let names: Vec<&str> = targets.iter().map(|t| t.board.as_str()).collect();
        assert_eq!(names, ["rpi_pico", "esp32c3_devkitm"]);
    }

    #[test]
    fn a_board_that_does_not_resolve_is_named_in_the_error() {
        let tree = crate::board::fixtures::zephyr_tree();
        let err = resolve_boards(
            tree.path(),
            &[],
            &boards(&["esp32c3_devkitm", "no_such_board"]),
            "v4.2.0",
        )
        .unwrap_err();
        assert!(matches!(&err, ZemError::BoardResolve { board, .. } if board == "no_such_board"));
        assert!(err.to_string().contains("no_such_board"));
        use miette::Diagnostic;
        assert_eq!(err.code().unwrap().to_string(), "zem::board::resolve");
        assert!(err.diagnostic_source().is_some());
        // One board: the error is the board's own, as before.
        let err =
            resolve_boards(tree.path(), &[], &boards(&["no_such_board"]), "v4.2.0").unwrap_err();
        assert!(matches!(err, ZemError::Board(_)));
    }

    #[test]
    fn toolchains_are_the_union_in_board_order_plus_extras() {
        let a = vec!["riscv64-zephyr-elf".to_string()];
        let b = vec![
            "xtensa-esp32s3-zephyr-elf".to_string(),
            "riscv64-zephyr-elf".to_string(),
        ];
        let extra = vec![
            "arm-zephyr-eabi".to_string(),
            "riscv64-zephyr-elf".to_string(),
        ];
        assert_eq!(
            sdk_toolchains(&[&a, &b], &extra),
            [
                "riscv64-zephyr-elf",
                "xtensa-esp32s3-zephyr-elf",
                "arm-zephyr-eabi"
            ]
        );
        assert_eq!(sdk_toolchains(&[&a], &[]), a);
    }

    #[test]
    fn module_board_roots_skip_repeats_and_roots_without_boards() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        for dir in [
            "zephyr/boards",
            "a/boards",
            "shared/boards",
            "app/boards",
            "empty",
        ] {
            fs::create_dir_all(ws.join(dir)).unwrap();
        }
        let modules = [
            module("a", &ws.join("a"), Some(ws.join("a"))),
            // `../shared`, spelled differently by two modules: searched once.
            module(
                "b",
                &ws.join("b"),
                Some(ws.join("b").join("..").join("shared")),
            ),
            module("c", &ws.join("c"), Some(ws.join("shared"))),
            module("d", &ws.join("d"), Some(ws.join("empty"))),
            module("e", &ws.join("e"), None),
            // The project's root and Zephyr are searched already.
            module("f", &ws.join("f"), Some(ws.join("app"))),
            module("g", &ws.join("g"), Some(ws.join("zephyr"))),
        ];
        fs::create_dir_all(ws.join("b")).unwrap();
        let roots = module_board_roots(&modules, &[ws.join("app")], &ws.join("zephyr"));
        let projects: Vec<_> = roots.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(projects, ["a", "b"]);
        assert_eq!(
            roots[1].1,
            platform::canonicalize(&ws.join("shared")).unwrap()
        );
    }

    #[test]
    fn blobs_already_present_are_not_offered_unless_updating() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let file = dir.join("lib.a");
        fs::write(&file, "").unwrap();
        let blobs = |name: &str, files: Vec<PathBuf>| {
            let mut m = module(name, dir, None);
            m.has_blobs = true;
            m.blob_files = files;
            m
        };
        let modules = [
            blobs("present", vec![file.clone()]),
            blobs("missing", vec![dir.join("none.a")]),
            blobs("marked", vec![dir.join("none.a")]),
            module("plain", dir, None),
        ];
        let ws: BTreeMap<String, ()> = modules.iter().map(|m| (m.project.clone(), ())).collect();
        let names = |update| -> Vec<String> {
            blob_candidates(&modules, |p| ws.contains_key(p), |m| m == "marked", update)
                .into_iter()
                .map(|c| c.project)
                .collect()
        };
        assert_eq!(names(false), ["missing"]);
        assert_eq!(names(true), ["present", "missing", "marked"]);
    }

    #[test]
    fn module_requirements_follow_the_project_and_change_the_digest() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("app");
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("zem.toml"),
            "[target]\nboards = [\"b\"]\n[python]\nrequirements = [\"req.txt\"]\n",
        )
        .unwrap();
        fs::write(root.join("west.yml"), "manifest: {}\n").unwrap();
        fs::write(root.join("req.txt"), "a\n").unwrap();
        let loaded = crate::config::load(&root).unwrap();
        let dir = tmp.path().join("acme");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("requirements.txt"), "b\n").unwrap();
        let mut acme = module("acme", &dir, None);
        acme.pip_requirements = vec![dir.join("requirements.txt")];

        let (paths, digest) = requirements(&loaded, std::slice::from_ref(&acme)).unwrap();
        assert_eq!(
            paths,
            [loaded.root.join("req.txt"), dir.join("requirements.txt")]
        );
        fs::write(dir.join("requirements.txt"), "b>=2\n").unwrap();
        let (_, changed) = requirements(&loaded, std::slice::from_ref(&acme)).unwrap();
        assert_ne!(digest, changed);

        fs::remove_file(dir.join("requirements.txt")).unwrap();
        let err = requirements(&loaded, &[acme]).unwrap_err().to_string();
        assert!(
            err.contains("module `acme`") && err.contains("module.yml"),
            "{err}"
        );
    }
}
