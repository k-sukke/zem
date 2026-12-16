//! `zem use`, `zem current` and `zem list`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Args;
use console::style;

use super::Context;
use crate::error::{Result, ZemError};
use crate::home::ZemHome;
use crate::platform;
use crate::project;
use crate::version::env::{self as version_env, InstallOutcome};
use crate::version::{self, Found, VERSION_ENV, VERSION_FILE, ZephyrVersion, tags};

#[derive(Debug, Args)]
pub struct UseArgs {
    /// A release (v4.2.0), a series (4.2 picks the newest v4.2.x), `latest`, or a full
    /// commit SHA. The exact version is written.
    pub version: String,

    /// Set the default for folders without .zephyr-version (ZEM_HOME/version)
    #[arg(long)]
    pub global: bool,

    /// Stream the output of the tools an install runs
    #[arg(short, long)]
    pub verbose: bool,
}

#[derive(Debug, Args)]
pub struct InstallArgs {
    /// The version to install, as `zem use` takes it; defaults to the one used here
    pub version: Option<String>,

    /// Stream the output of the tools zem runs
    #[arg(short, long)]
    pub verbose: bool,
}

#[derive(Debug, Args)]
pub struct UninstallArgs {
    /// The exact installed version (as `zem list --installed` shows it)
    pub version: String,

    /// Remove it even if a project or the global default still uses it
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
pub struct ListArgs {
    /// Include release candidates
    #[arg(long, conflicts_with = "installed")]
    pub all: bool,

    /// Only the versions installed in ZEM_HOME (no network)
    #[arg(long)]
    pub installed: bool,
}

#[derive(Debug, Args)]
pub struct CurrentArgs {}

fn warn(message: impl std::fmt::Display) {
    eprintln!("{} {message}", style("warning:").yellow().bold());
}

/// The exact version `spec` names. Installed exact versions need no release list, so
/// switching between them works offline.
pub(super) fn pick(home: &ZemHome, spec: &str) -> Result<ZephyrVersion> {
    let spec = tags::Spec::parse(spec)?;
    if let Some(exact) = spec.exact() {
        exact.ensure_supported()?;
        if matches!(exact, ZephyrVersion::Commit(_)) || version::is_installed(home, exact) {
            return Ok(exact.clone());
        }
    }
    let list = tags::load(home)?;
    if let Some(stale) = &list.stale {
        warn(stale);
    }
    match spec.pick(&list.releases) {
        // The cached list may predate a release made today.
        Err(ZemError::VersionUnknown { .. }) if list.cached && list.stale.is_none() => {
            spec.pick(&tags::refresh(home)?.releases)
        }
        picked => picked,
    }
}

/// Where `zem use` writes: the nearest existing `.zephyr-version` (or zem 0.5 project root),
/// else the folder zem runs in.
fn version_file_dir(cwd: &Path) -> Result<(PathBuf, Option<PathBuf>)> {
    Ok(match version::find(cwd)? {
        Found::Version { dir } => (dir, None),
        Found::Legacy { dir, file } => (dir, Some(file)),
        Found::None => (
            platform::canonicalize(cwd).map_err(ZemError::io(cwd))?,
            None,
        ),
    })
}

pub fn use_version(ctx: &Context, args: UseArgs) -> Result<ExitCode> {
    let home = ZemHome::resolve()?;
    let (path, legacy) = if args.global {
        (home.global_version_path(), None)
    } else {
        let (dir, legacy) = version_file_dir(&ctx.cwd)?;
        project::ensure_not_home(&dir)?;
        (dir.join(VERSION_FILE), legacy)
    };
    let version = pick(&home, &args.version)?;
    version::write_file(&path, &version)?;
    println!("{} {version} → {}", style("✓").green(), path.display());
    if !args.global
        && let Some(dir) = path.parent()
    {
        // So `zem uninstall` knows the project uses it before it ever runs west.
        let _ = crate::store::uses::record(&home, dir, &version.to_string());
    }
    if !args.global
        && let Ok(cwd) = platform::canonicalize(&ctx.cwd)
        && path.parent() != Some(cwd.as_path())
    {
        println!(
            "  {} applies to every folder under {}; run `zem use` in a folder with its own {VERSION_FILE} to pin only that one",
            VERSION_FILE,
            path.parent().unwrap_or(Path::new(".")).display()
        );
    }

    if let Some(value) = version::env_value() {
        warn(format!(
            "{VERSION_ENV}={value} is set and takes precedence over {}",
            path.display()
        ));
    }
    if let Some(file) = legacy {
        let dir = path.parent().unwrap_or(Path::new("."));
        let names: Vec<String> = version::LEGACY_FILES
            .iter()
            .filter(|n| dir.join(n).is_file())
            .map(|n| n.to_string())
            .collect();
        warn(format!(
            "{} is a zem 0.5 project ({}); delete {} so zem can use {VERSION_FILE}",
            dir.display(),
            file.display(),
            names.join(" and ")
        ));
    }
    install(&home, &version, args.verbose).inspect_err(|_| {
        eprintln!(
            "{} {version} is pinned in {} but not installed; `zem install` retries",
            style("note:").bold(),
            path.display()
        );
    })?;
    if args.global
        && let Ok(Some(current)) = version::resolve(&ctx.cwd, &home)
        && current.source != version::Source::Global(path.clone())
    {
        println!(
            "  this folder uses {} ({})",
            current.version, current.source
        );
    }
    Ok(ExitCode::SUCCESS)
}

pub fn current(ctx: &Context, _args: CurrentArgs) -> Result<ExitCode> {
    let home = ZemHome::resolve()?;
    let resolved = version::require(&ctx.cwd, &home)?;
    println!("{} ({})", resolved.version, resolved.source);
    if !version::is_installed(&home, &resolved.version) {
        eprintln!("{} is not installed; run `zem install`", resolved.version);
    }
    Ok(ExitCode::SUCCESS)
}

pub fn list(ctx: &Context, args: ListArgs) -> Result<ExitCode> {
    let home = ZemHome::resolve()?;
    // The marker is a convenience: a folder with a broken or legacy setup still lists.
    let current = version::resolve(&ctx.cwd, &home)
        .ok()
        .flatten()
        .map(|r| r.version);
    let installed = version::installed(&home);

    let versions: Vec<ZephyrVersion> = if args.installed {
        installed.clone()
    } else {
        let list = tags::load(&home)?;
        if let Some(stale) = &list.stale {
            warn(stale);
        }
        list.releases
            .into_iter()
            .filter(|r| args.all || r.is_stable())
            .map(ZephyrVersion::Release)
            .collect()
    };
    if versions.is_empty() && args.installed {
        eprintln!("no Zephyr version is installed");
    }
    // A current release candidate or commit is not in the default list: add it.
    let mut versions = versions;
    if !args.installed
        && let Some(current) = &current
        && !versions.contains(current)
    {
        versions.push(current.clone());
        versions.sort_by(ZephyrVersion::cmp_newest_first);
    }
    let width = versions
        .iter()
        .map(|v| v.to_string().len())
        .max()
        .unwrap_or(0);
    for v in &versions {
        let mark = if current.as_ref() == Some(v) {
            "*"
        } else {
            " "
        };
        let name = v.to_string();
        let line = if installed.contains(v) {
            format!("{mark} {name:<width$}   installed")
        } else {
            format!("{mark} {name}")
        };
        println!("{}", line.trim_end());
    }
    Ok(ExitCode::SUCCESS)
}

pub(super) fn install(home: &ZemHome, version: &ZephyrVersion, verbose: bool) -> Result<()> {
    if version::is_installed(home, version) {
        return Ok(());
    }
    eprintln!("Installing Zephyr {version}");
    version_env::install(home, version, verbose)?;
    println!("{} Zephyr {version} installed", style("✓").green());
    Ok(())
}

pub fn install_version(ctx: &Context, args: InstallArgs) -> Result<ExitCode> {
    let home = ZemHome::resolve()?;
    let version = match &args.version {
        Some(spec) => pick(&home, spec)?,
        None => {
            let resolved = version::require(&ctx.cwd, &home)?;
            // So gc and uninstall know the project uses it before it ever runs west.
            if let Some(root) = resolved.project_root() {
                let _ = crate::store::uses::record(&home, root, &resolved.version.to_string());
            }
            resolved.version
        }
    };
    if version::is_installed(&home, &version) {
        println!("Zephyr {version} is already installed");
        return Ok(ExitCode::SUCCESS);
    }
    eprintln!("Installing Zephyr {version}");
    match version_env::install(&home, &version, args.verbose)? {
        InstallOutcome::AlreadyInstalled => println!("Zephyr {version} is already installed"),
        InstallOutcome::Installed => println!("{} Zephyr {version} installed", style("✓").green()),
    }
    Ok(ExitCode::SUCCESS)
}

pub fn uninstall_version(_ctx: &Context, args: UninstallArgs) -> Result<ExitCode> {
    let home = ZemHome::resolve()?;
    // Never a series or `latest`: what to delete is not guessed.
    let version =
        ZephyrVersion::parse(args.version.trim()).ok_or_else(|| ZemError::VersionInvalid {
            origin: "zem uninstall".to_string(),
            value: args.version.clone(),
        })?;
    if !home.version_dir(&version.to_string()).exists() {
        return Err(ZemError::VersionNotInstalled {
            version: version.to_string(),
        });
    }
    let users = version_env::users(&home, &version);
    if !users.is_empty() && !args.force {
        return Err(ZemError::VersionInUse {
            version: version.to_string(),
            users,
        });
    }
    version_env::uninstall(&home, &version)?;
    println!("{} Zephyr {version} removed", style("✓").green());
    Ok(ExitCode::SUCCESS)
}
