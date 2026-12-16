//! Network end-to-end tests. Run with `cargo test --test e2e -- --ignored --nocapture`.
//! Set `ZEM_E2E_HOME` to reuse a ZEM_HOME between runs (first run downloads ~1 GB).
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use assert_cmd::Command;
use serde_json::Value;
use tempfile::TempDir;

const VERSION: &str = "v4.2.2";

struct Env {
    home: PathBuf,
    _tmp_home: Option<TempDir>,
}

impl Env {
    fn new() -> Self {
        match std::env::var_os("ZEM_E2E_HOME") {
            Some(home) => {
                // Tests run in parallel and canonicalize the home, so it must exist up front.
                fs::create_dir_all(&home).unwrap();
                Env {
                    home: PathBuf::from(home),
                    _tmp_home: None,
                }
            }
            None => {
                let tmp = tempfile::tempdir().unwrap();
                Env {
                    home: tmp.path().to_path_buf(),
                    _tmp_home: Some(tmp),
                }
            }
        }
    }

    fn zem(&self, project: &Path) -> Command {
        let mut cmd = Command::cargo_bin("zem").unwrap();
        cmd.current_dir(project)
            .env("ZEM_HOME", &self.home)
            .env_remove("ZEM_ZEPHYR_VERSION")
            .env("NO_COLOR", "1");
        cmd
    }

    /// A hello world app on `VERSION`, installed.
    fn project(&self) -> TempDir {
        let dir = tempfile::tempdir().unwrap();
        self.zem(dir.path())
            .args(["init", "--yes", "--name", "e2e", VERSION])
            .assert()
            .success();
        dir
    }

    /// `zem board add` with every blob accepted (no terminal to ask on).
    fn add(&self, project: &Path, board: &str) -> String {
        let out = self
            .zem(project)
            .args(["board", "add", board, "--accept-blobs"])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "board add failed:\n{stderr}");
        stderr
    }

    fn build(&self, project: &Path, board: &str) -> PathBuf {
        let dir = format!("build-{}", board.replace('/', "_"));
        self.zem(project)
            .args(["west", "build", "-b", board, "-d", &dir])
            .assert()
            .success();
        project.join(dir)
    }
}

fn cmake_cache_value(build_dir: &Path, key: &str) -> String {
    let text = fs::read_to_string(build_dir.join("CMakeCache.txt")).unwrap();
    text.lines()
        .find_map(|l| {
            l.strip_prefix(key)?
                .split_once('=')
                .map(|(_, v)| v.to_string())
        })
        .unwrap_or_else(|| panic!("{key} not in CMakeCache.txt"))
}

/// A directory with fake ESP-IDF tools that fail loudly if anything picks them up.
fn poisoned_bin() -> TempDir {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    for tool in [
        "xtensa-esp32s3-elf-gcc",
        "riscv32-esp-elf-gcc",
        "cmake",
        "ninja",
        "west",
    ] {
        let path = dir.path().join(tool);
        fs::write(&path, "#!/bin/sh\necho poisoned >&2\nexit 99\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    dir
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
#[ignore = "downloads Zephyr and the SDK; run explicitly"]
fn builds_hello_world_isolated_from_host_setup() {
    let env = Env::new();
    let sdk_root = fs::canonicalize(&env.home).unwrap().join("sdk");
    let app = env.project();
    assert_eq!(
        fs::read_to_string(app.path().join(".zephyr-version")).unwrap(),
        format!("{VERSION}\n")
    );

    env.add(app.path(), "esp32c3_devkitm");
    let build = env.build(app.path(), "esp32c3_devkitm");
    assert!(build.join("zephyr/zephyr.elf").is_file());
    assert!(cmake_cache_value(&build, "CMAKE_C_COMPILER:").starts_with(sdk_root.to_str().unwrap()));
    let config = fs::read_to_string(build.join("zephyr/.config")).unwrap();
    assert!(config.contains("CONFIG_ZEPHYR_HAL_ESPRESSIF_MODULE=y"));
    assert!(
        !config.contains("CONFIG_ZEPHYR_MBEDTLS_MODULE=y"),
        "modules no board asked for leaked into the build"
    );

    // Same HAL, another toolchain; host setups must not leak in.
    env.add(app.path(), "esp32s3_devkitc/esp32s3/procpu");
    let poison = poisoned_bin();
    let path = std::env::join_paths(
        std::iter::once(poison.path().to_path_buf())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    env.zem(app.path())
        .env("PATH", path)
        .env("IDF_PATH", "/bogus/esp-idf")
        .env("ZEPHYR_BASE", "/bogus/zephyr")
        .env("VIRTUAL_ENV", "/bogus/venv")
        .args([
            "west",
            "build",
            "-b",
            "esp32s3_devkitc/esp32s3/procpu",
            "-d",
            "build-s3",
        ])
        .assert()
        .success();
    let build = app.path().join("build-s3");
    let compiler = cmake_cache_value(&build, "CMAKE_C_COMPILER:");
    assert!(
        compiler.starts_with(sdk_root.to_str().unwrap()),
        "{compiler}"
    );
    assert!(
        compiler.contains("xtensa-espressif_esp32s3_zephyr-elf"),
        "{compiler}"
    );
    assert!(build.join("zephyr/zephyr.bin").is_file());

    // A second vendor: Cortex-M with the Arm toolchain and CMSIS.
    env.add(app.path(), "rpi_pico");
    let build = env.build(app.path(), "rpi_pico");
    let compiler = cmake_cache_value(&build, "CMAKE_C_COMPILER:");
    assert!(compiler.contains("arm-zephyr-eabi"), "{compiler}");
    let config = fs::read_to_string(build.join("zephyr/.config")).unwrap();
    assert!(config.contains("CONFIG_ZEPHYR_HAL_RPI_PICO_MODULE=y"));
    assert!(config.contains("CONFIG_ZEPHYR_CMSIS_6_MODULE=y"));
    assert!(build.join("zephyr/zephyr.uf2").is_file());

    // A third vendor: Renesas RA, also Cortex-M, with hal_renesas.
    env.add(app.path(), "fpb_ra6e2");
    let build = env.build(app.path(), "fpb_ra6e2");
    let config = fs::read_to_string(build.join("zephyr/.config")).unwrap();
    assert!(config.contains("CONFIG_ZEPHYR_HAL_RENESAS_MODULE=y"));
    assert!(build.join("zephyr/zephyr.hex").is_file());

    // The project holds only what the user wrote.
    assert!(!app.path().join(".zem").exists());
}

#[test]
#[ignore = "downloads Zephyr; run explicitly"]
fn projects_on_one_version_share_its_environment() {
    let env = Env::new();
    let a = env.project();
    env.add(a.path(), "esp32c3_devkitm");
    let state = read_json(&env.home.join("versions").join(VERSION).join("state.json"));
    assert!(
        state["hals"]
            .as_array()
            .unwrap()
            .contains(&"hal_espressif".into())
    );
    assert!(
        state["blobs"]
            .as_array()
            .unwrap()
            .contains(&"hal_espressif".into())
    );
    let workspace = env.home.join("versions").join(VERSION).join("workspace");
    assert!(
        workspace
            .join("modules/hal/espressif/zephyr/blobs")
            .exists()
    );

    // Adding it again, or from another project on the same version, fetches nothing.
    let b = env.project();
    let started = Instant::now();
    let second = env.add(b.path(), "esp32c3_devkitm");
    assert!(second.contains("ready"), "{second}");
    assert!(
        started.elapsed().as_secs() < 30,
        "no-op board add took {:?}",
        started.elapsed()
    );

    let uses = read_json(&env.home.join("project-uses.json"));
    assert!(uses["projects"].as_object().unwrap().len() >= 2);
    env.zem(a.path())
        .args(["uninstall", VERSION])
        .assert()
        .failure();
}
