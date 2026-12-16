use std::io::IsTerminal;
use std::process::ExitCode;

use clap::Args;

use super::Context;
use crate::env::EnvBuilder;
use crate::env::shell::{self, ShellKind};
use crate::error::Result;
use crate::platform;
use crate::session::Session;

#[derive(Debug, Args)]
pub struct EnvArgs {
    /// Output syntax: bash, zsh, sh, fish, powershell, cmd or json (default: detected from
    /// $SHELL; PowerShell on Windows)
    #[arg(long, value_parser = parse_shell)]
    pub shell: Option<ShellKind>,

    /// Print the path of the activate script for that shell instead
    #[arg(long)]
    pub path: bool,
}

fn parse_shell(s: &str) -> std::result::Result<ShellKind, String> {
    s.parse()
}

pub fn run(ctx: &Context, args: EnvArgs) -> Result<ExitCode> {
    platform::ensure_supported("zem env")?;
    let session = Session::open(&ctx.cwd)?;
    let kind = args.shell.unwrap_or_else(|| {
        ShellKind::detect(
            platform::user_shell().as_deref().map(|p| p.as_os_str()),
            platform::Os::current(),
        )
    });
    if args.path {
        println!("{}", session.data.activate_path(kind).display());
        return Ok(ExitCode::SUCCESS);
    }
    let diff = shell::diff(&EnvBuilder::from_current(), &session.env());
    print!("{}", shell::render(&diff, kind));
    if std::io::stdout().is_terminal() && kind != ShellKind::Json {
        let hint = match kind {
            ShellKind::Fish => "zem env | source",
            ShellKind::PowerShell => {
                ". (zem env --path)  (it also decodes zem's UTF-8 output correctly)"
            }
            ShellKind::Cmd => "call the script `zem env --shell cmd --path` prints",
            _ => "eval \"$(zem env)\"",
        };
        eprintln!("# to apply: {hint}");
    }
    Ok(ExitCode::SUCCESS)
}
