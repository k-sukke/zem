//! Flash section of `zem doctor`: the runners the board's build offers (`runners.yaml`) and
//! whether the host tool each needs is where that west runner looks for it. zem only finds
//! and points to these tools; flashing itself stays with `west flash` (docs/host-tools.md).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{Check, Status};
use crate::env::EnvBuilder;
use crate::platform::{self, ToolCandidate};

/// What a west runner needs from the host.
enum Need {
    /// Nothing beyond the project environment.
    Nothing(&'static str),
    /// A host tool, looked up the way the runner does.
    Host {
        lookup: fn(&RunnersYaml) -> Vec<ToolCandidate>,
        get: &'static str,
    },
}

fn on_path(name: &'static str) -> Vec<ToolCandidate> {
    vec![ToolCandidate::OnPath(name)]
}

/// A tool CMake found at configure time and wrote to runners.yaml (`config.<key>`), which the
/// runner uses instead of searching PATH.
fn configured(runners: &RunnersYaml, key: &str, fallback: &'static str) -> Vec<ToolCandidate> {
    match runners.config.get(key) {
        Some(path) => vec![ToolCandidate::File(PathBuf::from(path))],
        None => on_path(fallback),
    }
}

/// Runners zem knows how to check; others are listed without a check. Names as in each
/// runner's `name()` in Zephyr's scripts/west_commands/runners/.
fn need(runner: &str) -> Option<Need> {
    use Need::*;
    Some(match runner {
        "esp32" => Nothing("esptool comes with hal_espressif"),
        "uf2" => Nothing("copies to a board in UF2 bootloader mode"),
        "pyocd" => Host {
            lookup: |_| on_path("pyocd"),
            get: "pyOCD is installed by `zem install` (Zephyr's run-test requirements)",
        },
        "blackmagicprobe" => Host {
            lookup: |r| configured(r, "gdb", "gdb"),
            get: "the GDB comes with the Zephyr SDK's toolchain; run `zem board add <board>`",
        },
        "openocd" => Host {
            lookup: |r| configured(r, "openocd", "openocd"),
            get: "install OpenOCD (xPack OpenOCD: https://xpack-dev-tools.github.io/openocd-xpack/, or your package manager), then rebuild so CMake finds it",
        },
        "jlink" => Host {
            lookup: |_| platform::jlink_lookup(),
            get: "install the J-Link Software from SEGGER (https://www.segger.com/downloads/jlink/); its license must be accepted",
        },
        "probe-rs" => Host {
            lookup: |_| on_path("probe-rs"),
            get: "install probe-rs (https://probe.rs/docs/getting-started/installation/)",
        },
        "nrfutil" => Host {
            lookup: |_| on_path("nrfutil"),
            get: "install nRF Util from Nordic (https://www.nordicsemi.com/Products/Development-tools/nRF-Util) and its device command (`nrfutil install device`)",
        },
        "nrfjprog" => Host {
            lookup: |_| on_path("nrfjprog"),
            get: "install nRF Command Line Tools from Nordic, or use the nrfutil runner",
        },
        "stm32cubeprogrammer" => Host {
            lookup: |_| platform::stm32cubeprogrammer_lookup(),
            get: "install STM32CubeProgrammer from ST (https://www.st.com/en/development-tools/stm32cubeprog.html)",
        },
        "linkserver" => Host {
            lookup: |_| on_path("LinkServer"),
            get: "install LinkServer from NXP (https://www.nxp.com/linkserver)",
        },
        "rfp" => Host {
            lookup: |r| platform::rfp_lookup(r.zephyr.is_some_and(|v| v >= (4, 3))),
            get: "install Renesas Flash Programmer (https://www.renesas.com/software-tool/renesas-flash-programmer-programming-gui), which provides rfp-cli; put it on PATH (Windows with Zephyr v4.3 or later finds it through the registry)",
        },
        "dfu-util" => Host {
            lookup: |_| on_path("dfu-util"),
            get: "install dfu-util (https://dfu-util.sourceforge.net/) or use your package manager",
        },
        _ => return None,
    })
}

#[derive(Debug, Default, Deserialize)]
struct RunnersYaml {
    #[serde(default)]
    runners: Vec<String>,
    #[serde(rename = "flash-runner")]
    flash_runner: Option<String>,
    /// Only the string values matter (tool paths); lists and maps are skipped.
    #[serde(default, deserialize_with = "string_values")]
    config: BTreeMap<String, String>,
    /// Zephyr (major, minor) of the build, for runners that look tools up differently by
    /// release. Not in runners.yaml: read from the build's version.h.
    #[serde(skip)]
    zephyr: Option<(u32, u32)>,
}

fn string_values<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    let all = BTreeMap::<String, serde_yaml_ng::Value>::deserialize(d)?;
    Ok(all
        .into_iter()
        .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string())))
        .collect())
}

/// The first candidate that exists, in the runner's order.
fn find(candidates: &[ToolCandidate], env: &EnvBuilder) -> Option<PathBuf> {
    candidates.iter().find_map(|candidate| match candidate {
        ToolCandidate::OnPath(name) => env.which(name),
        ToolCandidate::File(path) => path.is_file().then(|| path.clone()),
    })
}

fn describe(candidates: &[ToolCandidate]) -> String {
    let names: Vec<String> = candidates
        .iter()
        .map(|c| match c {
            ToolCandidate::OnPath(name) => format!("{name} (PATH)"),
            ToolCandidate::File(path) => path.display().to_string(),
        })
        .collect();
    format!("not found: {}", names.join(", "))
}

/// Zephyr (major, minor) the build directory was configured with, from its generated version.h.
fn zephyr_version(build_dir: &Path) -> Option<(u32, u32)> {
    let header =
        std::fs::read_to_string(build_dir.join("zephyr/include/generated/zephyr/version.h"))
            .ok()?;
    let number = |name: &str| {
        header.lines().find_map(|line| {
            let rest = line
                .strip_prefix("#define")?
                .trim_start()
                .strip_prefix(name)?;
            rest.starts_with(char::is_whitespace)
                .then(|| rest.trim().parse().ok())
                .flatten()
        })
    };
    Some((
        number("KERNEL_VERSION_MAJOR")?,
        number("KERNEL_VERSION_MINOR")?,
    ))
}

/// The board the build directory was last configured for, from CMake's cache.
fn built_board(build_dir: &Path) -> Option<String> {
    let cache = std::fs::read_to_string(build_dir.join("CMakeCache.txt")).ok()?;
    cache
        .lines()
        .find_map(|l| l.strip_prefix("CACHED_BOARD:STRING="))
        .map(str::to_string)
}

/// `board` is what zem passes to `west build -b`; a build for anything else (or a build whose
/// settings zem changed since) describes other runners.
pub fn checks(build_dir: &Path, board: &str, env: &EnvBuilder) -> Vec<Check> {
    let file = build_dir.join("zephyr").join("runners.yaml");
    let runners = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| serde_yaml_ng::from_str::<RunnersYaml>(&text).ok());
    let Some(mut runners) = runners else {
        return vec![
            Check::new(Status::Info, "runners", "not built yet").hint(Some(
                "run `zem west build` once to list the board's flash runners",
            )),
        ];
    };
    match built_board(build_dir) {
        Some(built) if built == board => {}
        built => {
            let detail = match built {
                Some(built) => format!("the last build is for {built}, not {board}"),
                None => "the build settings changed since the last build".to_string(),
            };
            return vec![Check::new(Status::Info, "runners", detail).hint(Some(
                "run `zem west build` to list this board's flash runners",
            ))];
        }
    }

    runners.zephyr = zephyr_version(build_dir);
    let default = runners.flash_runner.as_deref();
    let mut checks = Vec::new();
    for runner in &runners.runners {
        let is_default = default == Some(runner.as_str());
        let title = if is_default {
            format!("{runner} (default)")
        } else {
            runner.clone()
        };
        let check = match need(runner) {
            Some(Need::Nothing(why)) => Check::new(Status::Ok, title, why),
            Some(Need::Host { lookup, get }) => {
                let candidates = lookup(&runners);
                match find(&candidates, env) {
                    Some(path) => Check::new(Status::Ok, title, path.display().to_string()),
                    // Only the default runner is a problem: the others are opt-in (`-r`).
                    None => Check::new(
                        if is_default {
                            Status::Warn
                        } else {
                            Status::Info
                        },
                        title,
                        describe(&candidates),
                    )
                    .hint(Some(get)),
                }
            }
            None => Check::new(Status::Info, title, "not checked by zem")
                .hint(Some("see `zem west flash -H` and the runner's Zephyr docs")),
        };
        checks.push(check);
    }
    if runners.runners.len() > 1 {
        checks.push(Check::new(
            Status::Info,
            "other runners",
            "`zem west flash -r <runner>` picks one",
        ));
    }
    checks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(path: &Path) -> EnvBuilder {
        let mut env = EnvBuilder::default();
        env.set("PATH", path.as_os_str());
        env
    }

    fn no_path() -> EnvBuilder {
        env(Path::new(""))
    }

    fn build_for(board: &str, yaml: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("zephyr")).unwrap();
        std::fs::write(dir.path().join("zephyr/runners.yaml"), yaml).unwrap();
        std::fs::write(
            dir.path().join("CMakeCache.txt"),
            format!("BOARD:STRING={board}\nCACHED_BOARD:STRING={board}\n"),
        )
        .unwrap();
        dir
    }

    #[test]
    fn reads_the_zephyr_version_of_the_build() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(zephyr_version(dir.path()), None);
        let generated = dir.path().join("zephyr/include/generated/zephyr");
        std::fs::create_dir_all(&generated).unwrap();
        std::fs::write(
            generated.join("version.h"),
            "#define ZEPHYR_VERSION_CODE 262656\n#define KERNEL_VERSION_MAJOR            4\n#define KERNEL_VERSION_MINOR            2\n#define KERNEL_VERSION_MINOR_EXTRA 9\n",
        )
        .unwrap();
        assert_eq!(zephyr_version(dir.path()), Some((4, 2)));
    }

    fn status(checks: &[Check], title: &str) -> Status {
        checks.iter().find(|c| c.title == title).unwrap().status
    }

    fn executable(dir: &Path, name: &str) -> PathBuf {
        let exe = dir.join(platform::exe_name(name));
        std::fs::write(&exe, "").unwrap();
        platform::make_executable(&exe).unwrap();
        exe
    }

    #[test]
    fn asks_for_a_build_first() {
        let dir = tempfile::tempdir().unwrap();
        let checks = checks(dir.path(), "rpi_pico", &no_path());
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].detail, "not built yet");
    }

    #[test]
    fn ignores_a_build_for_another_board() {
        let build = build_for("rpi_pico", "runners:\n- openocd\nflash-runner: openocd\n");
        let checks = checks(build.path(), "xiao_esp32c3", &no_path());
        assert_eq!(checks.len(), 1);
        assert!(
            checks[0].detail.contains("for rpi_pico"),
            "{}",
            checks[0].detail
        );
        // zem dropped the cache after a settings change.
        std::fs::remove_file(build.path().join("CMakeCache.txt")).unwrap();
        let checks = super::checks(build.path(), "rpi_pico", &no_path());
        assert!(checks[0].detail.contains("changed"));
    }

    #[test]
    fn warns_only_for_a_missing_default_runner() {
        let build = build_for(
            "rpi_pico",
            "runners:\n- openocd\n- uf2\n- pyocd\n- teensy\nflash-runner: openocd\n",
        );
        let empty = tempfile::tempdir().unwrap();
        let checks = checks(build.path(), "rpi_pico", &env(empty.path()));
        assert_eq!(status(&checks, "openocd (default)"), Status::Warn);
        assert_eq!(status(&checks, "pyocd"), Status::Info);
        assert_eq!(status(&checks, "uf2"), Status::Ok);
        assert_eq!(status(&checks, "teensy"), Status::Info);
        let openocd = checks
            .iter()
            .find(|c| c.title == "openocd (default)")
            .unwrap();
        assert!(openocd.hint.as_deref().unwrap().contains("xpack"));
    }

    #[test]
    fn uses_the_tool_path_cmake_recorded() {
        let bin = tempfile::tempdir().unwrap();
        let recorded = executable(bin.path(), "openocd");
        let yaml = format!(
            "runners:\n- openocd\nflash-runner: openocd\nconfig:\n  openocd: '{}'\n  openocd_search:\n    - /x\n",
            recorded.display()
        );
        let build = build_for("rpi_pico", &yaml);
        // Found where runners.yaml says, whatever PATH holds.
        let checks = checks(build.path(), "rpi_pico", &no_path());
        assert_eq!(checks[0].status, Status::Ok, "{:?}", checks[0]);
        assert_eq!(checks[0].detail, recorded.display().to_string());
        // Gone since the build: west would fail even if PATH has another copy.
        std::fs::remove_file(&recorded).unwrap();
        let other = tempfile::tempdir().unwrap();
        executable(other.path(), "openocd");
        let checks = super::checks(build.path(), "rpi_pico", &env(other.path()));
        assert_eq!(checks[0].status, Status::Warn);
    }

    #[test]
    fn falls_back_to_path_without_a_recorded_tool() {
        let build = build_for("rpi_pico", "runners:\n- openocd\nflash-runner: openocd\n");
        let bin = tempfile::tempdir().unwrap();
        executable(bin.path(), "openocd");
        let checks = checks(build.path(), "rpi_pico", &env(bin.path()));
        assert_eq!(checks[0].status, Status::Ok);
    }

    #[test]
    fn finds_candidates_in_the_runners_order() {
        let bin = tempfile::tempdir().unwrap();
        let on_path = executable(bin.path(), "tool");
        let file = bin.path().join("fixed");
        std::fs::write(&file, "").unwrap();
        let path = &env(bin.path());
        let order = [
            ToolCandidate::File(file.clone()),
            ToolCandidate::OnPath("tool"),
        ];
        assert_eq!(find(&order, path), Some(file.clone()));
        let order = [ToolCandidate::OnPath("tool"), ToolCandidate::File(file)];
        assert_eq!(find(&order, path), Some(on_path));
        assert_eq!(find(&[ToolCandidate::OnPath("tool")], &no_path()), None);
    }

    #[test]
    fn esp32_needs_nothing() {
        let build = build_for(
            "xiao_esp32c3",
            "runners:\n- esp32\n- openocd\nflash-runner: esp32\n",
        );
        let checks = checks(build.path(), "xiao_esp32c3", &no_path());
        assert_eq!(checks[0].title, "esp32 (default)");
        assert_eq!(checks[0].status, Status::Ok);
    }
}
