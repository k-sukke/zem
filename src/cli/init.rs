//! `zem init`: a hello world app pinned to a Zephyr version.

use std::fs;
use std::io::IsTerminal;
use std::path::Path;
use std::process::ExitCode;

use clap::Args;
use console::style;
use dialoguer::{Input, theme::ColorfulTheme};

use super::Context;
use crate::error::{Result, ZemError};
use crate::home::ZemHome;
use crate::project;
use crate::version::{self, VERSION_FILE};

const GITIGNORE_ENTRIES: &[&str] = &["build/"];

#[derive(Debug, Args)]
pub struct InitArgs {
    /// Zephyr version, as `zem use` takes it (default: the newest release)
    pub version: Option<String>,

    /// Name of the hello world app's CMake project (defaults to the directory name)
    #[arg(long)]
    pub name: Option<String>,

    /// Never prompt; use defaults for anything not given
    #[arg(short = 'y', long)]
    pub yes: bool,

    /// Replace an existing .zephyr-version
    #[arg(long)]
    pub force: bool,

    /// Write the files only; `zem install` sets the version up later
    #[arg(long)]
    pub no_install: bool,

    /// Show every command zem runs and its output
    #[arg(short, long)]
    pub verbose: bool,
}

pub fn run(ctx: &Context, args: InitArgs) -> Result<ExitCode> {
    let root = &ctx.cwd;
    fs::create_dir_all(root).map_err(ZemError::io(root))?;
    project::ensure_not_home(root)?;
    let root = crate::platform::canonicalize(root).map_err(ZemError::io(root))?;
    let root = root.as_path();

    let path = root.join(VERSION_FILE);
    if path.exists() && !args.force {
        return Err(ZemError::AlreadyExists(path));
    }
    if let Some(file) = version::LEGACY_FILES
        .iter()
        .map(|n| root.join(n))
        .find(|p| p.is_file())
    {
        return Err(ZemError::LegacyProject {
            root: root.to_path_buf(),
            file,
        });
    }

    let interactive =
        !args.yes && std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let theme = ColorfulTheme::default();
    let default_name = default_project_name(root);
    let name = match args.name {
        Some(name) => name,
        None if interactive => Input::with_theme(&theme)
            .with_prompt("Project name")
            .default(default_name)
            .interact_text()
            .map_err(ZemError::Prompt)?,
        None => default_name,
    };
    let spec = match args.version {
        Some(spec) => spec,
        None if interactive => Input::with_theme(&theme)
            .with_prompt("Zephyr version (4.2, v4.2.0, latest, ...)")
            .default("latest".to_string())
            .interact_text()
            .map_err(ZemError::Prompt)?,
        None => "latest".to_string(),
    };

    let home = ZemHome::resolve()?;
    let version = super::version::pick(&home, spec.trim())?;
    let scaffolded = scaffold_app(root, &name)?;
    version::write_file(&path, &version)?;
    update_gitignore(root, GITIGNORE_ENTRIES)?;
    let _ = crate::store::uses::record(&home, root, &version.to_string());

    if scaffolded {
        println!(
            "{} hello world app in {}",
            style("Created").green().bold(),
            root.display()
        );
    }
    println!("{} {version} → {}", style("✓").green(), path.display());
    if args.no_install {
        println!("\nNext: run {} to set it up.", style("zem install").cyan());
        return Ok(ExitCode::SUCCESS);
    }
    super::version::install(&home, &version, args.verbose).inspect_err(|_| {
        eprintln!(
            "{} {version} is pinned in {} but not installed; `zem install` retries",
            style("note:").bold(),
            path.display()
        );
    })?;
    println!(
        "\nNext: {} (zem fetches what the board needs first)",
        style("zem west build -b <board>").cyan()
    );
    Ok(ExitCode::SUCCESS)
}

fn default_project_name(root: &Path) -> String {
    let name: String = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() || name.chars().all(|c| c == '_') {
        "app".to_string()
    } else {
        name
    }
}

/// Write the hello-world app unless the directory already has a CMake project.
fn scaffold_app(app_dir: &Path, name: &str) -> Result<bool> {
    if app_dir.join("CMakeLists.txt").exists() {
        return Ok(false);
    }
    for (rel, contents) in super::app_template::files(name) {
        let file = app_dir.join(rel);
        if file.exists() {
            continue;
        }
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent).map_err(ZemError::io(parent))?;
        }
        fs::write(&file, contents).map_err(ZemError::io(&file))?;
    }
    Ok(true)
}

fn update_gitignore(root: &Path, entries: &[&str]) -> Result<()> {
    let path = root.join(".gitignore");
    let existing = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(ZemError::io(&path)(e)),
    };
    let updated = with_gitignore_entries(&existing, entries);
    if updated != existing {
        fs::write(&path, updated).map_err(ZemError::io(&path))?;
    }
    Ok(())
}

fn with_gitignore_entries(existing: &str, entries: &[&str]) -> String {
    let normalize = |line: &str| line.trim().trim_matches('/').to_string();
    let present: Vec<String> = existing.lines().map(normalize).collect();
    let missing: Vec<&str> = entries
        .iter()
        .copied()
        .filter(|e| !present.contains(&normalize(e)))
        .collect();
    if missing.is_empty() {
        return existing.to_string();
    }
    let mut out = existing.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    for entry in missing {
        out.push_str(entry);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gitignore_appends_missing_entries_once() {
        assert_eq!(with_gitignore_entries("", &["build/"]), "build/\n");
        assert_eq!(
            with_gitignore_entries("target", &["build/"]),
            "target\nbuild/\n"
        );
        assert_eq!(with_gitignore_entries("/build\n", &["build/"]), "/build\n");
        assert_eq!(with_gitignore_entries("build\n", &["build/"]), "build\n");
    }

    #[test]
    fn project_name_from_directory() {
        assert_eq!(default_project_name(Path::new("/x/my app")), "my_app");
        assert_eq!(default_project_name(Path::new("/")), "app");
    }
}
