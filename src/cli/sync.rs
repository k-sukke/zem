use std::io::IsTerminal;
use std::process::ExitCode;

use clap::Args;
use console::style;

use super::Context;
use crate::config;
use crate::error::Result;
use crate::home::ZemHome;
use crate::sync::{self, Accept, SyncOptions};

#[derive(Debug, Args)]
pub struct SyncArgs {
    /// Show what would be created or reused without changing anything
    #[arg(long)]
    pub dry_run: bool,

    /// Stream the output of west and uv instead of only logging it
    #[arg(short, long)]
    pub verbose: bool,

    /// Resolve west.yml's branches and tags again, and re-run `west update` and blob fetching
    #[arg(long, conflicts_with = "locked")]
    pub update: bool,

    /// Accept the licenses of binary blobs without asking, for all modules or the listed ones
    /// (`--accept-blobs=hal_espressif`). Not saved: pass it on every sync that needs it (CI).
    #[arg(long, value_name = "MODULE", num_args = 0.., value_delimiter = ',')]
    pub accept_blobs: Option<Vec<String>>,

    /// Require zem.lock to exist and match exactly; never modify it (for CI)
    #[arg(long)]
    pub locked: bool,
}

pub fn run(ctx: &Context, args: SyncArgs) -> Result<ExitCode> {
    let loaded = config::load(&ctx.cwd)?;
    let home = ZemHome::resolve()?;
    let plan = sync::plan(&loaded, &home)?;

    for warning in &plan.warnings {
        eprintln!("{} {warning}", style("warning:").yellow().bold());
    }
    println!("{}", style("Sync plan").bold());
    print!("{}", plan.render());

    if args.dry_run {
        return Ok(ExitCode::SUCCESS);
    }
    println!();
    let opts = SyncOptions {
        verbose: args.verbose,
        update: args.update,
        locked: args.locked,
        accept_blobs: Accept::from_flag(args.accept_blobs),
        interactive: std::io::stdin().is_terminal() && std::io::stderr().is_terminal(),
    };
    let state = sync::run(&loaded, &home, &plan, &opts)?;
    println!(
        "\n{} {} is ready for {}",
        style("✓").green().bold(),
        plan.project.name(),
        state.boards().collect::<Vec<_>>().join(", ")
    );
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        args: SyncArgs,
    }

    fn accept(argv: &[&str]) -> Accept {
        let cli = Cli::parse_from(std::iter::once("sync").chain(argv.iter().copied()));
        Accept::from_flag(cli.args.accept_blobs)
    }

    #[test]
    fn accept_blobs_flag_forms() {
        assert_eq!(accept(&[]), Accept::Nothing);
        assert_eq!(accept(&["--accept-blobs"]), Accept::All);
        assert_eq!(accept(&["--accept-blobs", "--update"]), Accept::All);
        assert_eq!(
            accept(&["--accept-blobs=hal_espressif,hal_nxp"]),
            Accept::Named(vec!["hal_espressif".into(), "hal_nxp".into()])
        );
    }
}
