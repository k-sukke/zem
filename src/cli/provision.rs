//! Before `zem west build`: fetch what the board needs, with consent (design §7.2).
//!
//! On a terminal, a missing HAL or toolchain is shown and confirmed once (yes by default), with blobs
//! of HALs already here. Blobs of a HAL fetched just now are only known after fetching it, so
//! those are asked about per module afterwards (default no). Without a terminal nothing is
//! fetched: the build stops with the `zem board add` command to run. Missing blobs alone only
//! warn, since builds often do without them.

use std::io::IsTerminal;

use console::style;

use crate::error::{Result, ZemError};
use crate::session::Session;
use crate::version::blobs::{Accept, Ask, Candidate};
use crate::version::boards::{self, Needs};

fn interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

fn describe(needs: &Needs) -> Vec<String> {
    let mut lines = Vec::new();
    if !needs.hals.is_empty() {
        lines.push(format!("  HAL        {}", needs.hals.join(", ")));
    }
    if !needs.toolchains.is_empty() {
        lines.push(format!("  toolchain  {}", needs.toolchains.join(", ")));
    }
    for c in &needs.blobs {
        let licenses: Vec<String> = c.licenses.iter().map(|l| l.display().to_string()).collect();
        lines.push(format!(
            "  blobs      {} (license: {})",
            c.project,
            if licenses.is_empty() {
                "see its module.yml".to_string()
            } else {
                licenses.join(", ")
            }
        ));
    }
    lines
}

pub fn ask_blob_license(c: &Candidate) -> Result<bool> {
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

/// Make sure `board` builds in the session's version. A board zem cannot resolve is left to
/// west, which knows best why it cannot build it.
pub fn ensure_board(session: &mut Session, board: &str) -> Result<()> {
    let version = session.resolved.version.to_string();
    let target = match session
        .installed
        .resolve(board, session.resolved.project_root())
    {
        Ok(target) => target,
        Err(e) => {
            eprintln!(
                "{} zem cannot tell what {board} needs, so it fetches nothing for it: {e}",
                style("note:").cyan().bold()
            );
            return Ok(());
        }
    };
    let needs = session
        .installed
        .needs(&session.home, std::slice::from_ref(&target))?;
    if needs.is_empty() {
        return Ok(());
    }
    // Never suggest accepting licences nobody has seen: `zem board add` shows them and asks.
    let command = format!("zem board add {}", target.board);

    // Only blobs missing: builds often do without them, and declining is not remembered, so
    // asking again on every build (with Enter meaning yes) would wear the consent down.
    if needs.ready() {
        let names: Vec<&str> = needs.blobs.iter().map(|c| c.module.as_str()).collect();
        eprintln!(
            "{} blobs of {} are not fetched; if the build needs them, run `{command}`",
            style("warning:").yellow().bold(),
            names.join(", ")
        );
        return Ok(());
    }
    if !interactive() {
        return Err(ZemError::BoardNotReady {
            board: target.board.clone(),
            version,
            missing: describe(&needs).join("\n"),
            command,
        });
    }

    eprintln!("{} needs (Zephyr {version}):", target.board);
    for line in describe(&needs) {
        eprintln!("{line}");
    }
    let fetch = dialoguer::Confirm::with_theme(&dialoguer::theme::ColorfulTheme::default())
        .with_prompt("Fetch them now?")
        .default(true)
        .interact()
        .map_err(ZemError::Prompt)?;
    if !fetch {
        return Err(ZemError::BoardNotReady {
            board: target.board.clone(),
            version,
            missing: describe(&needs).join("\n"),
            command,
        });
    }
    // The blobs listed were part of the answer; any others (of new HALs) are asked about.
    let accept = Accept::Named(needs.blobs.iter().map(|c| c.module.clone()).collect());
    let mut ask = |c: &Candidate| ask_blob_license(c);
    let mut report = |what: &str| eprintln!("{} {what}", style("✓").green());
    let home = session.home.clone();
    let added = boards::add(
        &home,
        &mut session.installed,
        std::slice::from_ref(&target),
        &accept,
        Some(&mut ask as &mut Ask),
        &mut report,
        false,
    )?;
    if !added.declined.is_empty() {
        let names: Vec<&str> = added.declined.iter().map(|c| c.module.as_str()).collect();
        eprintln!(
            "{} blobs of {} not fetched; builds that need them fail",
            style("warning:").yellow().bold(),
            names.join(", ")
        );
    }
    Ok(())
}
