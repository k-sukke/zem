//! Network end-to-end tests. Run with `cargo test --test e2e -- --ignored --nocapture`.
//! Set `ZEM_E2E_HOME` to reuse a ZEM_HOME between runs (first run downloads ~1 GB).
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use assert_cmd::Command;
use serde_json::Value;
use tempfile::TempDir;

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
            .env("NO_COLOR", "1");
        cmd
    }

    fn project(&self, args: &[&str]) -> TempDir {
        let dir = tempfile::tempdir().unwrap();
        self.zem(dir.path())
            .args(["init", "--yes", "--name", "e2e"])
            .args(args)
            .assert()
            .success();
        dir
    }

    fn sync(&self, project: &Path) -> String {
        let out = self
            .zem(project)
            .args(["sync", "--accept-blobs"])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "sync failed:\n{stderr}");
        stderr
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

#[test]
#[ignore = "downloads Zephyr and the SDK; run explicitly"]
fn builds_hello_world_isolated_from_host_setup() {
    let env = Env::new();
    let sdk_root = fs::canonicalize(&env.home).unwrap().join("sdk");

    let c3 = env.project(&["--board", "esp32c3_devkitm"]);
    env.sync(c3.path());
    env.zem(c3.path())
        .args(["west", "build"])
        .assert()
        .success();
    let build = c3.path().join("build");
    assert!(build.join("zephyr/zephyr.elf").is_file());
    assert!(cmake_cache_value(&build, "CMAKE_C_COMPILER:").starts_with(sdk_root.to_str().unwrap()));
    let config = fs::read_to_string(build.join("zephyr/.config")).unwrap();
    assert!(config.contains("CONFIG_ZEPHYR_HAL_ESPRESSIF_MODULE=y"));
    assert!(
        !config.contains("CONFIG_ZEPHYR_MBEDTLS_MODULE=y"),
        "modules of other projects leaked into the build"
    );

    let s3 = env.project(&["--board", "esp32s3_devkitc"]);
    env.sync(s3.path());
    let poison = poisoned_bin();
    let path = std::env::join_paths(
        std::iter::once(poison.path().to_path_buf())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    env.zem(s3.path())
        .env("PATH", path)
        .env("IDF_PATH", "/bogus/esp-idf")
        .env("ZEPHYR_BASE", "/bogus/zephyr")
        .env("VIRTUAL_ENV", "/bogus/venv")
        .args(["west", "build"])
        .assert()
        .success();
    let build = s3.path().join("build");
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

    let activate = s3.path().join(".zem/activate.sh");
    assert!(activate.is_file());

    // A second vendor: Cortex-M with the Arm toolchain and CMSIS from the release's west.yml.
    let pico = env.project(&["--board", "rpi_pico"]);
    env.sync(pico.path());
    env.zem(pico.path())
        .args(["west", "build"])
        .assert()
        .success();
    let build = pico.path().join("build");
    let compiler = cmake_cache_value(&build, "CMAKE_C_COMPILER:");
    assert!(compiler.contains("arm-zephyr-eabi"), "{compiler}");
    let config = fs::read_to_string(build.join("zephyr/.config")).unwrap();
    assert!(config.contains("CONFIG_ZEPHYR_HAL_RPI_PICO_MODULE=y"));
    assert!(config.contains("CONFIG_ZEPHYR_CMSIS_6_MODULE=y"));
    assert!(build.join("zephyr/zephyr.uf2").is_file());

    // A third vendor: Renesas RA, also Cortex-M, with hal_renesas.
    let ra = env.project(&["--board", "fpb_ra6e2"]);
    env.sync(ra.path());
    env.zem(ra.path())
        .args(["west", "build"])
        .assert()
        .success();
    let build = ra.path().join("build");
    let config = fs::read_to_string(build.join("zephyr/.config")).unwrap();
    assert!(config.contains("CONFIG_ZEPHYR_HAL_RENESAS_MODULE=y"));
    assert!(build.join("zephyr/zephyr.hex").is_file());
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
#[ignore = "downloads Zephyr; run explicitly"]
fn projects_share_a_workspace_only_with_the_same_manifest() {
    let env = Env::new();

    let a = env.project(&["--board", "esp32c3_devkitm"]);
    // init resolved the board in Zephyr's metadata and imported its HAL.
    let west_yml = fs::read_to_string(a.path().join("west.yml")).unwrap();
    assert!(west_yml.contains("- hal_espressif"), "{west_yml}");
    env.sync(a.path());
    let state_a = read_json(&a.path().join(".zem/state.json"));
    let workspace = PathBuf::from(state_a["workspace"]["path"].as_str().unwrap());
    let marker = read_json(&workspace.join(".zem-store.json"));
    assert!(
        marker["blobs_fetched"]
            .as_array()
            .unwrap()
            .contains(&"hal_espressif".into())
    );
    assert!(
        workspace
            .join("modules/hal/espressif/zephyr/blobs")
            .exists()
    );
    assert_eq!(state_a["targets"][0]["soc"], "esp32c3");
    assert!(
        PathBuf::from(state_a["zephyr_base"].as_str().unwrap())
            .join("VERSION")
            .is_file()
    );
    let lock = fs::read_to_string(a.path().join("zem.lock")).unwrap();
    assert!(lock.contains("name = \"hal_espressif\""), "{lock}");

    let started = Instant::now();
    let second = env.sync(a.path());
    assert!(second.contains("up to date"), "{second}");
    assert!(
        started.elapsed().as_secs() < 30,
        "no-op sync took {:?}",
        started.elapsed()
    );

    // Another board of the same vendor writes the same west.yml: one workspace.
    let b = env.project(&["--board", "esp32s3_devkitc"]);
    env.sync(b.path());
    let state_b = read_json(&b.path().join(".zem/state.json"));
    assert_eq!(state_a["workspace"]["key"], state_b["workspace"]["key"]);

    // A different manifest gets a workspace of its own; a's is untouched.
    let path = b.path().join("west.yml");
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("- hal_espressif", "- hal_espressif\n          - mbedtls");
    fs::write(&path, text).unwrap();
    env.sync(b.path());
    let state_b = read_json(&b.path().join(".zem/state.json"));
    assert_ne!(state_a["workspace"]["key"], state_b["workspace"]["key"]);
    assert!(state_b["modules"]["mbedtls"].is_string());
    let state_a = read_json(&a.path().join(".zem/state.json"));
    let modules_a: Vec<_> = state_a["modules"].as_object().unwrap().keys().collect();
    assert_eq!(modules_a, ["hal_espressif"]);
    env.zem(a.path())
        .args(["sync", "--locked"])
        .assert()
        .success();

    let registry = read_json(&env.home.join("projects.json"));
    assert!(registry["projects"].as_object().unwrap().len() >= 2);
}
