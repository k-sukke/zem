use std::path::Path;

use super::{Check, Report, Status};
use crate::config::{self, LoadedConfig};
use crate::home::ZemHome;
use crate::platform::{self, Os, SerialAccess};
use crate::store::uv::UV_VERSION;
use crate::tools::{self, MIN_CMAKE, Probe, ToolSpec};
use crate::{serial, session, sync, vendor};

/// Besides these, every vendor profile adds the notable variables of its own SDK.
const CONFLICTING_VARS: &[&str] = &[
    "ZEPHYR_BASE",
    "ZEPHYR_SDK_INSTALL_DIR",
    "ZEPHYR_TOOLCHAIN_VARIANT",
    "VIRTUAL_ENV",
    "CONDA_PREFIX",
    "PYTHONPATH",
    "PYTHONHOME",
];

const SYNCED_FOLDER_MARKERS: &[&str] = &["mobile documents", "onedrive", "dropbox", "google drive"];

pub fn collect(cwd: &Path) -> Report {
    let project = config::load(cwd);
    let venv_build_tools = project
        .as_ref()
        .map(|p| p.config.python.build_tools == crate::config::BuildTools::Venv)
        .unwrap_or(true);
    let home = ZemHome::resolve().ok();

    Report {
        sections: vec![
            ("Host", host_checks()),
            ("Required tools", required_tool_checks(home.as_ref())),
            ("Build tools", build_tool_checks(venv_build_tools)),
            ("Environment", environment_checks()),
            ("Project", project_checks(project)),
            ("Flash", flash_checks(cwd)),
        ],
    }
}

/// Runners of the project's last build; nothing before it is built.
fn flash_checks(cwd: &Path) -> Vec<Check> {
    let Ok(session) = crate::session::Session::load(cwd) else {
        return Vec::new();
    };
    let build_dir = session.build_dir();
    match crate::cli::build_board::cached_board(&build_dir.join("CMakeCache.txt")) {
        Some(board) if !board.is_empty() => {
            super::flash::checks(&build_dir, &board, &session.env())
        }
        _ => Vec::new(),
    }
}

fn host_checks() -> Vec<Check> {
    let os = Os::current();
    let mut checks = vec![if os.runs_environments() {
        Check::new(
            Status::Ok,
            "OS",
            format!("{} ({})", os.name(), platform::arch_name()),
        )
    } else {
        Check::new(
            Status::Warn,
            "OS",
            format!(
                "{} ({}): sync/build/flash are not supported",
                os.name(),
                platform::arch_name()
            ),
        )
    }];

    checks.push(match ZemHome::resolve() {
        Ok(home) => {
            let path = home.root().display().to_string();
            let lower = path.to_lowercase();
            let state = if home.root().is_dir() {
                "exists"
            } else {
                "will be created"
            };
            if SYNCED_FOLDER_MARKERS.iter().any(|m| lower.contains(m)) {
                Check::new(Status::Warn, "ZEM_HOME", format!("{path} ({state})")).hint(Some(
                    "synced folders break file locks and are slow; set ZEM_HOME to a local path",
                ))
            } else {
                Check::new(Status::Ok, "ZEM_HOME", format!("{path} ({state})"))
            }
        }
        Err(err) => Check::new(Status::Fail, "ZEM_HOME", err.to_string()),
    });
    checks.extend(long_path_checks(os));
    checks
}

const ENABLE_LONG_PATHS: &str = "New-ItemProperty -Path HKLM:\\SYSTEM\\CurrentControlSet\\Control\\FileSystem -Name LongPathsEnabled -Value 1 -PropertyType DWORD -Force";
const GIT_LONG_PATHS: &str = "git config --global core.longpaths true";

/// Zephyr modules and build trees nest deeply under ZEM_HOME; on Windows both the OS and git
/// stop at 260 characters unless told otherwise.
fn long_path_checks(os: Os) -> Vec<Check> {
    if os != Os::Windows {
        return Vec::new();
    }
    let mut checks = Vec::new();
    match platform::long_paths_enabled() {
        Some(true) => checks.push(Check::new(Status::Ok, "long paths", "enabled")),
        Some(false) => checks.push(
            Check::new(
                Status::Warn,
                "long paths",
                "disabled; builds can fail on paths over 260 characters",
            )
            .hint(Some(format!(
                "in an administrator PowerShell: {ENABLE_LONG_PATHS}"
            ))),
        ),
        None => {}
    }
    if tools::probe(&tools::GIT).is_some() {
        checks.push(if git_long_paths() {
            Check::new(Status::Ok, "git long paths", "core.longpaths = true")
        } else {
            Check::new(
                Status::Warn,
                "git long paths",
                "core.longpaths is not set; deep Zephyr modules can fail to check out",
            )
            .hint(Some(GIT_LONG_PATHS))
            .fix(GIT_LONG_PATHS)
        });
    }
    checks
}

fn git_long_paths() -> bool {
    std::process::Command::new("git")
        .args(["config", "--get", "--type=bool", "core.longpaths"])
        .output()
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "true")
}

fn describe(probe: &Probe) -> String {
    match probe.version {
        Some(v) => format!("{v} ({})", probe.path.display()),
        None => format!("unknown version ({})", probe.path.display()),
    }
}

fn missing(status: Status, spec: &ToolSpec, detail: &str) -> Check {
    Check::new(status, spec.name, detail).install(platform::install_hint(spec.name))
}

fn required_tool_checks(home: Option<&ZemHome>) -> Vec<Check> {
    let git = match tools::probe(&tools::GIT) {
        Some(p) => Check::new(Status::Ok, "git", describe(&p)),
        None => missing(Status::Fail, &tools::GIT, "not found (required by west)"),
    };
    // zem downloads the uv it uses; a uv on the host is never used.
    let uv = match home.map(|h| h.uv_bin(UV_VERSION)).filter(|b| b.is_file()) {
        Some(bin) => Check::new(
            Status::Ok,
            "uv",
            format!("{UV_VERSION} (managed by zem, {})", bin.display()),
        ),
        None => Check::new(
            Status::Info,
            "uv",
            format!("{UV_VERSION} will be downloaded by `zem sync`"),
        ),
    };
    vec![git, uv]
}

fn build_tool_checks(venv_build_tools: bool) -> Vec<Check> {
    let mut checks = Vec::new();
    if venv_build_tools {
        checks.push(Check::new(
            Status::Info,
            "cmake, ninja",
            "installed into the project venv by `zem sync`",
        ));
    } else {
        for (spec, min) in [(tools::CMAKE, Some(MIN_CMAKE)), (tools::NINJA, None)] {
            let check = match tools::probe(&spec) {
                Some(p) if min.is_some_and(|m| p.version.is_some_and(|v| v < m)) => missing(
                    Status::Fail,
                    &spec,
                    &format!("{} is older than {}", describe(&p), MIN_CMAKE),
                ),
                Some(p) => Check::new(Status::Ok, spec.name, describe(&p)),
                None => missing(
                    Status::Fail,
                    &spec,
                    "not found (required because [python].build_tools = \"host\")",
                ),
            };
            checks.push(check);
        }
    }

    checks.push(match tools::probe(&tools::DTC) {
        Some(p) => Check::new(Status::Ok, "dtc", describe(&p)),
        None => missing(
            Status::Warn,
            &tools::DTC,
            "not found (recommended for devicetree checks)",
        ),
    });

    checks.push(match tools::probe(&tools::WEST) {
        Some(p) => Check::new(
            Status::Info,
            "west",
            format!(
                "global {} is ignored; zem runs west from its own venv",
                describe(&p)
            ),
        ),
        None => Check::new(
            Status::Ok,
            "west",
            "not needed globally; zem runs west from its own venv",
        ),
    });
    checks
}

fn environment_checks() -> Vec<Check> {
    let mut checks = Vec::new();
    let present: Vec<&str> = vendor::notable_env_vars()
        .chain(CONFLICTING_VARS.iter().copied())
        .filter(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()))
        .collect();
    checks.push(if present.is_empty() {
        Check::new(Status::Ok, "variables", "no conflicting variables set")
    } else {
        Check::new(
            Status::Warn,
            "variables",
            format!("{} set", present.join(", ")),
        )
        .hint(Some(
            "zem removes these when it runs west/cmake; no action needed unless you rely on them",
        ))
    });

    match platform::serial_access() {
        SerialAccess::Ok => checks.push(Check::new(
            Status::Ok,
            "serial access",
            "user is in a serial group",
        )),
        SerialAccess::MissingGroup { candidates } => checks.push(
            Check::new(
                Status::Warn,
                "serial access",
                format!("user is not in {}", candidates.join(" / ")),
            )
            .hint(Some(format!(
                "sudo usermod -aG {} $USER, then log out and back in",
                candidates[0]
            )))
            .fix(format!("sudo usermod -aG {} $USER", candidates[0])),
        ),
        SerialAccess::Unknown => checks.push(Check::new(
            Status::Info,
            "serial access",
            "could not determine",
        )),
        SerialAccess::NotApplicable => {}
    }

    let ports = serial::usb_ports();
    checks.push(if ports.is_empty() {
        Check::new(
            Status::Info,
            "serial ports",
            "no USB serial device connected",
        )
    } else {
        let names: Vec<_> = ports.iter().map(|p| p.describe()).collect();
        Check::new(Status::Ok, "serial ports", names.join(", "))
    });
    checks
}

fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

/// Copies of shared checkouts in the workspace at `workspace` whose tracked files were
/// changed. Where copies are hard links (Linux, Windows) such a change may reach every
/// workspace with that commit.
fn shared_copies_check(workspace: &Path) -> Option<Check> {
    let copies = crate::store::checkout::linked(workspace);
    if copies.is_empty() {
        return None;
    }
    let changed: Vec<String> = copies
        .keys()
        .filter(|rel| {
            std::process::Command::new("git")
                .arg("-C")
                .arg(workspace.join(rel))
                .args([
                    "--no-optional-locks",
                    "status",
                    "--porcelain",
                    "--untracked-files=no",
                ])
                .output()
                .is_ok_and(|out| out.status.success() && !out.stdout.is_empty())
        })
        .map(|rel| rel.display().to_string())
        .collect();
    Some(if changed.is_empty() {
        Check::new(
            Status::Ok,
            "shared checkouts",
            format!("{} copies, unchanged", copies.len()),
        )
    } else {
        Check::new(
            Status::Warn,
            "shared checkouts",
            format!("changed in {}: {}", workspace.display(), changed.join(", ")),
        )
        .hint(Some(
            "other projects whose manifests are the same use this workspace, and where copies are \
             hard links (Linux, Windows) an in-place edit may also reach every workspace at that \
             commit; keep module changes in your own repository instead",
        ))
    })
}

fn sync_check(plan: &sync::SyncPlan, loaded: &LoadedConfig, home: &ZemHome) -> Check {
    let result = plan.project.read_state().and_then(|state| match state {
        Some(state) => session::check(&state, loaded, home).map(|()| Some(state)),
        None => Ok(None),
    });
    match result {
        Ok(Some(state)) => Check::new(
            Status::Ok,
            "sync",
            format!("ready ({} / SDK {})", state.workspace.key, state.sdk.key),
        ),
        Ok(None) => Check::new(Status::Info, "sync", "not synced yet").hint(Some("run `zem sync`")),
        Err(err) => Check::new(Status::Warn, "sync", err.to_string())
            .hint(Some("run `zem sync`"))
            .fix(format!(
                "zem --project-dir {} sync",
                shell_quote(&plan.project.root().display().to_string())
            )),
    }
}

fn project_checks(project: crate::Result<LoadedConfig>) -> Vec<Check> {
    let loaded = match project {
        Ok(loaded) => loaded,
        Err(crate::ZemError::ConfigNotFound { .. }) => {
            return vec![
                Check::new(Status::Info, "zem.toml", "not found")
                    .hint(Some("run `zem init` in your project directory")),
            ];
        }
        Err(crate::ZemError::ManifestNotFound(_)) => {
            return vec![
                Check::new(Status::Fail, "west.yml", "not found next to zem.toml").hint(Some(
                    "zem takes the project's sources from west.yml: write one at the project root (the README shows a minimal one)",
                )),
            ];
        }
        Err(err) => return vec![Check::new(Status::Fail, "zem.toml", err.to_string())],
    };

    let mut checks = vec![Check::new(
        Status::Ok,
        "zem.toml",
        loaded.path.display().to_string(),
    )];
    let home = match ZemHome::resolve() {
        Ok(home) => home,
        Err(err) => {
            checks.push(Check::new(Status::Fail, "plan", err.to_string()));
            return checks;
        }
    };
    match sync::plan(&loaded, &home) {
        Ok(plan) => {
            // Only a state synced from this exact zem.toml describes the current board.
            let synced = plan
                .project
                .read_state()
                .ok()
                .flatten()
                .filter(|s| s.config_hash == loaded.content_hash)
                .map(|s| s.targets);
            let (board, target) = match synced {
                Some(targets) => (
                    targets
                        .iter()
                        .map(|t| t.board.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    Some(
                        targets
                            .iter()
                            .map(|t| {
                                format!("{} / {} → {}", t.soc, t.arch, t.toolchains.join(", "))
                            })
                            .collect::<Vec<_>>()
                            .join("; "),
                    ),
                ),
                None => (plan.boards.join(", "), None),
            };
            let zephyr = plan
                .manifest
                .projects()
                .iter()
                .find(|p| p.name == crate::manifest::ZEPHYR_PROJECT)
                .map(|p| format!("zephyr {}", p.revision))
                .unwrap_or_else(|| "zephyr from an imported manifest".to_string());
            checks.push(Check::new(
                Status::Ok,
                "west.yml",
                match plan.manifest.projects().len() {
                    1 => format!("{zephyr}, 1 project listed"),
                    n => format!("{zephyr}, {n} projects listed"),
                },
            ));
            checks.push(Check::new(Status::Ok, "board", board));
            checks.push(match target {
                Some(target) => Check::new(Status::Ok, "target", target),
                None => Check::new(
                    Status::Info,
                    "target",
                    "looked up in the Zephyr tree by `zem sync`",
                ),
            });
            for warning in &plan.warnings {
                checks.push(Check::new(Status::Warn, "config", warning.clone()));
            }
            checks.push(sync_check(&plan, &loaded, &home));
            if let Some(state) = plan.project.read_state().ok().flatten() {
                checks.extend(shared_copies_check(&state.workspace.path));
            }
        }
        Err(err @ crate::ZemError::ManifestInvalid { .. }) => {
            checks.push(Check::new(Status::Fail, "west.yml", err.to_string()))
        }
        Err(err) => checks.push(Check::new(Status::Fail, "config", err.to_string())),
    }
    checks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fix_commands_quote_arguments() {
        assert_eq!(shell_quote("/p/app"), "/p/app");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("/p/my app"), "'/p/my app'");
    }
}
