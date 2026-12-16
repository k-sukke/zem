//! `zem board add` / `zem board list`: the boards of the Zephyr version used here.

use std::io::IsTerminal;
use std::process::ExitCode;

use clap::{Args, Subcommand};
use console::style;

use super::Context;
use crate::error::{Result, ZemError};
use crate::home::ZemHome;
use crate::sync::blobs::{Accept, Ask, Candidate};
use crate::version::boards::{self, BoardStatus, Installed};
use crate::version::{self, Resolved};

#[derive(Debug, Args)]
pub struct BoardArgs {
    #[command(subcommand)]
    pub command: BoardCommand,
}

#[derive(Debug, Subcommand)]
pub enum BoardCommand {
    /// Fetch what boards need: their HALs (with Python packages), toolchains and blobs
    Add(AddArgs),
    /// Boards that build with this Zephyr version as it is (or, with --all, every board)
    List(ListArgs),
}

#[derive(Debug, Args)]
pub struct AddArgs {
    /// Board names as `west build -b` takes them
    #[arg(required = true, value_name = "BOARD")]
    pub boards: Vec<String>,

    /// Accept the licenses of binary blobs without asking, for all modules or the listed ones
    /// (`--accept-blobs=hal_espressif`). Not saved.
    #[arg(
        long,
        value_name = "MODULE",
        num_args = 0..,
        value_delimiter = ',',
        require_equals = true
    )]
    pub accept_blobs: Option<Vec<String>>,

    /// Stream the output of west and uv instead of only logging it
    #[arg(short, long)]
    pub verbose: bool,
}

#[derive(Debug, Args)]
pub struct ListArgs {
    /// Every board of this Zephyr version, with what it still needs
    #[arg(long)]
    pub all: bool,

    /// Only boards whose name, SoC or vendor directory contains this
    pub filter: Option<String>,
}

pub fn run(ctx: &Context, args: BoardArgs) -> Result<ExitCode> {
    match args.command {
        BoardCommand::Add(args) => add(ctx, args),
        BoardCommand::List(args) => list(ctx, args),
    }
}

fn open(ctx: &Context, home: &ZemHome) -> Result<(Resolved, Installed)> {
    let resolved = version::require(&ctx.cwd, home)?;
    let installed = Installed::open(home, &resolved.version)?;
    Ok((resolved, installed))
}

fn ask_blob_license(c: &Candidate) -> Result<bool> {
    eprintln!("  {} has binary blobs", style(&c.project).bold());
    if let Some(description) = &c.description {
        eprintln!("  {description}");
    }
    for license in &c.licenses {
        eprintln!("  license: {}", license.display());
    }
    dialoguer::Confirm::with_theme(&dialoguer::theme::ColorfulTheme::default())
        .with_prompt(format!(
            "Accept the license and fetch the blobs of {}?",
            c.project
        ))
        .default(false)
        .interact()
        .map_err(ZemError::Prompt)
}

fn add(ctx: &Context, args: AddArgs) -> Result<ExitCode> {
    let home = ZemHome::resolve()?;
    let (resolved, mut installed) = open(ctx, &home)?;
    let targets = args
        .boards
        .iter()
        .map(|b| installed.resolve(b, resolved.project_root()))
        .collect::<Result<Vec<_>>>()?;

    let interactive = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    let mut ask = |c: &Candidate| ask_blob_license(c);
    let mut report = |what: &str| eprintln!("{} {what}", style("✓").green());
    let added = boards::add(
        &home,
        &mut installed,
        &targets,
        &Accept::from_flag(args.accept_blobs),
        interactive.then_some(&mut ask as &mut Ask),
        &mut report,
        args.verbose,
    )?;

    if !added.declined.is_empty() {
        let names: Vec<&str> = added.declined.iter().map(|c| c.module.as_str()).collect();
        eprintln!(
            "{} blobs of {} not fetched; builds that need them fail. Accept with `zem board add {} --accept-blobs`",
            style("warning:").yellow().bold(),
            names.join(", "),
            args.boards.join(" ")
        );
    }
    for t in &targets {
        println!(
            "{} {} ready with Zephyr {} ({} / {})",
            style("✓").green(),
            t.board,
            resolved.version,
            t.soc,
            t.arch
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn list(ctx: &Context, args: ListArgs) -> Result<ExitCode> {
    let home = ZemHome::resolve()?;
    let (resolved, installed) = open(ctx, &home)?;
    let rows = boards::list(
        &home,
        &installed,
        resolved.project_root(),
        args.filter.as_deref(),
    )?;
    let rows: Vec<_> = rows
        .into_iter()
        .filter(|r| args.all || r.status == BoardStatus::Ready)
        .collect();
    if rows.is_empty() {
        if args.all {
            eprintln!("no board matches in Zephyr {}", resolved.version);
        } else {
            eprintln!(
                "no board is ready in Zephyr {} yet: `zem board add <board>` (find one with `zem board list --all <name>`)",
                resolved.version
            );
        }
        return Ok(ExitCode::SUCCESS);
    }
    let width = rows.iter().map(|r| r.target.len()).max().unwrap_or(0);
    for r in &rows {
        let status = match &r.status {
            BoardStatus::Ready => "ready".to_string(),
            BoardStatus::Needs(what) => format!("needs {}", what.join(", ")),
            BoardStatus::Unsupported(why) => format!("- {why}"),
        };
        if args.all {
            println!("{:<width$}  {status}", r.target);
        } else {
            println!("{}", r.target);
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Debug, Parser)]
    struct Cli {
        #[command(subcommand)]
        command: BoardCommand,
    }

    fn add(args: &[&str]) -> AddArgs {
        match Cli::parse_from(["board", "add"].iter().chain(args)).command {
            BoardCommand::Add(a) => a,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn accept_blobs_never_takes_a_board() {
        let a = add(&["--accept-blobs", "xiao_esp32c3"]);
        assert_eq!(a.boards, ["xiao_esp32c3"]);
        assert_eq!(a.accept_blobs, Some(vec![]));
        let a = add(&["xiao_esp32c3", "--accept-blobs=hal_espressif,hal_x"]);
        assert_eq!(
            a.accept_blobs,
            Some(vec!["hal_espressif".into(), "hal_x".into()])
        );
        assert_eq!(add(&["a", "b"]).accept_blobs, None);
    }
}
