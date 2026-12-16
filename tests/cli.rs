use std::fs;
use std::path::Path;

use assert_cmd::Command;
use predicates::prelude::*;
use tempfile::TempDir;

struct Sandbox {
    project: TempDir,
    zem_home: TempDir,
}

impl Sandbox {
    fn new() -> Self {
        Sandbox {
            project: tempfile::tempdir().unwrap(),
            zem_home: tempfile::tempdir().unwrap(),
        }
    }

    fn zem(&self) -> Command {
        let mut cmd = Command::cargo_bin("zem").unwrap();
        cmd.current_dir(self.project.path())
            .env("ZEM_HOME", self.zem_home.path())
            .env_remove("ZEM_ZEPHYR_VERSION")
            .env("NO_COLOR", "1");
        cmd
    }

    fn path(&self) -> &Path {
        self.project.path()
    }

    fn init(&self, board: &str) {
        self.zem()
            .args([
                "init",
                "--yes",
                "--offline",
                "--name",
                "demo",
                "--board",
                board,
            ])
            .assert()
            .success();
    }
}

#[test]
fn init_writes_config_and_gitignore() {
    let sb = Sandbox::new();
    sb.zem()
        .args([
            "init",
            "--yes",
            "--offline",
            "--name",
            "blinky",
            "--board",
            "esp32s3_devkitc",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("looked up in the Zephyr tree"));

    // Written as typed: sync adds the default CPU cluster from the tree.
    let config = fs::read_to_string(sb.path().join("zem.toml")).unwrap();
    assert!(
        config.contains(r#"boards = ["esp32s3_devkitc"]"#),
        "{config}"
    );
    assert!(!config.contains("[blobs]"), "{config}");
    // Offline, the board's modules are unknown: Zephyr is imported without any.
    let west_yml = fs::read_to_string(sb.path().join("west.yml")).unwrap();
    assert!(west_yml.contains("revision: v4.2.0\n"), "{west_yml}");
    assert!(!west_yml.contains("\n      import:"), "{west_yml}");
    assert_eq!(
        fs::read_to_string(sb.path().join(".gitignore")).unwrap(),
        "build/\n"
    );
}

#[test]
fn init_refuses_to_overwrite_without_force() {
    let sb = Sandbox::new();
    sb.init("esp32c3_devkitm");
    sb.zem()
        .args(["init", "--yes", "--offline", "--board", "esp32c3_devkitm"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exists"));
    let west_yml = sb.path().join("west.yml");
    let mine =
        "manifest:\n  projects:\n    - name: zephyr\n      url: https://example.com/zephyr\n";
    fs::write(&west_yml, mine).unwrap();
    sb.zem()
        .args(["init", "--yes", "--board", "esp32c6_devkitc", "--force"])
        .assert()
        .success()
        .stdout(predicate::str::contains("kept as it is"));
    assert!(
        fs::read_to_string(sb.path().join("zem.toml"))
            .unwrap()
            .contains("esp32c6_devkitc")
    );
    assert_eq!(fs::read_to_string(&west_yml).unwrap(), mine);
}

#[test]
fn init_requires_board_when_not_interactive() {
    let sb = Sandbox::new();
    sb.zem()
        .args(["init", "--yes"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--board"));
    assert!(!sb.path().join("zem.toml").exists());
}

#[test]
fn init_leaves_unknown_socs_to_sync() {
    // The tree decides whether the SoC's vendor is supported; init only says so.
    let sb = Sandbox::new();
    sb.zem()
        .args([
            "init",
            "--yes",
            "--offline",
            "--board",
            "nrf52840dk/nrf52840",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("looked up in the Zephyr tree"))
        .stdout(predicate::str::contains("espressif (soc/espressif)"));
}

#[test]
fn init_rejects_old_zephyr() {
    let sb = Sandbox::new();
    sb.zem()
        .args([
            "init",
            "--yes",
            "--offline",
            "--board",
            "esp32c3_devkitm",
            "--zephyr-version",
            "v3.7.0",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("v4.0 or later"));
    assert!(!sb.path().join("zem.toml").exists());
}

#[test]
fn sync_dry_run_shows_shared_locations() {
    let sb = Sandbox::new();
    sb.init("esp32c3_devkitm");
    sb.zem()
        .args(["sync", "--dry-run"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "resolved from the Zephyr tree during sync",
        ))
        .stdout(predicate::str::contains("zephyr v4.2.0, 1 projects"))
        .stdout(predicate::str::contains(
            "decided once sync pins west.yml's branches and tags",
        ));
    assert!(
        fs::read_dir(sb.zem_home.path()).unwrap().next().is_none(),
        "dry run must not touch ZEM_HOME"
    );
    assert!(
        !sb.path().join(".zem").exists(),
        "dry run must not create .zem/"
    );
}

#[test]
fn projects_with_the_same_manifest_share_a_workspace() {
    let a = Sandbox::new();
    let b = Sandbox::new();
    let c = Sandbox::new();
    a.init("esp32c3_devkitm");
    b.init("esp32s3_devkitc");
    c.init("esp32c3_devkitm");
    let sha = "413b789deb391d3a37d06b463288a5fe765ee57e";
    let manifest = |allowlist: &str| {
        format!(
            "manifest:\n  projects:\n    - name: zephyr\n      url: https://github.com/zephyrproject-rtos/zephyr\n      revision: {sha}\n      import:\n        name-allowlist: [{allowlist}]\n"
        )
    };
    fs::write(a.path().join("west.yml"), manifest("hal_espressif")).unwrap();
    // Layout and comments do not matter, only the manifest's content.
    fs::write(
        b.path().join("west.yml"),
        format!("# mine\n{}", manifest("hal_espressif"))
            .replace("[hal_espressif]", "\n          - hal_espressif"),
    )
    .unwrap();
    fs::write(
        c.path().join("west.yml"),
        manifest("hal_espressif, mbedtls"),
    )
    .unwrap();

    let workspace_line = |sb: &Sandbox| {
        let out = sb
            .zem()
            .args(["sync", "--dry-run"])
            .env("ZEM_HOME", "/shared/zem")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .find(|l| l.trim_start().starts_with("workspace"))
            .unwrap()
            .to_string()
    };
    assert!(workspace_line(&a).contains("ws-"), "{}", workspace_line(&a));
    assert_eq!(workspace_line(&a), workspace_line(&b));
    assert_ne!(workspace_line(&a), workspace_line(&c));
}

#[test]
fn sync_needs_west_yml_and_the_new_zem_toml() {
    let sb = Sandbox::new();
    sb.init("esp32c3_devkitm");
    fs::remove_file(sb.path().join("west.yml")).unwrap();
    sb.zem()
        .args(["sync", "--dry-run"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("west.yml not found"));

    fs::write(
        sb.path().join("zem.toml"),
        "schema = 1\n[project]\nname = \"old\"\n[target]\nboard = \"esp32c3_devkitm\"\n",
    )
    .unwrap();
    sb.zem()
        .args(["sync", "--dry-run"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("zem init --force"));
}

#[test]
fn sync_rejects_self_imports() {
    let sb = Sandbox::new();
    sb.init("esp32c3_devkitm");
    fs::write(
        sb.path().join("west.yml"),
        "manifest:\n  projects:\n    - name: zephyr\n      url: https://x/zephyr\n  self:\n    import: submanifests\n",
    )
    .unwrap();
    sb.zem()
        .args(["sync", "--dry-run"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("self: import"));
}

#[test]
fn sync_finds_config_from_subdirectory() {
    let sb = Sandbox::new();
    sb.init("esp32c3_devkitm");
    let sub = sb.path().join("src");
    fs::create_dir_all(&sub).unwrap();
    sb.zem()
        .current_dir(&sub)
        .args(["sync", "--dry-run"])
        .assert()
        .success();
}

#[test]
fn sync_rejects_zem_home_in_project_state_dir() {
    let sb = Sandbox::new();
    sb.init("esp32c3_devkitm");
    sb.zem()
        .env("ZEM_HOME", sb.path().join(".zem"))
        .args(["sync", "--dry-run"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("collides"));
}

#[test]
fn sync_reports_config_errors_with_location() {
    let sb = Sandbox::new();
    sb.init("esp32c3_devkitm");
    let path = sb.path().join("zem.toml");
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("[target]\n", "[target]\ndirr = \"x\"\n");
    fs::write(&path, text).unwrap();
    sb.zem()
        .args(["sync", "--dry-run"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("dirr"));
}

#[cfg(unix)]
#[test]
fn sync_without_git_fails_before_downloading() {
    let sb = Sandbox::new();
    sb.init("esp32c3_devkitm");
    let empty_path = tempfile::tempdir().unwrap();
    sb.zem()
        .env("PATH", empty_path.path())
        .arg("sync")
        .assert()
        .failure()
        .stderr(predicate::str::contains("git was not found"));
    let ignore = fs::read_to_string(sb.path().join(".zem").join(".gitignore")).unwrap();
    assert!(ignore.lines().any(|l| l == "*"));
    assert!(
        fs::read_dir(sb.zem_home.path().join("venvs"))
            .unwrap()
            .next()
            .is_none()
    );
    assert!(!sb.zem_home.path().join("tools").join("uv").exists());
}

#[test]
fn cache_commands_work_on_an_empty_home() {
    let sb = Sandbox::new();
    sb.zem()
        .args(["cache", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("0 project(s) registered"));
    fs::create_dir_all(sb.zem_home.path().join("venvs/py3.12-orphan")).unwrap();
    sb.zem()
        .args(["cache", "gc", "--dry-run"])
        .assert()
        .success()
        .stdout(predicate::str::contains("would remove venv py3.12-orphan"));
    assert!(sb.zem_home.path().join("venvs/py3.12-orphan").is_dir());
    sb.zem().args(["cache", "gc"]).assert().success();
    assert!(!sb.zem_home.path().join("venvs/py3.12-orphan").exists());
    sb.zem()
        .args(["cache", "gc"])
        .assert()
        .success()
        .stdout(predicate::str::contains("nothing to clean up"));
}

#[cfg(unix)]
#[test]
fn locked_sync_requires_a_lockfile() {
    let sb = Sandbox::new();
    sb.init("esp32c3_devkitm");
    sb.zem()
        .args(["sync", "--locked"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("zem.lock not found"));
    sb.zem()
        .args(["sync", "--locked", "--update"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
}

#[test]
fn branch_revisions_use_the_locked_commit() {
    let sb = Sandbox::new();
    sb.zem()
        .args([
            "init",
            "--yes",
            "--offline",
            "--name",
            "demo",
            "--board",
            "esp32c3_devkitm",
            "--zephyr-version",
            "main",
        ])
        .assert()
        .success();
    sb.zem()
        .args(["sync", "--dry-run"])
        .assert()
        .success()
        .stdout(predicate::str::contains("decided once sync pins"))
        .stdout(predicate::str::contains("none (created by sync)"));

    let west_yml = fs::read(sb.path().join("west.yml")).unwrap();
    let lock = |sha256: &str| {
        format!(
            r#"version = 2
[manifest]
sha256 = "{sha256}"
[[projects]]
name = "zephyr"
url = "https://github.com/zephyrproject-rtos/zephyr"
commit = "02f236e1206013b780c522f4edc47badbaeb2a62"
[sdk]
version = "0.17.2"
toolchains = ["riscv64-zephyr-elf"]
[python]
version = "3.12"
packages = []
"#
        )
    };
    fs::write(
        sb.path().join("zem.lock"),
        lock(&zem::home::keys::sha256_hex(&west_yml)),
    )
    .unwrap();
    sb.zem()
        .args(["sync", "--dry-run"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "workspaces{}ws-",
            std::path::MAIN_SEPARATOR
        )))
        .stdout(predicate::str::contains("zem.lock (1 projects)"));

    // A lock made from another west.yml pins nothing.
    fs::write(sb.path().join("zem.lock"), lock(&"0".repeat(64))).unwrap();
    sb.zem()
        .args(["sync", "--dry-run"])
        .assert()
        .success()
        .stdout(predicate::str::contains("decided once sync pins"));

    fs::write(sb.path().join("zem.lock"), "version = 1\n").unwrap();
    sb.zem()
        .args(["sync", "--dry-run"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("zem.lock is invalid"));
}

/// A project whose `.zem/state.json` points at a fake ZEM_HOME, so build/run/env can be tested
/// without downloading anything. `west` is a script that prints its arguments.
#[cfg(unix)]
mod synced {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    pub fn setup(sb: &Sandbox) {
        setup_with(sb, "");
    }

    /// `extra_toml` is appended to the generated zem.toml before it is hashed into the state.
    pub fn setup_with(sb: &Sandbox, extra_toml: &str) {
        sb.init("esp32c3_devkitm");
        if !extra_toml.is_empty() {
            let path = sb.path().join("zem.toml");
            let text = fs::read_to_string(&path).unwrap();
            fs::write(&path, format!("{text}\n{extra_toml}")).unwrap();
        }
        write_state(sb);
    }

    /// Fake stores in ZEM_HOME and a `.zem/state.json` matching the current zem.toml.
    pub fn write_state(sb: &Sandbox) {
        write_state_boards(sb, &["esp32c3_devkitm"]);
    }

    /// Like `write_state`, as if sync had resolved these boards (zem.toml is not touched).
    pub fn write_state_boards(sb: &Sandbox, boards: &[&str]) {
        let home = fs::canonicalize(sb.zem_home.path()).unwrap();
        let ws = home.join("workspaces/ws-test");
        let venv = home.join("venvs/py3.12-test");
        let sdk = home.join("sdk/zephyr-sdk-0.17.2");
        for dir in [
            ws.join("zephyr"),
            ws.join("modules/hal/espressif"),
            ws.join("modules/crypto/mbedtls"),
            venv.join("bin"),
            sdk.join("riscv64-zephyr-elf/bin"),
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        let python = venv.join("bin/python");
        fs::write(&python, "#!/bin/sh\necho \"python $*\"\n").unwrap();
        fs::set_permissions(&python, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(
            sdk.join("riscv64-zephyr-elf/bin/riscv64-zephyr-elf-gcc"),
            "",
        )
        .unwrap();
        let west = venv.join("bin/west");
        fs::write(
            &west,
            "#!/bin/sh\necho \"west $*\"\necho \"sdk=$ZEPHYR_SDK_INSTALL_DIR base=$ZEPHYR_BASE idf=${IDF_PATH:-unset}\"\necho \"cwd=$(pwd -P)\"\necho \"westcfg=$WEST_CONFIG_LOCAL\"\necho \"gitdir=${GIT_DIR:-unset}\"\n",
        )
        .unwrap();
        fs::set_permissions(&west, fs::Permissions::from_mode(0o755)).unwrap();

        let config = fs::read_to_string(sb.path().join("zem.toml")).unwrap();
        let manifest = fs::read_to_string(sb.path().join("west.yml")).unwrap();
        let state = serde_json::json!({
            "schema": 3,
            "zem_version": "test",
            "config_hash": zem::config::content_hash(&config, &manifest),
            "zem_home": home,
            "targets": boards.iter().map(|b| serde_json::json!({
                "board": b,
                "soc": "esp32c3",
                "arch": "riscv",
                "toolchains": ["riscv64-zephyr-elf"]
            })).collect::<Vec<_>>(),
            "workspace": { "key": "ws-test", "path": ws },
            "zephyr_base": ws.join("zephyr"),
            "modules": { "hal_espressif": ws.join("modules/hal/espressif") },
            "venv": { "key": "py3.12-test", "path": venv },
            "sdk": { "key": "0.17.2", "path": sdk },
            "synced_at": 0
        });
        fs::create_dir_all(sb.path().join(".zem")).unwrap();
        fs::write(
            sb.path().join(".zem/state.json"),
            serde_json::to_vec_pretty(&state).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn west_build_uses_project_west_config_and_isolated_env() {
        let sb = Sandbox::new();
        sb.init("esp32c3_devkitm");
        write_state(&sb);
        let out = sb
            .zem()
            .env("IDF_PATH", "/bogus/esp-idf")
            .env("WEST_CONFIG_LOCAL", "/bogus/config")
            .args(["west", "build", "-p"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(stdout.contains("west build -p\n"), "{stdout}");
        assert!(stdout.contains("sdk/zephyr-sdk-0.17.2 base="), "{stdout}");
        assert!(stdout.contains("idf=unset"), "{stdout}");

        let root = fs::canonicalize(sb.path()).unwrap();
        let west_config = root.join(".zem/west-config");
        assert!(
            stdout.contains(&format!("westcfg={}\n", west_config.display())),
            "{stdout}"
        );
        let text = fs::read_to_string(&west_config).unwrap();
        assert!(text.contains("board = esp32c3_devkitm\n"), "{text}");
        assert!(!text.contains("project-filter"), "{text}");
        assert!(
            text.contains(&format!(
                "base = {}\n",
                fs::canonicalize(sb.zem_home.path())
                    .unwrap()
                    .join("workspaces/ws-test/zephyr")
                    .display()
            )),
            "{text}"
        );
        assert!(
            text.contains(&format!("dir-fmt = {}\n", root.join("build").display())),
            "{text}"
        );
        assert!(
            text.contains("-DCMAKE_FIND_USE_PACKAGE_REGISTRY=OFF\n"),
            "{text}"
        );
    }

    #[test]
    fn changed_build_settings_drop_the_cmake_cache() {
        let sb = Sandbox::new();
        sb.init("esp32c3_devkitm");
        write_state(&sb);
        let cache = sb.path().join("build/CMakeCache.txt");
        let build = || sb.zem().args(["west", "build"]).output().unwrap();

        assert!(build().status.success());
        fs::create_dir_all(cache.parent().unwrap()).unwrap();
        fs::write(&cache, "").unwrap();
        assert!(build().status.success());
        assert!(cache.exists(), "unchanged settings must keep the build");

        let state_path = sb.path().join(".zem/state.json");
        let state = fs::read_to_string(&state_path).unwrap();
        fs::write(
            &state_path,
            state.replace(
                "\"board\": \"esp32c3_devkitm\"",
                "\"board\": \"esp32c3_devkitm/other\"",
            ),
        )
        .unwrap();
        let out = build();
        assert!(out.status.success(), "{out:?}");
        assert!(!cache.exists(), "a changed board must force a reconfigure");
        assert!(String::from_utf8_lossy(&out.stderr).contains("reconfigures"));
    }

    fn two_boards(sb: &Sandbox) {
        sb.init("esp32c3_devkitm");
        write_state_boards(sb, &["esp32c3_devkitm", "esp32s3_devkitc/esp32s3/procpu"]);
    }

    #[test]
    fn several_boards_need_b_to_build() {
        let sb = Sandbox::new();
        two_boards(&sb);
        sb.zem()
            .args(["west", "build"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("needs `-b <board>`"))
            .stderr(predicate::str::contains("esp32s3_devkitc/esp32s3/procpu"))
            .stderr(predicate::str::contains(
                "zem west build -b esp32c3_devkitm",
            ));
        // Other west commands take no board.
        sb.zem().args(["west", "flash"]).assert().success();
        sb.zem()
            .args(["west", "build", "--help"])
            .assert()
            .success();
    }

    #[test]
    fn b_selects_a_declared_board_in_any_spelling() {
        let sb = Sandbox::new();
        two_boards(&sb);
        for form in [
            vec!["-b", "esp32s3_devkitc"],
            vec!["-besp32s3_devkitc"],
            vec!["--board=esp32s3_devkitc/esp32s3/procpu"],
            vec!["-nb", "esp32s3_devkitc"],
            vec!["--bo", "esp32c3_devkitm"],
            vec!["-p", "-b", "esp32c3_devkitm", "--", "-DX=1"],
        ] {
            let out = sb
                .zem()
                .arg("west")
                .arg("build")
                .args(&form)
                .output()
                .unwrap();
            assert!(out.status.success(), "{form:?}: {out:?}");
        }
        // The west config has no default board with several.
        let text = fs::read_to_string(sb.path().join(".zem/west-config")).unwrap();
        assert!(!text.contains("board ="), "{text}");
    }

    #[test]
    fn an_undeclared_board_is_refused_with_the_declared_ones() {
        let sb = Sandbox::new();
        two_boards(&sb);
        sb.zem()
            .args(["west", "build", "-b", "xiao_esp32c3"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("not one of the project's boards"))
            .stderr(predicate::str::contains("esp32c3_devkitm, esp32s3_devkitc"))
            .stderr(predicate::str::contains("zem sync"));
        // `--` hands the rest to CMake, which is not checked.
        sb.zem()
            .args([
                "west",
                "build",
                "-b",
                "esp32c3_devkitm",
                "--",
                "-b",
                "other",
            ])
            .assert()
            .success();
    }

    #[test]
    fn an_existing_build_directory_needs_no_b() {
        let sb = Sandbox::new();
        two_boards(&sb);
        // The first command writes the west config (and would drop an older cache).
        sb.zem().args(["west", "flash"]).assert().success();
        fs::create_dir_all(sb.path().join("build")).unwrap();
        fs::write(
            sb.path().join("build/CMakeCache.txt"),
            "BOARD:STRING=esp32c3_devkitm\n",
        )
        .unwrap();
        sb.zem().args(["west", "build"]).assert().success();
        sb.zem()
            .args(["west", "build", "-d", "other"])
            .assert()
            .failure();
        fs::create_dir_all(sb.path().join("other")).unwrap();
        fs::write(
            sb.path().join("other/CMakeCache.txt"),
            "BOARD:STRING=esp32s3_devkitc/esp32s3/procpu\n",
        )
        .unwrap();
        sb.zem()
            .args(["west", "build", "-d", "other"])
            .assert()
            .success();
        sb.zem()
            .args(["west", "build", "--build-dir=other"])
            .assert()
            .success();
        // A cache of a board that is no longer declared is refused, not built.
        fs::write(
            sb.path().join("other/CMakeCache.txt"),
            "BOARD:STRING=xiao_esp32c3\n",
        )
        .unwrap();
        sb.zem()
            .args(["west", "build", "-d", "other"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("xiao_esp32c3"))
            .stderr(predicate::str::contains("not one of the project's boards"));
    }

    #[test]
    fn one_board_builds_without_b_as_before() {
        let sb = Sandbox::new();
        sb.init("esp32c3_devkitm");
        write_state(&sb);
        sb.zem().args(["west", "build"]).assert().success();
        sb.zem()
            .args(["west", "build", "-b", "esp32c3_devkitm"])
            .assert()
            .success();
        sb.zem()
            .args(["west", "build", "-b", "nope"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("not one of the project's boards"));
        let text = fs::read_to_string(sb.path().join(".zem/west-config")).unwrap();
        assert!(text.contains("board = esp32c3_devkitm\n"), "{text}");
    }

    #[test]
    fn run_uses_isolated_environment() {
        let sb = Sandbox::new();
        setup(&sb);
        let out = sb
            .zem()
            .env("IDF_PATH", "/bogus/esp-idf")
            .env("VIRTUAL_ENV", "/bogus/venv")
            .args(["run", "env"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let env = String::from_utf8(out.stdout).unwrap();
        let var = |k: &str| {
            env.lines()
                .find_map(|l| l.strip_prefix(&format!("{k}=")))
                .map(str::to_string)
        };
        assert_eq!(var("IDF_PATH"), None);
        assert_eq!(var("ZEM_ACTIVE").as_deref(), Some("1"));
        assert!(var("VIRTUAL_ENV").unwrap().ends_with("venvs/py3.12-test"));
        assert!(
            var("PATH")
                .unwrap()
                .starts_with(&var("VIRTUAL_ENV").unwrap())
        );
        assert_eq!(var("ZEPHYR_TOOLCHAIN_VARIANT").as_deref(), Some("zephyr"));
    }

    #[test]
    fn strict_isolation_keeps_only_allowlisted_variables() {
        let sb = Sandbox::new();
        setup_with(
            &sb,
            "[env]\nisolation = \"strict\"\npassthrough = [\"MY_TOKEN\"]\n",
        );
        let out = sb
            .zem()
            .env("EDITOR", "vim")
            .env("MY_TOKEN", "t")
            .env("LC_ALL", "C")
            .args(["run", "env"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let env = String::from_utf8(out.stdout).unwrap();
        let has = |k: &str| env.lines().any(|l| l.starts_with(&format!("{k}=")));
        assert!(!has("EDITOR") && !has("NO_COLOR"), "{env}");
        assert!(has("MY_TOKEN") && has("LC_ALL") && has("PATH") && has("ZEPHYR_BASE"));

        sb.zem()
            .env("EDITOR", "vim")
            .args(["env", "--shell", "bash"])
            .assert()
            .success()
            .stdout(predicate::str::contains("EDITOR").not());
    }

    #[test]
    fn west_drops_git_repository_variables_but_run_keeps_them() {
        let sb = Sandbox::new();
        setup(&sb);
        sb.zem()
            .env("GIT_DIR", "/hook/.git")
            .args(["west", "build"])
            .assert()
            .success()
            .stdout(predicate::str::contains("gitdir=unset\n"));
        sb.zem()
            .env("GIT_INDEX_FILE", "/hook/index.tmp")
            .args(["run", "env"])
            .assert()
            .success()
            .stdout(predicate::str::contains("GIT_INDEX_FILE=/hook/index.tmp\n"));

        let kept = Sandbox::new();
        setup_with(&kept, "[env]\npassthrough = [\"GIT_DIR\"]\n");
        kept.zem()
            .env("GIT_DIR", "/hook/.git")
            .args(["west", "build"])
            .assert()
            .success()
            .stdout(predicate::str::contains("gitdir=/hook/.git\n"));
    }

    #[test]
    fn shell_refuses_to_nest() {
        let sb = Sandbox::new();
        setup(&sb);
        sb.zem()
            .env("ZEM_SHELL", "/some/project")
            .arg("shell")
            .assert()
            .failure()
            .stderr(predicate::str::contains("already inside a zem shell"));
    }

    #[test]
    fn west_passes_arguments_through_from_project_root() {
        let sb = Sandbox::new();
        setup(&sb);
        let sub = sb.path().join("src");
        fs::create_dir_all(&sub).unwrap();
        sb.zem()
            .current_dir(&sub)
            .args(["west", "espressif", "monitor", "-d", "--help"])
            .assert()
            .success()
            .stdout(predicate::str::contains(
                "west espressif monitor -d --help\n",
            ))
            .stdout(predicate::str::contains(format!(
                "cwd={}\n",
                fs::canonicalize(sb.path()).unwrap().display()
            )));
    }

    #[test]
    fn run_forwards_exit_code() {
        let sb = Sandbox::new();
        setup(&sb);
        sb.zem()
            .args(["run", "sh", "-c", "exit 7"])
            .assert()
            .code(7);
    }

    #[test]
    fn env_prints_unset_and_exports() {
        let sb = Sandbox::new();
        setup(&sb);
        sb.zem()
            .env("IDF_PATH", "/bogus/esp-idf")
            .args(["env", "--shell", "bash"])
            .assert()
            .success()
            .stdout(predicate::str::contains("unset IDF_PATH\n"))
            .stdout(predicate::str::contains("export ZEPHYR_BASE='"));
        sb.zem()
            .args(["env", "--shell", "json"])
            .assert()
            .success()
            .stdout(predicate::str::contains("\"ZEM_ACTIVE\": \"1\""));
    }

    #[test]
    fn stale_config_requires_sync() {
        let sb = Sandbox::new();
        setup(&sb);
        for file in ["zem.toml", "west.yml"] {
            let path = sb.path().join(file);
            let original = fs::read_to_string(&path).unwrap();
            fs::write(&path, format!("{original}\n# edited\n")).unwrap();
            sb.zem()
                .args(["west", "build"])
                .assert()
                .failure()
                .stderr(predicate::str::contains("zem.toml or west.yml changed"))
                .stderr(predicate::str::contains("zem sync"));
            fs::write(&path, original).unwrap();
        }
    }
}

#[test]
fn west_update_is_left_to_sync() {
    let sb = Sandbox::new();
    sb.init("esp32c3_devkitm");
    for args in [
        &["west", "update"][..],
        &["west", "-v", "update", "-k"],
        &["west", "init"],
    ] {
        sb.zem()
            .args(args)
            .assert()
            .failure()
            .stderr(predicate::str::contains("is managed by zem"))
            .stderr(predicate::str::contains("zem sync"));
    }
    // Asking for help is not updating.
    sb.zem()
        .args(["west", "update", "-h"])
        .assert()
        .stderr(predicate::str::contains("is managed by zem").not());
}

#[test]
fn west_without_sync_points_to_sync() {
    let sb = Sandbox::new();
    sb.init("esp32c3_devkitm");
    sb.zem()
        .args(["west", "build"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("not been synced"));
}

#[test]
fn init_scaffolds_app_only_when_missing() {
    let sb = Sandbox::new();
    sb.init("esp32c3_devkitm");
    assert!(sb.path().join("src/main.c").is_file());
    assert!(
        fs::read_to_string(sb.path().join("CMakeLists.txt"))
            .unwrap()
            .contains("project(demo)")
    );

    let other = Sandbox::new();
    fs::write(other.path().join("CMakeLists.txt"), "# mine\n").unwrap();
    other.init("esp32c3_devkitm");
    assert_eq!(
        fs::read_to_string(other.path().join("CMakeLists.txt")).unwrap(),
        "# mine\n"
    );
    assert!(!other.path().join("src/main.c").exists());
}

#[test]
fn doctor_runs_without_project() {
    let sb = Sandbox::new();
    sb.zem()
        .arg("doctor")
        .assert()
        .stdout(predicate::str::contains("ZEM_HOME"))
        .stdout(predicate::str::contains("zem init"));
}

mod versions {
    use super::*;

    const SHA: &str = "413b789deb391d3a37d06b463288a5fe765ee57e";

    /// A fresh release list, so `zem use` / `zem list` never reach the network.
    fn seed_tags(sb: &Sandbox, tags: &[&str]) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let cache = serde_json::json!({
            "schema": 1,
            "url": "https://github.com/zephyrproject-rtos/zephyr",
            "fetched_at": now,
            "tags": tags,
        });
        let dir = sb.zem_home.path().join("cache");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("zephyr-tags.json"), cache.to_string()).unwrap();
    }

    fn seed(sb: &Sandbox) {
        seed_tags(sb, &["v4.0.0", "v4.1.0", "v4.2.0", "v4.2.1", "v4.3.0-rc1"]);
    }

    fn mark_installed(sb: &Sandbox, version: &str) {
        let dir = sb.zem_home.path().join("versions").join(version);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("state.json"), r#"{"complete": true}"#).unwrap();
    }

    fn version_file(dir: &Path) -> String {
        fs::read_to_string(dir.join(".zephyr-version")).unwrap()
    }

    #[test]
    fn use_writes_the_exact_version() {
        let sb = Sandbox::new();
        seed(&sb);
        for v in ["v4.2.1", "v4.3.0-rc1", SHA] {
            mark_installed(&sb, v);
        }
        sb.zem().args(["use", "4.2"]).assert().success();
        assert_eq!(version_file(sb.path()), "v4.2.1\n");
        sb.zem().args(["use", "latest"]).assert().success();
        assert_eq!(version_file(sb.path()), "v4.2.1\n");
        sb.zem().args(["use", "4.3.0-rc1"]).assert().success();
        assert_eq!(version_file(sb.path()), "v4.3.0-rc1\n");
        sb.zem()
            .args(["use", &SHA.to_ascii_uppercase()])
            .assert()
            .success();
        assert_eq!(version_file(sb.path()), format!("{SHA}\n"));
    }

    #[test]
    fn use_refuses_unknown_and_unsupported_versions() {
        let sb = Sandbox::new();
        seed(&sb);
        for (spec, message) in [
            ("main", "is not a Zephyr version"),
            ("4.9", "no release matching `v4.9`"),
            ("v4.9.0", "no release matching `v4.9.0`"),
            ("v3.7.0", "v4.0 or later"),
        ] {
            sb.zem()
                .args(["use", spec])
                .assert()
                .failure()
                .stderr(predicate::str::contains(message));
        }
        assert!(!sb.path().join(".zephyr-version").exists());
    }

    #[test]
    fn installed_versions_need_no_release_list() {
        let sb = Sandbox::new();
        mark_installed(&sb, "v4.1.0");
        // No release list cached: an installed version is written without one.
        sb.zem().args(["use", "v4.1.0"]).assert().success();
        assert_eq!(version_file(sb.path()), "v4.1.0\n");
    }

    #[test]
    fn use_from_a_subfolder_updates_the_projects_file() {
        let sb = Sandbox::new();
        seed(&sb);
        mark_installed(&sb, "v4.1.0");
        mark_installed(&sb, "v4.2.0");
        sb.zem().args(["use", "v4.1.0"]).assert().success();
        let sub = sb.path().join("src");
        fs::create_dir_all(&sub).unwrap();
        sb.zem()
            .current_dir(&sub)
            .args(["use", "v4.2.0"])
            .assert()
            .success();
        assert_eq!(version_file(sb.path()), "v4.2.0\n");
        assert!(!sub.join(".zephyr-version").exists());
    }

    #[test]
    fn current_reports_the_source() {
        let sb = Sandbox::new();
        seed(&sb);
        sb.zem()
            .arg("current")
            .assert()
            .failure()
            .stderr(predicate::str::contains("no Zephyr version is set"))
            .stderr(predicate::str::contains("zem use"));

        mark_installed(&sb, "v4.0.0");
        sb.zem()
            .args(["use", "--global", "v4.0.0"])
            .assert()
            .success();
        assert_eq!(
            fs::read_to_string(sb.zem_home.path().join("version")).unwrap(),
            "v4.0.0\n"
        );
        fs::remove_dir_all(sb.zem_home.path().join("versions/v4.0.0")).unwrap();
        sb.zem()
            .arg("current")
            .assert()
            .success()
            .stdout(predicate::str::starts_with("v4.0.0 ("))
            .stdout(predicate::str::contains("version)"))
            .stderr(predicate::str::contains(
                "v4.0.0 is not installed; run `zem install`",
            ));

        mark_installed(&sb, "v4.2.0");
        sb.zem().args(["use", "v4.2.0"]).assert().success();
        sb.zem()
            .arg("current")
            .assert()
            .success()
            .stdout(predicate::str::contains("v4.2.0 ("))
            .stdout(predicate::str::contains(".zephyr-version)"))
            .stderr(predicate::str::is_empty());

        sb.zem()
            .env("ZEM_ZEPHYR_VERSION", "v4.1.0")
            .arg("current")
            .assert()
            .success()
            .stdout(predicate::str::contains("v4.1.0 (ZEM_ZEPHYR_VERSION)"));
        sb.zem()
            .env("ZEM_ZEPHYR_VERSION", "main")
            .arg("current")
            .assert()
            .failure()
            .stderr(predicate::str::contains("ZEM_ZEPHYR_VERSION: `main`"));
    }

    #[test]
    fn current_rejects_a_hand_edited_branch() {
        let sb = Sandbox::new();
        fs::write(sb.path().join(".zephyr-version"), "main\n").unwrap();
        sb.zem()
            .arg("current")
            .assert()
            .failure()
            .stderr(predicate::str::contains("`main` is not a Zephyr version"));
    }

    #[test]
    fn zem_05_projects_are_refused_with_directions() {
        let sb = Sandbox::new();
        seed(&sb);
        mark_installed(&sb, "v4.2.0");
        fs::write(sb.path().join("zem.toml"), "").unwrap();
        sb.zem()
            .arg("current")
            .assert()
            .failure()
            .stderr(predicate::str::contains("zem 0.5 project"))
            .stderr(predicate::str::contains("zem use <version>"));
        sb.zem()
            .args(["use", "v4.2.0"])
            .assert()
            .success()
            .stderr(predicate::str::contains("delete zem.toml"));
        assert_eq!(version_file(sb.path()), "v4.2.0\n");
    }

    #[test]
    fn list_marks_current_and_installed() {
        let sb = Sandbox::new();
        seed(&sb);
        mark_installed(&sb, "v4.1.0");
        mark_installed(&sb, SHA);
        sb.zem().args(["use", "v4.1.0"]).assert().success();

        let out = sb.zem().arg("list").assert().success();
        let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
        assert_eq!(
            stdout,
            "  v4.2.1\n  v4.2.0\n* v4.1.0   installed\n  v4.0.0\n"
        );

        sb.zem()
            .args(["list", "--all"])
            .assert()
            .success()
            .stdout(predicate::str::starts_with("  v4.3.0-rc1\n  v4.2.1\n"));

        let out = sb.zem().args(["list", "--installed"]).assert().success();
        let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
        assert_eq!(stdout.lines().collect::<Vec<_>>().len(), 2, "{stdout}");
        assert!(stdout.starts_with("* v4.1.0"), "{stdout}");
        assert!(stdout.contains(SHA), "{stdout}");
    }

    #[test]
    fn install_of_an_installed_version_does_nothing() {
        let sb = Sandbox::new();
        seed(&sb);
        mark_installed(&sb, "v4.2.1");
        sb.zem()
            .args(["install", "4.2"])
            .assert()
            .success()
            .stdout(predicate::str::contains("v4.2.1 is already installed"));
        fs::write(sb.path().join(".zephyr-version"), "v4.2.1\n").unwrap();
        sb.zem()
            .arg("install")
            .assert()
            .success()
            .stdout(predicate::str::contains("v4.2.1 is already installed"));
    }

    #[test]
    fn install_without_a_version_needs_one_set() {
        let sb = Sandbox::new();
        sb.zem()
            .arg("install")
            .assert()
            .failure()
            .stderr(predicate::str::contains("no Zephyr version is set"));
    }

    #[test]
    fn uninstall_keeps_what_the_global_default_uses() {
        let sb = Sandbox::new();
        mark_installed(&sb, "v4.2.0");
        let dir = sb.zem_home.path().join("versions/v4.2.0");
        fs::write(sb.zem_home.path().join("version"), "v4.2.0\n").unwrap();
        sb.zem()
            .args(["uninstall", "v4.2.0"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("still used by"))
            .stderr(predicate::str::contains("global default"));
        assert!(dir.is_dir());
        sb.zem()
            .args(["uninstall", "--force", "v4.2.0"])
            .assert()
            .success();
        assert!(!dir.exists());
        sb.zem()
            .args(["uninstall", "v4.2.0"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("v4.2.0 is not installed"));
    }

    #[test]
    fn uninstall_takes_only_exact_versions() {
        let sb = Sandbox::new();
        mark_installed(&sb, "v4.2.0");
        for spec in ["4.2", "latest", "4.2.0"] {
            sb.zem()
                .args(["uninstall", spec])
                .assert()
                .failure()
                .stderr(predicate::str::contains("is not a Zephyr version"));
        }
        assert!(sb.zem_home.path().join("versions/v4.2.0").is_dir());
    }

    #[test]
    fn boards_need_an_installed_version() {
        let sb = Sandbox::new();
        fs::write(sb.path().join(".zephyr-version"), "v4.2.0\n").unwrap();
        for args in [&["board", "add", "xiao_esp32c3"][..], &["board", "list"]] {
            sb.zem()
                .args(args)
                .assert()
                .failure()
                .stderr(predicate::str::contains("v4.2.0 is not installed"))
                .stderr(predicate::str::contains("zem install v4.2.0"));
        }
    }
}
