use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use console::style;

use super::Context;
use crate::error::{Result, ZemError};
use crate::fsutil;
use crate::platform;
use crate::process::display_command;
use crate::project::activate;
use crate::session::Session;

#[derive(Debug, Args)]
pub struct WestArgs {
    /// west arguments, e.g. `build`, `flash -r uf2` or `espressif monitor`
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub args: Vec<String>,
}

#[derive(Debug, Args)]
pub struct RunArgs {
    /// Command and its arguments
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
    pub command: Vec<String>,
}

#[derive(Debug, Args)]
pub struct ShellArgs {
    /// Shell to start (default: $SHELL; PowerShell on Windows)
    #[arg(long)]
    pub shell: Option<PathBuf>,
}

/// Set inside `zem shell` to the project root, to refuse nesting.
pub const ZEM_SHELL_ENV: &str = "ZEM_SHELL";

fn open(ctx: &Context, command: &'static str) -> Result<Session> {
    platform::ensure_supported(command)?;
    Session::open(&ctx.cwd)
}

fn hand_over(cmd: std::process::Command) -> Result<ExitCode> {
    eprintln!("{}", style(format!("$ {}", display_command(&cmd))).dim());
    Err(platform::run_replacing(cmd))
}

/// West commands that change which projects a version's workspace has. zem owns them: the
/// workspace is shared with every project on the same Zephyr version.
const MANAGED_WEST_COMMANDS: &[&str] = &["update", "init"];

/// The west command in `args`, after west's own options (`-v`, `-z <base>`, ...).
fn west_command(args: &[String]) -> Option<&str> {
    west_command_index(args).map(|i| args[i].as_str())
}

fn west_command_index(args: &[String]) -> Option<usize> {
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-z" | "--zephyr-base" => i += 1,
            a if a.starts_with('-') => {}
            _ => return Some(i),
        }
        i += 1;
    }
    None
}

pub fn west(ctx: &Context, args: WestArgs) -> Result<ExitCode> {
    let help = args.args.iter().any(|a| a == "-h" || a == "--help");
    if let Some(command) = west_command(&args.args).filter(|c| MANAGED_WEST_COMMANDS.contains(c))
        && !help
    {
        return Err(ZemError::WestManaged(command.to_string()));
    }
    platform::ensure_supported("zem west")?;
    let mut session = Session::load(&ctx.cwd)?;
    // Only `zem west build` is checked: `zem run` and `zem shell` run whatever the user
    // types, and the other west commands take no board. The board is read before preparing,
    // which may drop the CMake cache that names it.
    let board = west_command_index(&args.args)
        .filter(|&i| args.args[i] == "build")
        .and_then(|i| {
            super::build_board::board_for_build(
                &args.args[i + 1..],
                session.root(),
                &session.build_dir(),
            )
        });
    session.prepare()?;
    if let Some(board) = board {
        super::provision::ensure_board(&mut session, &board)?;
    }
    let env = session.env().without_git_repository(&[]);
    let mut cmd = session.west_command(&env);
    cmd.args(&args.args);
    hand_over(cmd)
}

pub fn shell(ctx: &Context, args: ShellArgs) -> Result<ExitCode> {
    platform::ensure_supported("zem shell")?;
    if let Some(active) = std::env::var_os(ZEM_SHELL_ENV).filter(|v| !v.is_empty()) {
        return Err(ZemError::NestedShell(PathBuf::from(active)));
    }
    let session = Session::open(&ctx.cwd)?;
    let program = args
        .shell
        .or_else(platform::user_shell)
        .unwrap_or_else(platform::fallback_shell);
    let exe = std::env::current_exe().map_err(ZemError::io("zem"))?;
    let root = session.root();
    let name = session.data.name();
    let prompt = format!("(zem:{name}) ");
    let rc_dir = session.data.shell_dir();

    let mut env = session.env();
    env.set(ZEM_SHELL_ENV, root);
    let mut args: Vec<OsString> = Vec::new();
    let stem = program
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase);
    match stem.as_deref() {
        Some("zsh") => {
            let dir = rc_dir.join("zsh");
            fsutil::atomic_write(
                &dir.join(".zshenv"),
                activate::render_zshenv(&dir).as_bytes(),
            )?;
            fsutil::atomic_write(
                &dir.join(".zshrc"),
                activate::render_zshrc(root, &exe, &prompt).as_bytes(),
            )?;
            let user_dir = std::env::var_os("ZDOTDIR")
                .filter(|v| !v.is_empty())
                .or_else(|| platform::home_dir().map(OsString::from))
                .unwrap_or_default();
            env.set("ZEM_USER_ZDOTDIR", user_dir);
            env.set("ZDOTDIR", &dir);
        }
        Some("bash") => {
            let rc = rc_dir.join("bashrc");
            fsutil::atomic_write(&rc, activate::render_bashrc(root, &exe, &prompt).as_bytes())?;
            args.extend(["--rcfile".into(), rc.into(), "-i".into()]);
        }
        Some("fish") => {
            args.extend(["-C".into(), activate::fish_init_command(root, &exe).into()]);
        }
        Some("pwsh" | "powershell") => {
            let script = activate::powershell_init_command(root, &exe, &prompt);
            args.extend([
                "-NoLogo".into(),
                "-NoExit".into(),
                "-EncodedCommand".into(),
                activate::powershell_encode(&script).into(),
            ]);
        }
        Some("cmd") => {
            let current = std::env::var("PROMPT").unwrap_or_else(|_| "$P$G".into());
            env.set("PROMPT", format!("{prompt}{current}"));
        }
        _ => {}
    }
    let mut cmd = env.command(&program);
    cmd.args(args);
    eprintln!(
        "{} {name} (Zephyr {}); run `exit` to leave",
        style("entering the zem environment for").dim(),
        session.resolved.version
    );
    hand_over(cmd)
}

pub fn run(ctx: &Context, args: RunArgs) -> Result<ExitCode> {
    let session = open(ctx, "zem run")?;
    let env = session.env();
    let (program, rest) = args
        .command
        .split_first()
        .ok_or(ZemError::MissingArgument("command"))?;
    let program = session.resolve_program(&env, program)?;
    let mut cmd = env.command(program);
    cmd.args(rest.iter().map(OsString::from));
    hand_over(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn finds_the_west_command_after_global_options() {
        assert_eq!(west_command(&args(&["update"])), Some("update"));
        assert_eq!(west_command(&args(&["-v", "update", "-k"])), Some("update"));
        assert_eq!(
            west_command(&args(&["-z", "/z", "build", "-p"])),
            Some("build")
        );
        assert_eq!(west_command(&args(&["--help"])), None);
    }
}
