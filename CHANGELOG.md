# Changelog

Releases before 0.3.0 are listed on the [GitHub releases page](https://github.com/k-sukke/zem/releases).

## 0.6.0

zem is now a version manager for Zephyr, in the spirit of rustup and nvm: a project pins its Zephyr in
`.zephyr-version`, each version is set up once in `~/.zem/versions/`, and boards fetch what they need as they are
built. zem 0.5's project mode is gone; there is no migration (see "Upgrading from zem 0.5" in the README).

### Changed

- **`.zephyr-version` replaces `zem.toml`, `zem.lock` and the project's `west.yml`.** The file holds one exact
  release tag (`v4.2.1`) or a full commit SHA. zem looks for it in the current folder and its parents (up to the
  home directory); `ZEM_ZEPHYR_VERSION` overrides it and `~/.zem/version` (`zem use --global`) applies where there
  is none. In a zem 0.5 project (`zem.toml` or `zem.lock`), every command stops and says to run `zem use`.
- **One environment per Zephyr version** in `~/.zem/versions/<version>/`: a west workspace with Zephyr and only the
  HALs boards asked for, a venv (Python 3.12, west, Zephyr's base and run-test requirements, cmake, ninja) and the
  SDK Zephyr names, shared by versions. Projects on one version share its environment. Shared workspaces,
  per-manifest venvs, shared checkouts and `zem init`'s board index are gone; `zem cache gc` removes them.
- **`zem west build` fetches what the board needs first** (its HAL and the HAL's Python requirements, its
  toolchain), taking the board from `-b` or the build directory's CMake cache. In a terminal it asks once; blob
  licenses of a HAL fetched just then are asked per module. Without a terminal it fetches nothing and names the
  `zem board add` command to run. Any board of the version can be built: there is no list of declared boards, and
  `-b` is no longer required when a project had several.
- **Project data moved to `~/.zem/projects/`.** The west config, the activate scripts and `zem shell`'s rc files
  are no longer in the project's `.zem/`, and zem no longer adds `.zem/` to `.gitignore`. `zem env --path` prints
  the activate script for a shell.
- `zem init [VERSION]` creates the hello world app and `.zephyr-version`, then installs the version (`--no-install`
  skips that). It no longer asks for a board or writes a west.yml.
- `zem cache list` shows each version with its HALs, toolchains and the projects that use it. `zem cache gc`
  removes versions no project (and not the global default) uses, the SDKs and toolchains only they used, the data
  of projects that no longer exist, interrupted installs and what zem 0.5 left in `~/.zem`.
- `zem doctor` checks where the version comes from, the version's environment (venv, Zephyr's commit, HALs, SDK
  and toolchains) and that the project's data directory is writable, and reads the board for its flash checks from
  the CMake cache.

### Removed

- `zem sync`, `zem.toml`, `zem.lock` and the project's `west.yml`: forks, private modules and company manifests
  cannot be used for now.
- `[env]`: strict isolation, `passthrough` and `set`. Set variables in your own shell; zem still drops the
  variables of other Zephyr, ESP-IDF and Python setups.
- `[python].build_tools = "host"` and `[python].requirements`: cmake and ninja come from the version's venv.

### Added

- `zem list [--all | --installed]`: Zephyr's releases from `git ls-remote` (cached for a day), the installed ones
  and the current one marked.
- `zem use [--global] <version>`: pins `4.2` (the newest v4.2.x), `v4.2.0`, `latest` or a commit SHA, and installs it.
  Installed versions switch offline.
- `zem current`, `zem install [version]`, `zem uninstall [--force] <version>` (refused while a project or the
  global default uses the version).
- `zem board add <board>... [--accept-blobs[=MODULE,...]]` and `zem board list [--all] [filter]`.

### Added (vendors)

- **Renesas.** A third vendor profile (`soc/renesas`, `hal_renesas` plus CMSIS on Arm): `fpb_ra6e2`, `fpb_ra4e1`, `ek_ra6m5`,
  `ek_ra8m1` and other Renesas boards of the tree. Built, flashed and booted on an FPB-RA6E2
  (console on the J-Link OB's virtual COM port) and an FPB-RA4E1 (console over RTT; RTT also read on the FPB-RA6E2; the README has the J-Link
  settings it needs and a workaround for `west rtt` on macOS before Zephyr v4.4.0) with `zem west flash` and the
  board's J-Link OB; the SEGGER J-Link Software is installed by the user. RX, RZ, R-Car and SmartBond are untested.
- `zem doctor` names SEGGER J-Link and Renesas USB devices, and checks `rfp-cli` for the `rfp` runner.

### Fixed

- **Zephyr SDK 1.x.** Setting up Zephyr v4.4 failed (SDK 1.0.1) with no asset
  `toolchain_macos-aarch64_arm-zephyr-eabi`: SDK 1.0 renamed its toolchain assets
  (`toolchain_gnu_<host>_<toolchain>`) and keeps toolchains under `gnu/`. zem no longer spells either out per
  release: it takes the toolchain asset from the names in the release's `sha256.sum` and unpacks it where the SDK's
  own cmake (`TOOLCHAIN_HOME` in `cmake/zephyr[/gnu]/generic.cmake`) looks for toolchains. SDK 0.17 is unchanged.

- Boards with revisions whose twister file names one revision (`rsk_rx130@512kb`) now get their architecture from
  it instead of stopping with an unknown architecture.

## 0.5.0

### Changed

- **`zem.toml` declares only the environment zem builds.** Sources stay in `west.yml`; `zem.toml` now has
  `[target]`, `[sdk]`, `[python]` and `[env]`. Old `zem.toml` and `.zem/state.json` files are not read: edit
  `zem.toml` as below, or recreate it with `zem init --force`, then run `zem sync`.
  - `[target].board = "x"` becomes `[target].boards = ["x"]`. `zem sync` provisions every listed board: the SDK gets
    the toolchains of all of them, and each board is looked up on its own (the error names the one that fails).
    `zem.lock` records the toolchains of all boards.
  - `[build]` is gone. The build directory is `build`; pass `-d` to `west build` for another one, and CMake
    arguments after `--` (`zem west build -- -DFOO=bar`).
  - `[blobs]` is gone. Blob licenses are asked at `zem sync` in a terminal, per module, and only for blobs that are
    not in the workspace yet (`--update` asks again). Without a terminal nothing is fetched and sync only warns; pass
    `zem sync --accept-blobs` (all) or `--accept-blobs=hal_espressif,...` (named) to accept. The answer is not saved
    anywhere, so CI passes the flag on every sync. Every project of west.yml whose `zephyr/module.yml` lists blobs
    is offered, not only the board vendor's.
  - `zem init` writes `[target]`, `[sdk]` and `[python]` with their default values, so the tool versions are
    explicit in `zem.toml`.
- **`zem west build` checks `-b`.** With one board declared nothing changes, and an undeclared `-b` is refused. With
  several, `-b <board>` says which to build (`west`'s `build.board` default is only written for a single board), and
  a board that is not in `[target].boards` is refused, since no toolchain was installed for it. A build directory
  that already exists knows its board, so rebuilding it needs no `-b`. `zem run`, `zem shell` and plain `west` are not
  checked. Switching boards in one build directory keeps west's own error; use another `-d` or `west build -p`.

## 0.4.0

### Changed

- **Workspaces share project checkouts.** Each project at each commit is kept once in
  `~/.zem/checkouts/`; a workspace's project directories are copies of it that share its disk (APFS clones on
  macOS, hard links on Linux and Windows), so manifests that differ only in a few modules no longer each hold a full Zephyr,
  and a new manifest is filled from those checkouts before west fetches the rest. `zem cache list` / `gc` show and remove
  checkouts, and count a workspace's copies as the checkouts'. Blobs fetched into a copy are added to its checkout,
  so a new workspace with the same HAL commit does not download them again (sync shows "checked … (already
  present)"). `zem doctor` warns when copies in the project's workspace were changed.

- **zem uses the project's own `west.yml`.** Sources (Zephyr, modules, private repositories, forks, a company
  manifest to import) are listed in `west.yml` at the project root, which zem never edits; `zem.toml` keeps only
  what west.yml cannot say. Old `zem.toml`, `zem.lock` and `.zem/state.json` files are not read: recreate
  `zem.toml` with `zem init --force` and run `zem sync`.
  - `zem.toml` drops `schema`, `[project]`, `[zephyr]`, `[modules]`, `[target].arch` and `[target].board_roots`.
    `[blobs].accept_licenses` becomes `[blobs].accept`, a list of the modules whose blob licenses you accept (only
    their blobs are fetched); `--accept-blob-licenses` is gone. `[python].install_cmake_ninja` becomes
    `build_tools = "venv" | "host"`, and `extra_requirements` becomes `requirements`, a list of requirements files.
    `[sdk].toolchains` adds toolchains to the board's.
  - `zem init` writes a minimal `west.yml` importing only the modules the board needs, found in Zephyr's board
    metadata (`--offline` skips that), and keeps an existing `west.yml`. `--feature` is gone.
  - `zem sync` no longer adds the board's HAL; it warns when west.yml lacks it.
  - Branches and tags are pinned to commits, and each pinned manifest gets its own workspace under
    `~/.zem/workspaces/ws-<hash>`, frozen once fetched. Projects share a workspace only when their manifests are the
    same; `manifest.project-filter` is no longer used.
  - `zem.lock` (version 2) records west.yml's sha256 and the URL and commit of every resolved project, and the
    SDK toolchains. `zem sync --locked` requires west.yml to resolve exactly to it.
  - `zem west` / `run` / `shell` / `env` also ask for a sync when `west.yml` changed.
  - The shared west venv installs west 1.4 or later.
  - Boards are also looked up in the `board_root` of every module of the workspace (imported ones included), and the
    pip requirements files that a module's `zephyr/module.yml` lists (`package-managers: pip:`) are installed into
    the project venv. Importing more modules can therefore add Python packages and change the pins in `zem.lock`.
  - A `zephyr` project that neither imports Zephyr's west.yml nor names `west-commands` is rejected, since `west
    build` would not exist; the west.yml `zem init --offline` writes names them.
  - `[blobs].accept` must name projects whose `zephyr/module.yml` lists blobs; their blobs are fetched by module name.
  - `zem west update` and `zem west init` refuse to run: the workspace belongs to zem and is shared.
  - Strict isolation keeps the variables git needs for private repositories (`SSH_AUTH_SOCK` on every OS,
    `GIT_SSH_COMMAND`, `GIT_ASKPASS`, `SSH_ASKPASS`, `GCM_*`, `GIT_CONFIG_*`, `GIT_SSL_CAINFO`, ...). `zem sync` and
    `zem west` drop `GIT_DIR`, `GIT_WORK_TREE` and related variables, unless `[env].passthrough` lists them.
  - `zem cache list` / `gc` show the Zephyr board metadata `zem init` fetched (as `zephyr <revision>`), and gc
    removes it; the next `zem init` fetches it again. `zem doctor` shows west.yml's Zephyr revision and project count.

## 0.3.4

### Changed

- **Boards are only resolved from the Zephyr tree.** zem no longer guesses a board's SoC from its name or from
  its own board tables before a sync, which removes code each new vendor would have had to maintain.
  - `zem init` writes the board name as given; `zem sync` adds the default CPU cluster, as it did for boards zem
    had no entry for.
  - `zem sync --dry-run` shows the target as resolved during sync, and the board's HAL as added during sync.
  - The first sync of a project adds the HAL in a second, additive `west update`.
  - A wrong SoC in the board name (`esp32s3_devkitc/esp32/procpu`) or a `[target].arch` that does not match the
    board is reported by `zem sync`, at the Board step, instead of already by `zem init`, `--dry-run` or
    `zem doctor`.
  - The `zem init` board list offers the same boards, shown by name.

### Fixed

- `[sdk].version = "v0.17.4"` (with a `v`) made `zem sync --locked` always fail and `--dry-run` show a wrong SDK
  path; the `v` is now dropped when zem.toml is read.
- `zem doctor` shows the target the last sync resolved from the Zephyr tree, not zem's guess from the board name.
- A corrupt `~/.zem/projects.json` is no longer replaced by a sync with only that project in it, which would have
  let `zem cache gc` remove stores other projects use. `zem cache` explains what to do instead.
- `zem doctor --fix` quotes empty arguments.

## 0.3.3

### Added

- `zem doctor` has a **Flash** section after a build: the board's flash runners from `runners.yaml`, and whether
  each one's host tool is where that runner looks for it. That is PATH, the path CMake recorded in `runners.yaml`
  (OpenOCD, GDB), or the vendor's install location (J-Link via the registry on Windows, STM32CubeProgrammer).
  Missing tools come with where to get them. A missing tool for the default runner is a warning; a build for
  another board is reported as out of date.

### Fixed

- Strict isolation keeps the variables west's runners read (`ESPTOOL_PORT`, `PYOCD_DAPARG`, `BMP_GDB_SERIAL`,
  `T32_DIR`) and, on Windows, `PROGRAMW6432` (the stm32cubeprogrammer runner failed without it).
- PATH entries under `~/.pico-sdk` or a `pico-sdk*` directory are no longer removed: the Raspberry Pi VS Code
  extension keeps OpenOCD and picotool there. `PICO_*` variables are still removed.

## 0.3.2

### Added

- **Raspberry Pi RP2040 / RP2350.** A second vendor profile: `rpi_pico`, `rpi_pico2`, `xiao_rp2040` and any other
  Zephyr board on these SoCs build with the Arm toolchain and `hal_rpi_pico`. Flashing and monitoring them is not
  set up by zem yet (`zem west flash -r uf2` works with a board in BOOTSEL mode).
- Arm targets get Zephyr's CMSIS modules (`cmsis`, `cmsis_6`), whichever the Zephyr release's `west.yml` has.
- The project venv also gets Zephyr's `requirements-run-test.txt`, which brings pyOCD for `west flash -r pyocd`
  and `west rtt`.

### Changed

- An older `zem.lock` no longer matches: pyOCD and its dependencies are new.
  - Without `--locked`, `zem sync` updates the lock, unless the lock pins `pylink-square` 2.x, which pyOCD excludes
    (`pylink-square<2`). Resolution then fails, and zem points to `zem sync --update`.
  - With `--locked`, every older lock fails; regenerate it once with `zem sync --update`.

## 0.3.1

### Added

- **Custom boards.** A board defined in the project's `boards/<vendor>/<board>/` is found by `zem sync`, and
  `zem west build` passes the project directory to Zephyr as `BOARD_ROOT`. `[target].board_roots` adds board
  roots elsewhere (for boards shared by several products). A board defined in two roots is an error, as in Zephyr.
  The board's SoC must still be one Zephyr defines. See [Custom boards](README.md#custom-boards) in the README.

### Known limitations

- Boards in a Zephyr module's `board_root`, custom SoCs (`SOC_ROOT`) and board extensions (`extend:` in
  `board.yml`) are not read by `zem sync` yet.

## 0.3.0

This release reworks how zem finds boards, as groundwork for supporting MCUs from more vendors. ESP32 projects
build and flash as before.

### Changed

- **Boards come from the Zephyr tree.** `zem sync` now looks the board up in the fetched Zephyr (`board.yml`,
  `soc.yml` and the board's twister metadata) and takes the SoC, CPU architecture, toolchain and HAL module from
  there. Any Zephyr board with an ESP32-series SoC works, not only the boards in zem's list (for example
  `ttgo_t8c3`, `tdongle_s3`, `m5stack_atoms3`). `zem init` accepts board names it does not know and shows that
  `zem sync` will check them.
- `zem sync` fetches Zephyr first, resolves the board, then adds the board's HAL module to the shared workspace if
  it is missing.
- A board name without a CPU cluster gets the SoC's main core (`procpu` on ESP32 / ESP32-S3, `hpcore` on ESP32-C6)
  instead of a guess. A SoC with several clusters and no known main core needs the cluster in the name, and the
  error lists the valid targets.
- `[target].arch` accepts every Zephyr architecture (`arc`, `arm`, `arm64`, `mips`, `posix`, `riscv`, `rx`,
  `sparc`, `x86`, `xtensa`).
- Error messages and the `zem.toml` template no longer assume ESP32. A board of an unsupported vendor stops at the
  Board step of `zem sync` and names the SoC's `soc/<vendor>` directory.
- Checks that need the Zephyr tree now happen in `zem sync` rather than `zem init`: whether the board and its SoC
  exist in the chosen Zephyr version (for example ESP32-H2 needs a Zephyr newer than 4.2), and whether a SoC named
  in the board qualifier is supported.
- `.zem/state.json` now records the target's vendor. A project synced with an older zem asks for `zem sync` once.

### Known limitations

- **Custom boards are not supported yet.** `zem sync` only finds boards in the Zephyr tree, not boards defined
  next to the application (`boards/<vendor>/<board>/`) or in a module's `board_root`. Products with their own PCB
  have to build as an existing Zephyr board with devicetree overlays for now.
- **Only Espressif SoCs.** Other vendors need a vendor profile, and their boards need host tools for flashing and
  monitoring (J-Link, OpenOCD, pyOCD, picotool, ...) that zem does not set up or check yet.

See [Known limitations](README.md#known-limitations) in the README.
