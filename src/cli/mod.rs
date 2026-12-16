mod board;
pub mod build_board;
mod cache;
mod doctor;
mod env;
mod exec;
mod init;
mod provision;
mod sync;
mod version;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use crate::error::{Result, ZemError};

#[derive(Debug, Parser)]
#[command(name = "zem", version, about = "Zephyr Environment Manager")]
pub struct Cli {
    /// Run as if zem was started in DIR
    #[arg(long, global = true, value_name = "DIR")]
    pub project_dir: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Create zem.toml for a new project
    Init(init::InitArgs),
    /// Prepare the Zephyr workspace, Python environment and toolchain
    Sync(sync::SyncArgs),
    /// Run west (build, flash, debug, ...) in the project root inside the isolated
    /// environment of the project's Zephyr version; `build` first fetches what the board needs
    #[command(disable_help_flag = true)]
    West(exec::WestArgs),
    /// Print shell commands that activate the environment
    Env(env::EnvArgs),
    /// Run any command inside the isolated environment
    Run(exec::RunArgs),
    /// Start an interactive shell inside the isolated environment
    Shell(exec::ShellArgs),
    /// Inspect and clean up the shared stores in ZEM_HOME
    Cache(cache::CacheArgs),
    /// Check host tools and the project configuration
    Doctor(doctor::DoctorArgs),
    /// Pin the Zephyr version for this folder (writes .zephyr-version)
    Use(version::UseArgs),
    /// Show the Zephyr version used here and where it comes from
    Current(version::CurrentArgs),
    /// List Zephyr releases
    List(version::ListArgs),
    /// Install a Zephyr version: workspace, Python environment and SDK
    Install(version::InstallArgs),
    /// Remove an installed Zephyr version
    Uninstall(version::UninstallArgs),
    /// Add boards to the Zephyr version used here, or list its boards
    Board(board::BoardArgs),
}

pub struct Context {
    pub cwd: PathBuf,
}

pub fn run() -> Result<ExitCode> {
    let cli = Cli::parse();
    let cwd = match cli.project_dir {
        Some(dir) => dir,
        None => std::env::current_dir().map_err(ZemError::io("."))?,
    };
    let ctx = Context { cwd };

    match cli.command {
        Command::Init(args) => init::run(&ctx, args),
        Command::Sync(args) => sync::run(&ctx, args),
        Command::West(args) => exec::west(&ctx, args),
        Command::Env(args) => env::run(&ctx, args),
        Command::Run(args) => exec::run(&ctx, args),
        Command::Shell(args) => exec::shell(&ctx, args),
        Command::Cache(args) => cache::run(args),
        Command::Doctor(args) => doctor::run(&ctx, args),
        Command::Use(args) => version::use_version(&ctx, args),
        Command::Current(args) => version::current(&ctx, args),
        Command::List(args) => version::list(&ctx, args),
        Command::Install(args) => version::install_version(&ctx, args),
        Command::Uninstall(args) => version::uninstall_version(&ctx, args),
        Command::Board(args) => board::run(&ctx, args),
    }
}
