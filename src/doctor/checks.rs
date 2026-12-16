use std::path::Path;

use super::{Check, Report, Status};
use crate::home::ZemHome;
use crate::platform::{self, Os, SerialAccess};
use crate::store::uv::UV_VERSION;
use crate::tools::{self, Probe, ToolSpec};
use crate::version::{self, Found, boards::Installed};
use crate::{serial, vendor};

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
    let home = ZemHome::resolve().ok();

    Report {
        sections: vec![
            ("Host", host_checks()),
            ("Required tools", required_tool_checks(home.as_ref())),
            ("Build tools", build_tool_checks()),
            ("Environment", environment_checks()),
            ("Project", project_checks(cwd)),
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
                "{} ({}): install/build/flash are not supported",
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
            format!("{UV_VERSION} will be downloaded by `zem install`"),
        ),
    };
    vec![git, uv]
}

fn build_tool_checks() -> Vec<Check> {
    let mut checks = vec![Check::new(
        Status::Info,
        "cmake, ninja",
        "installed into each version's venv by `zem install`",
    )];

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

/// The version this folder uses, and the health of its environment (design §9.4).
fn project_checks(cwd: &Path) -> Vec<Check> {
    let home = match ZemHome::resolve() {
        Ok(home) => home,
        Err(err) => return vec![Check::new(Status::Fail, "ZEM_HOME", err.to_string())],
    };
    let mut checks = Vec::new();
    match version::find(cwd) {
        Ok(Found::Legacy { file, .. }) => {
            return vec![
                Check::new(
                    Status::Fail,
                    "project",
                    format!("{} is from zem 0.5, which zem no longer reads", file.display()),
                )
                .hint(Some(
                    "run `zem use <version>` to pin a Zephyr version, then delete zem.toml and zem.lock",
                )),
            ];
        }
        Err(err) => return vec![Check::new(Status::Fail, "version", err.to_string())],
        Ok(_) => {}
    }
    let resolved = match version::resolve(cwd, &home) {
        Ok(Some(resolved)) => resolved,
        Ok(None) => {
            return vec![
                Check::new(Status::Info, "version", "no Zephyr version for this folder").hint(
                    Some("run `zem init` for a new app, or `zem use <version>` in an existing one"),
                ),
            ];
        }
        Err(err) => return vec![Check::new(Status::Fail, "version", err.to_string())],
    };
    checks.push(Check::new(
        Status::Ok,
        "version",
        format!("{} ({})", resolved.version, resolved.source),
    ));
    let installed = match Installed::open(&home, &resolved.version) {
        Ok(installed) => installed,
        Err(err) => {
            checks.push(
                Check::new(Status::Fail, "environment", err.to_string())
                    .fix(format!("zem install {}", resolved.version)),
            );
            return checks;
        }
    };
    checks.extend(environment_health(&home, &installed));
    checks.push(writable_check(
        "project data",
        &crate::project::data::ProjectData::new(&resolved.root, &home)
            .map(|d| d.dir().to_path_buf())
            .unwrap_or_else(|_| home.projects_dir()),
    ));
    checks
}

fn environment_health(home: &ZemHome, installed: &Installed) -> Vec<Check> {
    let state = &installed.state;
    let vdir = &installed.vdir;
    let reinstall = format!(
        "zem uninstall --force {v} && zem install {v}",
        v = vdir.version
    );
    let mut checks = Vec::new();
    let python = platform::venv_python(&vdir.venv());
    let venv_ok = python.is_file() && vdir.west().is_file();
    checks.push(if venv_ok {
        Check::new(
            Status::Ok,
            "venv",
            format!("Python {}, west ({})", state.python, vdir.venv().display()),
        )
    } else {
        Check::new(Status::Fail, "venv", "Python or west is missing").fix(reinstall.clone())
    });
    let head = std::process::Command::new("git")
        .arg("-C")
        .arg(&installed.zephyr_base)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string());
    checks.push(match head {
        Some(head) if head == state.zephyr_commit => Check::new(
            Status::Ok,
            "zephyr",
            format!(
                "{} at {}",
                installed.zephyr_base.display(),
                &head[..12.min(head.len())]
            ),
        ),
        Some(head) => Check::new(
            Status::Warn,
            "zephyr",
            format!(
                "checked out at {}, installed at {}",
                &head[..12.min(head.len())],
                &state.zephyr_commit[..12.min(state.zephyr_commit.len())]
            ),
        )
        .hint(Some(
            "the version's workspace was changed by hand; zem builds whatever is checked out",
        )),
        None => Check::new(
            Status::Fail,
            "zephyr",
            format!("{} is not a git checkout", installed.zephyr_base.display()),
        )
        .fix(reinstall.clone()),
    });
    let missing_hals: Vec<&str> = state
        .hals
        .iter()
        .filter(|hal| !installed.hal_dir(hal).is_dir())
        .map(String::as_str)
        .collect();
    checks.push(if missing_hals.is_empty() {
        Check::new(
            Status::Ok,
            "HALs",
            if state.hals.is_empty() {
                "none yet (`zem board add` or `zem west build` fetches them)".to_string()
            } else {
                state.hals.join(", ")
            },
        )
    } else {
        Check::new(
            Status::Fail,
            "HALs",
            format!("missing on disk: {}", missing_hals.join(", ")),
        )
        .fix(reinstall.clone())
    });
    let sdk_dir = installed.sdk_dir(home);
    let missing_toolchains = crate::store::sdk::missing_toolchains(&sdk_dir, &state.toolchains);
    checks.push(if !crate::store::sdk::minimal_installed(&sdk_dir) {
        Check::new(
            Status::Fail,
            "SDK",
            format!("Zephyr SDK {} is missing", state.sdk_version),
        )
        .fix(reinstall)
    } else if missing_toolchains.is_empty() {
        Check::new(
            Status::Ok,
            "SDK",
            if state.toolchains.is_empty() {
                format!("{} (no toolchain yet)", state.sdk_version)
            } else {
                format!("{}: {}", state.sdk_version, state.toolchains.join(", "))
            },
        )
    } else {
        Check::new(
            Status::Warn,
            "SDK",
            format!("toolchains missing: {}", missing_toolchains.join(", ")),
        )
        .hint(Some(
            "the next `zem board add` or `zem west build` fetches them again",
        ))
    });
    checks
}

/// Whether zem can write under `dir` (its nearest existing ancestor).
fn writable_check(label: &str, dir: &Path) -> Check {
    let existing = dir.ancestors().find(|d| d.exists()).unwrap_or(dir);
    let probe = existing.join(format!(".zem-doctor-{}", std::process::id()));
    match std::fs::write(&probe, b"") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            Check::new(Status::Ok, label, dir.display().to_string())
        }
        Err(err) => Check::new(
            Status::Fail,
            label,
            format!("{} is not writable: {err}", existing.display()),
        ),
    }
}
