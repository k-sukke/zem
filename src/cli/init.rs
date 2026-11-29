use std::fs;
use std::io::IsTerminal;
use std::path::Path;
use std::process::ExitCode;

use clap::Args;
use console::style;
use dialoguer::{Input, Select, theme::ColorfulTheme};

use super::Context;
use crate::board::{ResolvedTarget, board_yml};
use crate::config::{self, CONFIG_FILE_NAME, InitParams, Isolation, MANIFEST_FILE_NAME};
use crate::env::EnvBuilder;
use crate::error::{Result, ZemError};
use crate::home::ZemHome;
use crate::manifest::template as west_template;
use crate::process::Runner;
use crate::project;
use crate::store::zephyr_index;
use crate::vendor;

pub const DEFAULT_ZEPHYR_VERSION: &str = "v4.2.0";
const GITIGNORE_ENTRIES: &[&str] = &["build/"];

#[derive(Debug, Args)]
pub struct InitArgs {
    /// Name of the hello world app's CMake project (defaults to the directory name)
    #[arg(long)]
    pub name: Option<String>,

    /// Zephyr board, e.g. esp32s3_devkitc/esp32s3/procpu or esp32c3_devkitm
    #[arg(long)]
    pub board: Option<String>,

    /// Zephyr release tag (v4.0 or later), branch or commit SHA for the new west.yml
    #[arg(long, value_name = "REV")]
    pub zephyr_version: Option<String>,

    /// Do not fetch Zephyr's board metadata; the new west.yml then imports no modules
    #[arg(long)]
    pub offline: bool,

    /// Never prompt; use defaults for anything not given
    #[arg(short = 'y', long)]
    pub yes: bool,

    /// Overwrite an existing zem.toml (west.yml is never overwritten)
    #[arg(long)]
    pub force: bool,
}

pub fn run(ctx: &Context, args: InitArgs) -> Result<ExitCode> {
    let root = &ctx.cwd;
    fs::create_dir_all(root).map_err(ZemError::io(root))?;
    project::ensure_not_home(root)?;

    let path = root.join(CONFIG_FILE_NAME);
    if path.exists() && !args.force {
        return Err(ZemError::AlreadyExists(path));
    }
    let west_yml = root.join(MANIFEST_FILE_NAME);
    let has_manifest = west_yml.exists();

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

    let board_input = match args.board {
        Some(board) => board,
        None if interactive => prompt_board(&theme)?,
        None => return Err(ZemError::MissingArgument("--board")),
    };
    let board = board_input.trim();

    // An existing west.yml (an existing west project adopting zem) stays as it is.
    let mut manifest_text = None;
    let mut target = None;
    if has_manifest && args.zephyr_version.is_some() {
        eprintln!(
            "{} --zephyr-version is ignored: {} exists and names Zephyr's revision",
            style("warning:").yellow().bold(),
            MANIFEST_FILE_NAME
        );
    }
    if !has_manifest {
        let zephyr_version = match args.zephyr_version {
            Some(v) => v,
            None if interactive => Input::with_theme(&theme)
                .with_prompt("Zephyr version")
                .default(DEFAULT_ZEPHYR_VERSION.to_string())
                .interact_text()
                .map_err(ZemError::Prompt)?,
            None => DEFAULT_ZEPHYR_VERSION.to_string(),
        };
        let zephyr_version = zephyr_version.trim().to_string();
        config::check_zephyr_revision(&zephyr_version).map_err(|problem| {
            ZemError::ConfigInvalid {
                problems: vec![problem],
            }
        })?;
        target = if args.offline {
            None
        } else {
            lookup_board(root, board, &zephyr_version)
        };
        let modules = target.as_ref().map(|t| t.hal_modules.clone());
        manifest_text = Some(west_template::render(&zephyr_version, modules.as_deref()));
    }
    let blobs: Vec<String> = target
        .as_ref()
        .map(|t| {
            t.vendor
                .blob_modules
                .iter()
                .filter(|m| t.hal_modules.iter().any(|h| h == *m))
                .map(|m| m.to_string())
                .collect()
        })
        .unwrap_or_default();
    let text = config::render(&InitParams {
        board,
        blobs: &blobs,
    });
    let parsed = config::parse(&path, &text)?;
    config::validate(&parsed)?;

    fs::write(&path, &text).map_err(ZemError::io(&path))?;
    if let Some(manifest) = &manifest_text {
        fs::write(&west_yml, manifest).map_err(ZemError::io(&west_yml))?;
    }
    update_gitignore(root, GITIGNORE_ENTRIES)?;
    let scaffolded = scaffold_app(root, &name)?;

    println!("{} {}", style("Created").green().bold(), path.display());
    if manifest_text.is_some() {
        println!("{} {}", style("Created").green().bold(), west_yml.display());
    } else {
        println!(
            "{} {} (kept as it is)",
            style("Using").green().bold(),
            west_yml.display()
        );
    }
    if scaffolded {
        println!(
            "{} hello world app in {}",
            style("Created").green().bold(),
            root.display()
        );
    }
    match &target {
        Some(t) => println!(
            "  board    {} ({} / {})\n  modules  {}",
            t.board,
            t.soc,
            t.arch,
            if t.hal_modules.is_empty() {
                "none".to_string()
            } else {
                t.hal_modules.join(", ")
            }
        ),
        None => println!(
            "  board  {board}\n  target looked up in the Zephyr tree by `zem sync` (supported SoCs: {})",
            vendor::supported()
        ),
    }
    if has_manifest {
        eprintln!(
            "{} list the modules whose binary blobs you accept in [blobs].accept of {}",
            style("note:").cyan().bold(),
            CONFIG_FILE_NAME
        );
    } else if target.is_none() && !args.offline {
        eprintln!(
            "{} west.yml imports no modules of Zephyr; add the board's HAL to it before `zem sync`",
            style("warning:").yellow().bold()
        );
    }
    println!(
        "\nNext: run {} to set up the environment.",
        style("zem sync").cyan()
    );
    Ok(ExitCode::SUCCESS)
}

/// Resolve `board` in Zephyr's board metadata at `revision`, to learn its modules. Any failure
/// (offline, unknown board, unsupported SoC) is a warning: sync resolves the board again.
fn lookup_board(root: &Path, board: &str, revision: &str) -> Option<ResolvedTarget> {
    let warn = |what: String| {
        eprintln!("{} {what}", style("warning:").yellow().bold());
        None
    };
    let home = match ZemHome::resolve() {
        Ok(home) => home,
        Err(e) => return warn(format!("cannot look up the board: {e}")),
    };
    eprintln!(
        "{} {board} in Zephyr {revision}",
        style("Looking up").cyan().bold()
    );
    let mut env = EnvBuilder::from_current();
    env.sanitize(&[], Isolation::Denylist);
    let env = env.without_git_repository(&[]);
    let (index, _index_lock) = match Runner::new(None, false).and_then(|runner| {
        zephyr_index::ensure(&home, &env, &runner, &west_template::zephyr_url(), revision)
    }) {
        // Held until the board is resolved.
        Ok(index) => index,
        Err(e) => {
            return warn(format!(
                "could not fetch Zephyr {revision}'s board metadata: {e}"
            ));
        }
    };
    let roots: Vec<_> = board_yml::defines_boards(root)
        .then(|| root.to_path_buf())
        .into_iter()
        .collect();
    match board_yml::resolve(&index, &roots, board, revision) {
        Ok(target) => Some(target),
        Err(e) => warn(format!("{e}")),
    }
}

fn prompt_board(theme: &ColorfulTheme) -> Result<String> {
    let boards: Vec<_> = vendor::known_boards().collect();
    let mut items: Vec<String> = boards
        .iter()
        .map(|b| format!("{:<20} {}", b.name, b.description))
        .collect();
    items.push("Other (type a board name)".to_string());

    let choice = Select::with_theme(theme)
        .with_prompt("Target board")
        .items(&items)
        .default(0)
        .interact()
        .map_err(ZemError::Prompt)?;

    match boards.get(choice) {
        Some(board) => Ok(board.name.to_string()),
        None => Input::with_theme(theme)
            .with_prompt("Board name")
            .interact_text()
            .map_err(ZemError::Prompt),
    }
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
    for (rel, contents) in config::app_template::files(name) {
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
