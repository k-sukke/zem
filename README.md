# zem — Zephyr Environment Manager

A version manager for Zephyr RTOS, in the spirit of rustup and nvm. A project says which Zephyr it uses in a one-line
`.zephyr-version` file; zem sets that version up once in `~/.zem` (Zephyr, a Python environment with west, the
Zephyr SDK) and runs west in it, isolated from whatever else is on the host. What a board needs (its HAL, toolchain
and binary blobs) is fetched the first time you build for it. Built for the ESP32 series; Raspberry Pi RP2040 /
RP2350 and Renesas RA boards build too.

```sh
zem init 4.2                              # hello world app + .zephyr-version (v4.2.x), installs it
zem west build -b xiao_esp32c3            # fetches hal_espressif and the RISC-V toolchain first
zem west flash
zem west espressif monitor
```

> [!WARNING]
> **This project is experimental, and not for production yet.**
> - Commands and the `~/.zem` layout may change without notice. zem 0.6 replaced zem 0.5's `zem.toml`, `zem.lock`
>   and project `west.yml` with `.zephyr-version` (see [Upgrading from zem 0.5](#upgrading-from-zem-05)).
> - It has been tested on real hardware only with:
>   - an ESP32 (ESP32-D0WD-V3 / `esp32_devkitc`) on
>     - macOS (Apple Silicon)
>     - Windows 11 on ARM (in a [UTM](https://mac.getutm.app/) virtual machine on macOS, running the x86_64 binary
>       under emulation)
>     - Ubuntu 24.04 LTS (aarch64, in a QEMU virtual machine on macOS with USB passthrough)
>   - a Seeed XIAO ESP32C3 (`xiao_esp32c3`) on macOS (Apple Silicon), Windows 11 on ARM and Ubuntu 24.04 LTS
>     (aarch64), both in UTM virtual machines on macOS
>
>   These were checked with zem 0.5; zem 0.6 has been built and run on macOS (Apple Silicon) so far.
>   Native x86_64 Windows and x86_64 Linux have not been tested on real hardware.
>   ESP32-S3 / C6 and Raspberry Pi RP2040 / RP2350 (`rpi_pico`, `rpi_pico2`, `xiao_rp2040`) have only been verified
>   to build. Renesas FPB-RA6E2 (`fpb_ra6e2`) and FPB-RA4E1 (`fpb_ra4e1`) boards have been built,
>   flashed and booted on macOS (Apple Silicon).
>   Other SoCs and boards are untested.
> - Espressif ESP32-series, Raspberry Pi RP2040 / RP2350 and Renesas RA SoCs are supported. zem does not set up the
>   host tools that flash and monitor Raspberry Pi and Renesas boards: see [Known limitations](#known-limitations).
> - Zephyr v4.2 is the version tested throughout. v4.4.0 (Zephyr SDK 1.0.1) has been built, flashed and booted on an
>   FPB-RA6E2 on macOS only. Zephyr before v4.0 is not supported.
>
> Please report problems via Issues.

## Why

Getting started with Zephyr on an ESP32 involves a lot of setup that has nothing to do with what you actually want to build.

- **Too many steps**: installing west, `west init` / `west update`, a Python venv and `requirements.txt`,
  fetching the Zephyr SDK and toolchains, `west blobs fetch`, and environment variables such as `ZEPHYR_BASE` —
  all in the right order, every time.
- **Conflicts with the host**: if ESP-IDF, PlatformIO, another Zephyr checkout, conda or pyenv is already installed,
  `IDF_PATH` or a different toolchain/Python on `PATH` easily leaks in, leading to "it only breaks on my machine".
- **Heavy**: a workspace per project means downloading hundreds of MB to several GB (Zephyr plus `hal_espressif`) every time.

zem tries to solve these with the following principles:

- **One file**: `.zephyr-version` holds an exact release tag (`v4.2.1`) or commit. Commit it; everyone who clones
  the project gets the same Zephyr.
- **Isolated**: west / cmake / Python launched by zem do not see variables or `PATH` entries from a host ESP-IDF,
  another Zephyr or other Python environments. zem never modifies your shell configuration or `~/.cmake`.
- **Shared**: each Zephyr version is set up once in `~/.zem` and shared by every project that uses it, and it only
  grows by the HALs and toolchains your boards need.
- **Plain west**: `zem west <args>` passes its arguments to west unchanged. zem manages the environment; building,
  flashing and debugging stay west's.

## Requirements

- macOS, Linux or Windows 10/11 (x86_64)
- git (on Windows: [Git for Windows](https://gitforwindows.org/), with `git config --global core.longpaths true`)
- Rust 1.89+ to build zem

zem downloads the uv it uses (pinned, checked against its SHA-256) and lets uv provide Python, so neither a host uv nor a host Python is needed.
cmake and ninja are installed into each Zephyr version's venv. `dtc` is recommended.
Run `zem doctor` to see what is missing.

On Windows, also enable long paths (Zephyr module and build paths exceed 260 characters) from an administrator
PowerShell, then sign out and back in:

```powershell
New-ItemProperty -Path HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem -Name LongPathsEnabled -Value 1 -PropertyType DWORD -Force
```

`zem doctor` warns when either setting is off.

## Installation

### Homebrew

```sh
brew install k-sukke/tap/zem
```

### Prebuilt binary

Prebuilt binaries for macOS (Apple Silicon / Intel), Linux (x86_64 / aarch64, statically linked) and Windows (x86_64)
are attached to each [release](https://github.com/k-sukke/zem/releases). For example, on Apple Silicon:

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/k-sukke/zem/releases/latest/download/zem-installer.sh | sh
```

On Windows (PowerShell):

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/k-sukke/zem/releases/latest/download/zem-installer.ps1 | iex"
```

Or download an archive manually (cargo-dist publishes `.tar.xz`):

```sh
curl -fsSL https://github.com/k-sukke/zem/releases/latest/download/zem-aarch64-apple-darwin.tar.xz | tar xJ
install -m 755 zem-aarch64-apple-darwin/zem ~/.local/bin/zem   # or any directory on your PATH
```

Replace the target with `x86_64-apple-darwin`, `x86_64-unknown-linux-musl` or `aarch64-unknown-linux-musl` as needed.
Each archive has a `.sha256` file next to it. If you download through a browser on macOS, clear the quarantine flag with
`xattr -d com.apple.quarantine zem` (the binaries are not notarized).

### From source

```sh
cargo install --git https://github.com/k-sukke/zem
```

## Usage

### 1. Pick a Zephyr version

```sh
zem list                 # Zephyr's releases, newest first (* marks the one this folder uses)
zem list --all           # with release candidates
zem list --installed     # what ~/.zem has (no network)
```

In a new folder, `zem init` creates a hello world app (`CMakeLists.txt`, `prj.conf`, `src/main.c`, unless the folder
already has a `CMakeLists.txt`), writes `.zephyr-version` and installs the version:

```sh
mkdir blinky && cd blinky
zem init 4.2             # 4.2 → the newest v4.2.x; also v4.2.0, latest, or a full commit SHA
```

In an existing app, `zem use` pins a version and installs it:

```sh
zem use 4.2              # writes the exact version (v4.2.1) to .zephyr-version
zem use --global 4.2     # the default for folders without .zephyr-version (~/.zem/version)
zem current              # which version this folder uses, and where that comes from
```

zem looks for `.zephyr-version` in the current folder and its parents (up to your home directory); the folder that
has it is the project root. `ZEM_ZEPHYR_VERSION` overrides the file for one shell (`ZEM_ZEPHYR_VERSION=v4.1.0 zem
west build`), and `~/.zem/version` applies where there is no file. `zem use` in a subfolder updates the nearest
`.zephyr-version` above it.

Installing a version (`zem install`, or implicitly `zem use` / `zem init`) takes a minute or two and about 700 MB:

1. Python environment: the pinned uv, Python 3.12 and west
2. Zephyr: `west init` and a shallow `west update` of Zephyr alone
3. Python requirements: Zephyr's base and run-test requirements, cmake and ninja
4. Zephyr SDK: the version Zephyr asks for (`SDK_VERSION`), without toolchains

zem never installs implicitly anywhere else: `zem west` on a version that is not installed stops and says to run
`zem install`. Use `-v` / `--verbose` to see west and uv output directly; on failure zem shows which step failed and
where the log is.

### 2. Build, flash, monitor

```sh
zem west build -b xiao_esp32c3          # west build in the project root (-p for a pristine build)
zem west build -t menuconfig
zem west build -- -DFOO=1               # arguments after -- go to CMake
zem west flash                          # esptool auto-detects the port
zem west flash --esp-device /dev/cu.usbserial-10 --esp-baud-rate 460800
zem west espressif monitor -d           # serial monitor with backtrace decoding; exit with Ctrl+]
```

Before `zem west build`, zem checks what the board needs in this version: its HAL, its toolchain and the binary
blobs of the HAL. The board comes from `-b`, else from the build directory's CMake cache (or `BOARD`), as west
takes it.

- In a terminal, zem lists what is missing and asks once (`Fetch them now? (y/n)`, yes by default), then fetches
  it. A HAL fetched just now may have blobs: zem asks about each module's license (no by default) after fetching
  the HAL.
- Without a terminal (CI), nothing is fetched: the build stops and names the `zem board add` command to run.
- When only blobs are missing, zem warns and builds; `zem board add <board>` asks about them.

To prepare boards ahead of time (in CI, or before going offline):

```sh
zem board add xiao_esp32c3 rpi_pico              # asks about blob licenses in a terminal
zem board add xiao_esp32c3 --accept-blobs        # accept every blob license of these boards' HALs
zem board add xiao_esp32c3 --accept-blobs=hal_espressif
zem board list                                   # boards that build in this version right now
zem board list --all esp32                       # every board of the version's Zephyr, and whether it builds
```

zem stores no blob consent: accepting is for that command only. A version's environment only grows; `zem
uninstall` and `zem cache gc` clean up.

`zem west <args...>` runs the version's west in the project root, from any subdirectory, and passes the arguments
through unchanged. zem gives west a project-specific configuration (`~/.zem/projects/<name>-<hash>/west-config`,
through `WEST_CONFIG_LOCAL`) with:

- `zephyr.base` — the version's Zephyr
- `build.dir-fmt` — `<project>/build`, so `west flash` and `west espressif monitor` find the build too (use
  `west build -d <dir>` to build elsewhere and `west flash -d <dir>` to flash that build)
- `build.cmake-args` — a Zephyr cache directory inside `~/.zem`, the project's `boards/` as `BOARD_ROOT` when it
  has one, and the settings that keep CMake from picking up another Zephyr or SDK

When the configuration changes (after `zem use` switched versions, for example), zem drops `build/CMakeCache.txt`
so the next build reconfigures. The project itself holds nothing but `.zephyr-version`: no `.zem/` directory.

`zem west update` and `zem west init` refuse to run: a version's workspace is zem's, and shared by every project on
that version. To work on a module of your own, keep it in your repository and add it with
`list(APPEND ZEPHYR_EXTRA_MODULES ${CMAKE_CURRENT_SOURCE_DIR}/modules/my_module)` before `find_package(Zephyr)` in
`CMakeLists.txt`, or per build with `zem west build -- -DZEPHYR_EXTRA_MODULES=/path/to/module`.

### 3. Run other commands in the isolated environment

```sh
zem west boards                 # west in the project root
zem run python -V               # run any command in the isolated environment
zem shell                       # isolated subshell (prompt gets a (zem:<name>) prefix)
eval "$(zem env)"               # apply the environment to the current shell (fish: zem env | source)
. "$(zem env --shell posix --path)"   # the same, through a generated script
```

On Windows, `zem shell` starts PowerShell (`pwsh` if installed), and the environment is applied with:

```powershell
. (zem env --shell powershell --path)   # PowerShell
```

In cmd.exe, run the script that `zem env --shell cmd --path` prints.

Windows blocks PowerShell scripts by default (the `Restricted` execution policy), so the PowerShell script fails
until local scripts are allowed. To allow them for the current PowerShell session only:

```powershell
Set-ExecutionPolicy -Scope Process RemoteSigned
```

Use `-Scope CurrentUser` to keep the setting. A policy set by Group Policy takes precedence and cannot be changed this
way. `zem shell` and the cmd script do not need any of this.

Serial ports are `COM` names there, e.g. `zem west flash --esp-device COM3`. Leave `west espressif monitor` with
Ctrl+]: on Windows, Ctrl+C reaches the monitor as an interrupt, which it forwards to the device instead of exiting.

### Upgrading from zem 0.5

zem 0.6 does not read `zem.toml`, `zem.lock` or the project's `west.yml`, and `zem sync` is gone. In a zem 0.5
project, zem stops and says so. Pin the Zephyr your west.yml named with `zem use <version>` (for example
`zem use v4.2.0`), then delete `zem.toml` and `zem.lock`. A west.yml of your own (forks, private modules, a company
manifest) is not supported; see [Known limitations](#known-limitations). The project's `.zem/` directory and the
`.zem/` line in `.gitignore` can go too.

Some `zem.toml` settings have no replacement:

- `[env]`: there is no strict isolation, and no list of variables to pass or set. Set what you need in your own
  shell (zem passes everything but the variables listed under [Isolation](#isolation)).
- `[python].build_tools = "host"`: cmake and ninja always come from the version's venv.
- `[python].requirements`: install them into the version's venv with `zem run pip install -r <file>`; a reinstall
  of the version drops them.

`zem cache gc` removes what zem 0.5 kept in `~/.zem` (its workspaces, venvs and checkouts, and SDKs no 0.6 version
uses), and with them anything edited there by hand. Run `zem cache gc --dry-run` first, and do not run it while a
zem 0.5 still uses the same `ZEM_HOME`.

## Commands

| Command | Description |
|---|---|
| `zem init [VERSION] [--name N] [--no-install] [--force] [-y]` | Create a hello world app and `.zephyr-version`, and install the version |
| `zem use [--global] VERSION` | Pin a version (`4.2`, `v4.2.0`, `latest`, a commit SHA) and install it |
| `zem current` | The version this folder uses, and where it comes from |
| `zem list [--all \| --installed]` | Zephyr's releases, with the installed ones and the current one marked |
| `zem install [VERSION]` / `zem uninstall [--force] VERSION` | Set a version up / remove it (refused while a project or the global default uses it) |
| `zem board add BOARD... [--accept-blobs[=MODULE,...]]` | Fetch what boards need in the current version |
| `zem board list [--all] [FILTER]` | Boards that build now / every board of the version |
| `zem west <args...>` | Run west in the project root (`build`, `flash`, `espressif monitor`, ...) |
| `zem run <cmd...>` | Run any command in the isolated environment |
| `zem shell` | Isolated subshell |
| `zem env [--shell sh\|bash\|zsh\|fish\|powershell\|cmd\|json] [--path]` | Print shell commands that apply the environment (or the activate script's path) |
| `zem cache list` / `zem cache gc [--dry-run]` | Show `~/.zem` usage and remove what nothing uses |
| `zem doctor [--fix]` | Check host tools, the version's environment and the board's flash tools (`--fix` prints fix commands; it does not run them) |

## `~/.zem` and cache management

Everything zem downloads or generates goes into `~/.zem` (override with the `ZEM_HOME` environment variable).

```
~/.zem/
├── version            # zem use --global
├── versions/<ver>/    # one per Zephyr version: workspace/ (Zephyr and the HALs fetched so far), venv/, state.json
├── projects/          # per-project data: west config, activate scripts (one directory per project root)
├── project-uses.json  # which project used which version, for gc and uninstall
├── sdk/               # Zephyr SDKs, shared by versions (only the toolchains your boards need)
├── tools/             # the pinned uv
├── python/            # Python interpreters managed by uv
├── cache/             # downloads, uv / ccache caches, Zephyr's release list
└── locks/, trash/, westconfig  # zem's own bookkeeping
```

```sh
zem cache list        # sizes, and which projects use each version
zem cache gc          # remove versions, SDKs and toolchains nothing uses, and the data of deleted projects
```

A version is in use while the global default names it or a project still has a `.zephyr-version` that names it.
zem knows a project once any zem command that reads its `.zephyr-version` ran there (`init`, `use`, `install`,
`west`, `board add`, `cache gc`, ...): a project cloned and never used with zem is not known. zem cannot know about a version used only through `ZEM_ZEPHYR_VERSION` in another shell: keep it with
`zem use --global` or reinstall it later. Deleting `~/.zem` removes everything zem has created.

## Isolation

Commands launched by zem do not receive:

- ESP-IDF variables (`IDF_PATH`, ...), other Zephyr variables (`ZEPHYR_*`), Python environment variables
  (`VIRTUAL_ENV`, `CONDA_*`, `PYTHONPATH`, `PIP_*`, `UV_*`, ...)
- `PATH` entries for `.espressif`, `esp-idf`, `zephyr-sdk-*`, and other venv / conda `bin` directories

`zem west` also drops `GIT_DIR`, `GIT_WORK_TREE` and the like: set inside a git hook, they would redirect every git
command west runs. `zem run`, `zem shell` and `zem env` keep them. Everything else in your environment (proxy
settings, `ESPTOOL_PORT`, ...) passes through.

## Supported boards

Any board in Zephyr's `boards/` (or a [custom board](#custom-boards)) whose SoC belongs to a supported vendor can be
used, including boards zem has no entry for (`ttgo_t8c3`, `m5stack_atoms3`, `adafruit_kb2040`, ...):

| Vendor | SoCs | Flash and monitor |
|---|---|---|
| Espressif | ESP32, ESP32-S2, ESP32-S3, ESP32-C2, ESP32-C3, ESP32-C6, ESP32-H2 | `zem west flash`, `zem west espressif monitor` (tools come with `hal_espressif`) |
| Raspberry Pi | RP2040, RP2350 (Cortex-M33 core by default) | not set up by zem yet (see below) |
| Renesas | RA (tested); RX, RZ, R-Car, SmartBond (build untested) | FPB and EK boards: `zem west flash` with the SEGGER J-Link Software, which you install (see below) |

`zem board add` (and `zem west build`) look the board up in the version's Zephyr tree (`board.yml`, `soc.yml` and
the board's twister metadata) and take the SoC, CPU architecture, toolchain and HAL module from there.

- A board name without a CPU cluster gets the SoC's main core: `esp32s3_devkitc` becomes
  `esp32s3_devkitc/esp32s3/procpu`. Boards with several SoCs need the SoC in the name (`board/soc`).
- ESP32-H2 requires a Zephyr newer than 4.2.
- Arm targets also need Zephyr's CMSIS modules (`cmsis`, and `cmsis_6` from Zephyr v4.1 on); zem fetches them with
  the board's HAL.
- Raspberry Pi boards flash and log the usual Zephyr way, through west:
  - `zem west flash -r uf2` copies `zephyr.uf2` to a board held in BOOTSEL mode and needs no other tools.
  - On RP2040 boards (`rpi_pico`), `zem west flash -r pyocd` works with a CMSIS-DAP probe such as the Raspberry Pi
    Debug Probe; pyOCD is in the version's venv. Zephyr v4.2 has no pyocd runner for `rpi_pico2` yet.
  - The default runner of `rpi_pico` / `rpi_pico2` is OpenOCD, which you install yourself.
  - The console is on UART0 (GPIO0/1). Build with `-- -DSNIPPET=cdc-acm-console` to get it on the board's USB
    instead. Open the port with any serial terminal, or with the venv's pyserial:
    `zem run python -m serial.tools.miniterm <port> 115200`. Other boards may not route that UART to the J-Link OB:
    on the EK-RA6M5 it is SCI0 on pins P411 (TX) and P410 (RX), whose virtual COM port zem has not checked. Without
    a port, use RTT (below) or a USB-UART adapter on those pins.
  - RTT logs over the probe need Zephyr's `segger` module, which zem does not fetch yet (see
    [Known limitations](#known-limitations)).
- Renesas RA boards flash the usual Zephyr way, through west:
  - FPB and EK boards default to the `jlink` runner through their on-board J-Link OB. Install the
    [J-Link Software](https://www.segger.com/downloads/jlink/) from SEGGER yourself (its license has to be
    accepted). On macOS, `brew install --cask segger-jlink` works too; it asks for your password. `zem doctor`
    checks that `JLinkExe` (`JLink.exe` on Windows) is found. RA boards of other makers default to other runners
    (`pyocd` for `arduino_uno_r4`, `rfp` for `xiao_ra4m1`), and the J-Link Software does not flash those: `rfp`
    needs `rfp-cli` from Renesas Flash Programmer (on PATH; on Windows, Zephyr v4.3 and later find it through the
    registry). `zem doctor` lists the runners the board's build offers and checks the default one's tool.
  - The console is the UART named `zephyr,console` in the board's devicetree. On the FPB-RA6E2 the J-Link OB brings
    it out as a virtual COM port (`/dev/cu.usbmodem*` on macOS): open it with any serial terminal, for example
    `zem run python -m serial.tools.miniterm <port> 115200`.
  - RTT over the probe works on any of these boards, and is the console on J-Link OBs without a virtual COM port
    (the FPB-RA4E1's). It needs Zephyr's `segger` module, which zem does not fetch yet: clone
    [zephyrproject-rtos/segger](https://github.com/zephyrproject-rtos/segger) at the revision the version's
    `zephyr/west.yml` names and add it with `-DZEPHYR_EXTRA_MODULES=<path>`. Then build with
    `zem west build -- -DSNIPPET=rtt-console -DCONFIG_UART_CONSOLE=n -DZEPHYR_EXTRA_MODULES=<path>` (with the UART console left on, stdout stays on
    the UART). J-Link does not find RTT on its own on the FPB-RA4E1 and FPB-RA6E2: put a J-Link script next to the
    project that sets where to search (the SRAM of `zephyr,sram` in the board's devicetree; `0x8000` covers the
    start of it on both boards),

    ```c
    // rtt.jlinkscript
    int ConfigTargetSettings(void) {
      JLINK_ExecCommand("SetRTTSearchRanges 0x20000000 0x8000");
      return 0;
    }
    ```

    and pass it to J-Link's GDB server: `zem west rtt --tool-opt="-scriptfile rtt.jlinkscript"` (checked with Zephyr
    v4.4.0 on the FPB-RA4E1). On macOS, `west rtt` of Zephyr before v4.4.0 stops with `[Errno 22] Invalid argument`
    (a socket bug fixed upstream in v4.4.0); there, run the GDB server yourself and read the RTT port with `nc`:

    ```sh
    JLinkGDBServerCL -device R7FA4E10D -if SWD -speed 4000 -nohalt -rtttelnetport 19021 -scriptfile rtt.jlinkscript
    nc localhost 19021   # in another terminal
    ```

    `-device` is the one in the board's `board.cmake` (`R7FA4E10D` for the FPB-RA4E1, `R7FA6E2BB` for the FPB-RA6E2).

    SEGGER's J-Link RTT Viewer works too (set the search range in its settings).
  - With Zephyr v4.4.0, the FPB-RA4E1 hangs at boot in the HAL's `R_BSP_Init_RTC` (v4.2.0 boots): the board's
    devicetree enables the sub-clock, and the newer HAL waits for the RTC, which does not come up here. Disabling the
    sub-clock in an overlay lets it boot (no RTC on the sub-clock then): put `&subclk { status = "disabled"; };` in
    `boards/fpb_ra4e1.overlay`.
  - `hal_renesas` has a blob (the SmartBond Bluetooth controller) that RA boards do not need; `zem board add` offers
    it, and declining it does not affect RA builds.
  - Other Renesas series (RX, RZ, R-Car, SmartBond) use the same profile but are untested. RZ and R-Car SoCs with
    several CPU clusters need the cluster in the board name (`rcar_h3ulcb/r8a77951/a57`).
- `zem board list --all <name>` searches every board of the version's tree.

As noted above, only `esp32_devkitc`, `xiao_esp32c3`, `fpb_ra6e2` and `fpb_ra4e1` have been tested on real hardware.

### Custom boards

A product board (your own PCB around an ESP32-series SoC or module) can be defined next to the application, as
Zephyr describes in [Custom board, devicetree and SoC definitions][custom-boards]:

```text
my-product/
├── .zephyr-version
├── CMakeLists.txt
├── prj.conf
├── src/main.c
└── boards/acme/acme_sensor/
    ├── board.yml       # name: acme_sensor, socs: [esp32c3]
    ├── acme_sensor.dts
    ├── acme_sensor.yaml
    ├── acme_sensor_defconfig
    ├── Kconfig.acme_sensor
    └── board.cmake
```

When the project's `boards/` defines a board, zem searches it before Zephyr's own boards and passes the project
directory to Zephyr as `BOARD_ROOT`: `zem west build -b acme_sensor` fetches the ESP32-C3's HAL and toolchain.

Copying an existing board (for example `boards/seeed/xiao_esp32c3` in Zephyr) and renaming it is the quickest
start. The SoC must still be one Zephyr defines; a board name defined in two roots is an error, as in Zephyr.
For small changes to an existing board (an LED or a bus on other pins), a devicetree overlay
(`boards/<board>.overlay` or `app.overlay`) is enough and needs no custom board.

[custom-boards]: https://docs.zephyrproject.org/latest/develop/application/index.html#custom-board-definition

## Known limitations

Details and the plan are in [`docs/version-mode-progress.md`](docs/version-mode-progress.md) and
[`docs/multi-mcu-progress.md`](docs/multi-mcu-progress.md) (Japanese).

1. **No west.yml of your own.** A version's workspace has Zephyr and the HALs your boards need, nothing else: no
   forks of a HAL, no private modules from other repositories, no vendor manifests such as the nRF Connect SDK.
   Keep your own modules in the app's repository and add them through `ZEPHYR_EXTRA_MODULES` (above). Modules of
   Zephyr's west.yml that no board's SoC asks for (`segger` for RTT, `hal_infineon` for `rpi_pico/rp2040/w`'s
   Wi-Fi chip, `mbedtls`, ...) cannot be added yet either.
2. **Custom boards: boards only.** Boards in the project's `boards/` work. Custom SoCs (`SOC_ROOT`), board
   extensions (`board.yml` with `extend:`) and boards that only a HAL defines are not found. The project's own
   `zephyr/module.yml` (as in Zephyr's example-application) is not read: add
   `list(APPEND ZEPHYR_EXTRA_MODULES ${CMAKE_CURRENT_SOURCE_DIR})` before `find_package(Zephyr)` in
   `CMakeLists.txt` for its other roots, and install its Python requirements with `zem run pip install -r ...`.
3. **Host tools for flashing and debugging.** zem manages the environment and leaves flashing, monitoring and
   debugging to west. Python-based tools (pyOCD, pyserial) are in the version's venv, and ESP32's esptool comes with
   `hal_espressif`. Native tools (OpenOCD, J-Link, STM32CubeProgrammer, ...) you install yourself. After a build,
   `zem doctor` lists the board's flash runners, checks each tool where that runner looks for it (PATH, the path CMake
   recorded, or the vendor's install location), and says where to get the missing ones.
   zem does not download them: some need their own license acceptance. The same goes for OS-level
   USB setup (udev rules on Linux, USB drivers on Windows). See [`docs/host-tools.md`](docs/host-tools.md)
   (Japanese) for the full split and the plan.
4. **Only Espressif, Raspberry Pi and Renesas SoCs.** Each vendor is one profile in [`src/vendor/`](src/vendor/).
   For boards of other vendors zem fetches nothing and leaves the build to west, which fails without their HAL.
5. **One environment per version.** Each Zephyr version has its own workspace and venv (several hundred MB); two
   versions share nothing but the SDK. `zem cache gc` removes the versions no project uses.

## Development

```sh
cargo test                          # unit and CLI tests (no network needed)
cargo test --test e2e -- --ignored  # E2E that actually fetches and builds Zephyr (several GB, several minutes)
```

To release, use [cargo-release](https://github.com/crate-ci/cargo-release) (`cargo install cargo-release`) on an
up-to-date `main`:

```sh
cargo release minor             # dry run: shows the version bump, commit and tag (patch / minor / major)
cargo release minor --execute   # bumps Cargo.toml and Cargo.lock, commits "Release vX.Y.Z", tags vX.Y.Z and pushes
```

The settings are in [`release.toml`](release.toml); nothing is published to crates.io. The pushed tag starts
[cargo-dist](https://axodotdev.github.io/cargo-dist/), which builds the binaries, creates the GitHub Release, and
publishes the Homebrew formula to [`k-sukke/homebrew-tap`](https://github.com/k-sukke/homebrew-tap).

Design notes are in [`docs/`](docs/) (Japanese): the `.zephyr-version` design in [`docs/version-mode-design.md`](docs/version-mode-design.md) and its progress in [`docs/version-mode-progress.md`](docs/version-mode-progress.md), and the plan for supporting more MCUs in [`docs/multi-mcu-readiness.md`](docs/multi-mcu-readiness.md) with its progress in [`docs/multi-mcu-progress.md`](docs/multi-mcu-progress.md). Changes per release are in [`CHANGELOG.md`](CHANGELOG.md).

## License

[MIT](LICENSE)
