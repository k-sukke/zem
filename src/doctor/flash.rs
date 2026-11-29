//! Flash section of `zem doctor`: the runners the board's build offers (`runners.yaml`) and
//! whether the host tool each needs can be found. zem only finds and points to these tools;
//! flashing itself stays with `west flash` (docs/host-tools.md).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{Check, Status};
use crate::env::EnvBuilder;
use crate::platform;

/// What a west runner needs from the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Need {
    /// Nothing beyond the project environment.
    Nothing(&'static str),
    /// A program found on PATH (or in its vendor's default install directory).
    Host {
        programs: &'static [&'static str],
        /// Names only trusted inside the vendor's install directory: `JLink.exe` (Windows)
        /// collides with the JDK's `jlink`, which case-insensitive file systems also match.
        vendor_only: &'static [&'static str],
        get: &'static str,
    },
}

/// Runners zem knows how to check; others are listed without a check.
fn need(runner: &str) -> Option<Need> {
    use Need::*;
    Some(match runner {
        "esp32" => Nothing("esptool comes with hal_espressif"),
        "uf2" => Nothing("copies to a board in UF2 bootloader mode"),
        "pyocd" => Host {
            programs: &["pyocd"],
            vendor_only: &[],
            get: "pyOCD is installed by `zem sync` (Zephyr's run-test requirements)",
        },
        "blackmagicprobe" => Nothing("uses the Zephyr SDK's GDB"),
        "openocd" => Host {
            programs: &["openocd"],
            vendor_only: &[],
            get: "install OpenOCD: xPack OpenOCD (https://xpack-dev-tools.github.io/openocd-xpack/) or your package manager",
        },
        "jlink" => Host {
            programs: &["JLinkExe"],
            vendor_only: &["JLink"],
            get: "install the J-Link Software from SEGGER (https://www.segger.com/downloads/jlink/); its license must be accepted",
        },
        "probe-rs" | "probe_rs" => Host {
            programs: &["probe-rs"],
            vendor_only: &[],
            get: "install probe-rs (https://probe.rs/docs/getting-started/installation/)",
        },
        "nrfutil" => Host {
            programs: &["nrfutil"],
            vendor_only: &[],
            get: "install nRF Util from Nordic (https://www.nordicsemi.com/Products/Development-tools/nRF-Util)",
        },
        "nrfjprog" => Host {
            programs: &["nrfjprog"],
            vendor_only: &[],
            get: "install nRF Command Line Tools from Nordic, or use the nrfutil runner",
        },
        "stm32cubeprogrammer" => Host {
            programs: &["STM32_Programmer_CLI"],
            vendor_only: &[],
            get: "install STM32CubeProgrammer from ST (https://www.st.com/en/development-tools/stm32cubeprog.html)",
        },
        "linkserver" => Host {
            programs: &["LinkServer"],
            vendor_only: &[],
            get: "install LinkServer from NXP (https://www.nxp.com/linkserver)",
        },
        "dfu-util" => Host {
            programs: &["dfu-util"],
            vendor_only: &[],
            get: "install dfu-util (https://dfu-util.sourceforge.net/) or use your package manager",
        },
        _ => return None,
    })
}

#[derive(Debug, Deserialize)]
struct RunnersYaml {
    #[serde(default)]
    runners: Vec<String>,
    #[serde(rename = "flash-runner")]
    flash_runner: Option<String>,
}

/// Where a program is, from the environment's PATH or the vendor's default install directory
/// (west's runners look there too, e.g. J-Link via the registry on Windows).
fn locate(env_path: &OsStr, programs: &[&str], vendor_only: &[&str]) -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    let in_vendor_dirs = |program: &&str| {
        platform::vendor_tool_dirs()
            .into_iter()
            .find_map(|dir| which::which_in(program, Some(dir.as_os_str()), &cwd).ok())
    };
    programs
        .iter()
        .find_map(|program| which::which_in(program, Some(env_path), &cwd).ok())
        .or_else(|| programs.iter().chain(vendor_only).find_map(in_vendor_dirs))
}

pub fn checks(build_dir: &Path, env: &EnvBuilder) -> Vec<Check> {
    let file = build_dir.join("zephyr").join("runners.yaml");
    let Some(runners) = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| serde_yaml_ng::from_str::<RunnersYaml>(&text).ok())
    else {
        return vec![
            Check::new(Status::Info, "runners", "not built yet").hint(Some(
                "run `zem west build` once to list the board's flash runners",
            )),
        ];
    };
    let env_path = env.get("PATH").unwrap_or(OsStr::new("")).to_os_string();
    let default = runners.flash_runner.clone();
    let mut checks = Vec::new();
    for runner in &runners.runners {
        let is_default = default.as_deref() == Some(runner.as_str());
        let title = if is_default {
            format!("{runner} (default)")
        } else {
            runner.clone()
        };
        let check = match need(runner) {
            Some(Need::Nothing(why)) => Check::new(Status::Ok, title, why),
            Some(Need::Host {
                programs,
                vendor_only,
                get,
            }) => match locate(&env_path, programs, vendor_only) {
                Some(path) => Check::new(Status::Ok, title, path.display().to_string()),
                // Only the default runner is a problem: the others are opt-in (`-r`).
                None => Check::new(
                    if is_default {
                        Status::Warn
                    } else {
                        Status::Info
                    },
                    title,
                    format!("{} not found", programs[0]),
                )
                .hint(Some(get)),
            },
            None => Check::new(Status::Info, title, "not checked by zem")
                .hint(Some("see the runner in Zephyr's docs (`west flash -H`)")),
        };
        checks.push(check);
    }
    if !runners.runners.is_empty() && default.as_deref().is_some_and(|d| need(d).is_some()) {
        checks.push(Check::new(
            Status::Info,
            "other runner",
            "`zem west flash -r <runner>` picks another one",
        ));
    }
    checks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_with(yaml: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("zephyr")).unwrap();
        std::fs::write(dir.path().join("zephyr/runners.yaml"), yaml).unwrap();
        dir
    }

    fn env_with_path(path: &Path) -> EnvBuilder {
        let mut env = EnvBuilder::default();
        env.set("PATH", path.as_os_str());
        env
    }

    #[test]
    fn asks_for_a_build_first() {
        let dir = tempfile::tempdir().unwrap();
        let checks = checks(dir.path(), &EnvBuilder::default());
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].status, Status::Info);
    }

    #[test]
    fn warns_only_for_a_missing_default_runner() {
        let build = build_with(
            "runners:\n- openocd\n- jlink\n- uf2\n- pyocd\n- teensy\nflash-runner: openocd\ndebug-runner: openocd\n",
        );
        let empty = tempfile::tempdir().unwrap();
        let checks = checks(build.path(), &env_with_path(empty.path()));
        let status = |title: &str| checks.iter().find(|c| c.title == title).unwrap().status;
        assert_eq!(status("openocd (default)"), Status::Warn);
        assert_eq!(status("uf2"), Status::Ok);
        assert_eq!(status("teensy"), Status::Info);
        // Missing, but not the default: only information.
        if locate(empty.path().as_os_str(), &["JLinkExe"], &["JLink"]).is_none() {
            assert_eq!(status("jlink"), Status::Info);
        }
        let openocd = checks
            .iter()
            .find(|c| c.title == "openocd (default)")
            .unwrap();
        assert!(openocd.hint.as_deref().unwrap().contains("xpack"));
    }

    #[test]
    fn finds_tools_on_the_environments_path() {
        let build = build_with("runners:\n- openocd\nflash-runner: openocd\n");
        let bin = tempfile::tempdir().unwrap();
        let exe = bin.path().join(platform::exe_name("openocd"));
        std::fs::write(&exe, "").unwrap();
        platform::make_executable(&exe).unwrap();
        let checks = checks(build.path(), &env_with_path(bin.path()));
        assert_eq!(checks[0].status, Status::Ok, "{:?}", checks[0]);
    }

    #[test]
    fn jlink_ignores_the_jdks_jlink_on_path() {
        let build = build_with("runners:\n- jlink\nflash-runner: jlink\n");
        let bin = tempfile::tempdir().unwrap();
        let exe = bin.path().join(platform::exe_name("jlink"));
        std::fs::write(&exe, "").unwrap();
        platform::make_executable(&exe).unwrap();
        let checks = checks(build.path(), &env_with_path(bin.path()));
        if locate(OsStr::new(""), &["JLinkExe"], &["JLink"]).is_none() {
            assert_eq!(checks[0].status, Status::Warn, "{:?}", checks[0]);
        }
    }

    #[test]
    fn esp32_needs_nothing() {
        let build = build_with("runners:\n- esp32\n- openocd\nflash-runner: esp32\n");
        let checks = checks(build.path(), &EnvBuilder::default());
        assert_eq!(checks[0].title, "esp32 (default)");
        assert_eq!(checks[0].status, Status::Ok);
    }
}
