# zem — Zephyr Environment Manager

A CLI that sets up an isolated Zephyr RTOS build and flash environment next to your project's own `west.yml`.
`west.yml` says which sources you build with (Zephyr, modules, your private repositories and forks); a small
`zem.toml` says the rest: the board and the host-side tools and environment. Built for the ESP32 series; Raspberry Pi
RP2040 / RP2350 and Renesas RA boards build too.

```sh
zem init --name blinky --board esp32_devkitc
zem sync          # fetches what west.yml lists, then Python, the SDK and blobs
zem west build
zem west flash
zem west espressif monitor
```

> [!WARNING]
> **This project is experimental.**
> - Commands, the `zem.toml` / `zem.lock` formats and the `~/.zem` layout may change without notice.
> - It has been tested on real hardware only with:
>   - an ESP32 (ESP32-D0WD-V3 / `esp32_devkitc`) on
>     - macOS (Apple Silicon)
>     - Windows 11 on ARM (in a [UTM](https://mac.getutm.app/) virtual machine on macOS, running the x86_64 binary
>       under emulation)
>     - Ubuntu 24.04 LTS (aarch64, in a QEMU virtual machine on macOS with USB passthrough)
>   - a Seeed XIAO ESP32C3 (`xiao_esp32c3`) on macOS (Apple Silicon), Windows 11 on ARM and Ubuntu 24.04 LTS
>     (aarch64), both in UTM virtual machines on macOS
>
>   Native x86_64 Windows and x86_64 Linux have not been tested on real hardware.
>   ESP32-S3 / C6 and Raspberry Pi RP2040 / RP2350 (`rpi_pico`, `rpi_pico2`, `xiao_rp2040`) have only been verified
>   to build. Renesas FPB-RA6E2 (`fpb_ra6e2`) and FPB-RA4E1 (`fpb_ra4e1`) boards have been built,
>   flashed and booted on macOS (Apple Silicon).
>   Other SoCs and boards are untested.
> - Espressif ESP32-series, Raspberry Pi RP2040 / RP2350 and Renesas RA SoCs are supported. zem does not set up the
>   host tools that flash and monitor Raspberry Pi and Renesas boards: see [Known limitations](#known-limitations).
> - Zephyr v4.2.0 is the version tested throughout. v4.4.0 (Zephyr SDK 1.0.1) has been built, flashed and booted on an
>   FPB-RA6E2 on macOS only.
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
- **Hard to reproduce**: there is no standard way to pin the same Zephyr, modules, SDK and Python packages
  across teammates and CI.

zem tries to solve these with the following principles:

- **Declarative**: `west.yml` holds the sources and `zem.toml` everything west.yml cannot say (SDK, Python,
  isolation). Running `zem sync` repeatedly converges to the same state (idempotent).
- **Isolated**: west / cmake / Python launched by zem do not see variables or `PATH` entries from a host ESP-IDF,
  another Zephyr or other Python environments. zem never modifies your shell configuration or `~/.cmake`.
- **Shared**: Zephyr workspaces, venvs and SDKs live once in `~/.zem` and are shared between projects with the same setup.
  A workspace is shared only by projects whose `west.yml` resolves to the same manifest, so a build only sees its
  own modules.
- **Reproducible**: `zem.lock` records the commit of every project west.yml resolves to, the SDK and the Python packages;
  `zem sync --locked` reproduces them exactly.

## Requirements

- macOS, Linux or Windows 10/11 (x86_64)
- git (on Windows: [Git for Windows](https://gitforwindows.org/), with `git config --global core.longpaths true`)
- Rust 1.89+ to build zem

zem downloads the uv it uses (pinned, checked against its SHA-256) and lets uv provide Python, so neither a host uv nor a host Python is needed.
cmake and ninja are installed into the project venv by default (`[python].build_tools = "venv"`). `dtc` is recommended.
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

### 1. Create a project

```sh
mkdir blinky && cd blinky
zem init --board esp32_devkitc
```

This writes `zem.toml` and a minimal `west.yml`. The application (`CMakeLists.txt`, `prj.conf`, ...) lives in the
same directory; if there is no `CMakeLists.txt`, zem scaffolds a hello world app that prints the board name.
Omitted arguments are asked for interactively.

`zem init` looks the board up in Zephyr's board metadata (a small sparse fetch, cached in `~/.zem/cache`) and imports
only the modules it needs from Zephyr's own west.yml:

```yaml
manifest:
  remotes:
    - name: zephyrproject-rtos
      url-base: https://github.com/zephyrproject-rtos
  projects:
    - name: zephyr
      remote: zephyrproject-rtos
      revision: v4.2.0                # a release tag, branch or commit SHA
      import:
        name-allowlist:
          - hal_espressif
```

```toml
[target]
# qualified names (e.g. esp32s3_devkitc/esp32s3/procpu) also work. With several boards sync prepares
# all of them; pick one with `zem west build -b <board>`.
boards = ["esp32_devkitc"]

[sdk]
# "auto" follows SDK_VERSION of the selected Zephyr.
version = "auto"
# Installed in addition to the board's.
toolchains = []

[python]
version = "3.12"
# cmake and ninja come from the venv ("host": from PATH).
build_tools = "venv"
# The project's own requirements files.
requirements = []
```

In a directory that already has a `west.yml` (an existing west project), `zem init` keeps it as it is and only
writes `zem.toml`. `--offline` skips the board lookup; west.yml then imports no modules, and `zem sync` warns about
the board's missing HAL.

### 2. Prepare the environment

```sh
zem sync --dry-run   # only show what would be created or reused
zem sync
```

Sync runs eight steps. When nothing has changed, subsequent runs finish in about a second, without network access.

1. Python environment (download the pinned uv, create the shared west venv)
2. Resolve west.yml (branches and tags become commits; `zem.lock` supplies them when west.yml has not changed)
3. West workspace (`west init` / `west update` for a manifest that has none yet, shallow-fetching only the pinned
   commits, then `west manifest --freeze`)
4. Board check (against `board.yml` / `soc.yml` in the Zephyr tree, the project's `boards/` and the modules'
   `board_root`s)
5. Python requirements (Zephyr's, the pip requirements in the `zephyr/module.yml` of every project the workspace
   has, imported ones included, and `[python].requirements`; the project venv)
6. Zephyr SDK (the version that Zephyr requires, with only the needed toolchains)
7. Binary blobs (`west blobs fetch` for the modules whose licenses you accept, see below)
8. Project state (`.zem/state.json`, `zem.lock`)

zem never edits `west.yml`. If the board usually needs a module that west.yml does not import (its HAL), sync warns
and tells you what to add. On failure, zem shows which step failed and where the log is.
Use `-v` / `--verbose` to see west and uv output directly.

**Binary blobs.** Modules whose `zephyr/module.yml` lists `blobs` (e.g. `hal_espressif`) need their blobs fetched,
and fetching them means accepting their licenses. zem stores no consent: not in `zem.toml`, not in `zem.lock`.

- In a terminal, sync asks about each module whose blobs are not in the workspace yet, showing the module and its
  license file, `[y/N]`.
- Without a terminal (CI), pass `zem sync --accept-blobs` to accept all of them, or
  `--accept-blobs=hal_espressif,hal_nxp` for the listed modules. Without the flag nothing is fetched and sync only
  warns (it does not fail, but a build that needs the blobs will).
- Blobs that are already there are not fetched again, so they are not asked about. `zem sync --update` fetches them
  again and asks again.
- The answer is for that sync only. Pass `--accept-blobs` on every CI run that needs a fresh fetch.

### 3. Build, flash, monitor

```sh
zem west build                  # west build (-p for a pristine build)
zem west build -t menuconfig
zem west build -- -DFOO=1       # arguments after -- go to CMake
zem west flash                  # esptool auto-detects the port
zem west flash --esp-device /dev/cu.usbserial-10 --esp-baud-rate 460800
zem west espressif monitor -d   # serial monitor with backtrace decoding; exit with Ctrl+]
```

With several boards in `[target].boards`, `zem west build` needs `-b <board>` (one of the declared boards, with or
without the CPU cluster) unless the build directory already exists; a board that is not declared is refused. Build one
board at a time into its own directory if you keep several builds: `zem west build -b <board> -d build-<board>`
(`zem west flash -d build-<board>`). Plain `west` inside `zem shell` / `zem run` is not checked.

`zem west <args...>` runs the environment's west in the project root, from any subdirectory, and passes the
arguments through unchanged. zem does not wrap or translate west commands; instead it gives west a project-specific
configuration (`.zem/west-config`, through `WEST_CONFIG_LOCAL`) with:

- `build.board` — the board from `zem.toml`, as `zem sync` resolved it (with the default CPU cluster added)
- `build.dir-fmt` — `<project>/build`, so `west flash` and `west espressif monitor` find the build too (the build
  directory is fixed; use `west build -d <dir>` to build elsewhere and `west flash -d <dir>` to flash that build)
- `build.cmake-args` — a Zephyr cache directory inside `~/.zem` and the settings that keep CMake from picking up
  another Zephyr or SDK

The same configuration applies to plain `west` inside `zem shell` or after `eval "$(zem env)"`. Run `west build`
there from the project root, since west treats the current directory as the application. The file is regenerated
from `zem.toml`, so set things there rather than with `west config`. To pin the port for every flash:

```toml
[env.set]
ESPTOOL_PORT = "/dev/cu.usbserial-10"
```

Use `zem sync`, not `west update` (`zem west update` and `zem west init` refuse to run; plain `west` inside
`zem shell` or `zem run` is not checked): edit west.yml and sync. The workspace is shared with every project whose
manifest is the same, so changes to its checkouts affect them too. To work on a module while you build, keep it in
your repository and pass it with `zem west build -- -DZEPHYR_EXTRA_MODULES=/path/to/module`, or set it for every
build with `[env.set] ZEPHYR_EXTRA_MODULES = "/path/to/module"`
(after changing it, rebuild with `zem west build -p`: an existing CMake cache keeps the old value).

### Your own west.yml

Everything west.yml can express works: private repositories, forks of a HAL, projects at branches, and importing a
company manifest (a T3 setup). git authenticates as it does for you (SSH agent, credential helpers, `~/.gitconfig`),
also with `[env].isolation = "strict"`.

```yaml
manifest:
  remotes:
    - name: zephyrproject-rtos
      url-base: https://github.com/zephyrproject-rtos
  projects:
    - name: zephyr
      remote: zephyrproject-rtos
      revision: v4.2.0
      import:
        name-allowlist: [mbedtls]
    - name: hal_espressif             # a fork instead of Zephyr's own
      url: git@github.com:acme/hal_espressif
      revision: acme-fixes
    - name: acme-drivers              # a private module (has zephyr/module.yml)
      url: git@github.com:acme/drivers
      revision: main
```

```yaml
# T3: the company manifest decides Zephyr and the modules.
manifest:
  projects:
    - name: acme-manifest
      url: git@github.com:acme/zephyr-manifest
      revision: v2.1.0
      import: true
```

zem copies west.yml into `~/.zem/workspaces/ws-<hash>/`, named after the manifest's content with every revision
pinned, so the same manifest is fetched once however many projects use it. Branches (in west.yml or in a manifest
it imports) are pinned to their current commit in `zem.lock` and only move with `zem sync --update`. A revision must
be a branch, a tag or a full 40-character SHA. `west.yml` must sit at the project root, list a project
named `zephyr` (or import one) that imports Zephyr's west.yml or names `west-commands: scripts/west-commands.yml`
(Zephyr's `west build`, `flash` and `blobs`), and not use `self: import:` (manifest files inside the project's own repository);
`self: west-commands:` is ignored.



### 4. Run other commands in the isolated environment

```sh
zem west boards                 # west in the project root
zem run python -V               # run any command in the isolated environment
zem shell                       # isolated subshell (prompt gets a (zem:<name>) prefix)
eval "$(zem env)"               # apply the environment to the current shell (fish: zem env | source)
. .zem/activate.sh              # same as above (generated by sync)
```

On Windows, `zem shell` starts PowerShell (`pwsh` if installed), and the environment is applied with:

```powershell
. .zem\activate.ps1   # PowerShell (generated by sync)
.zem\activate.bat     # cmd.exe
```

Windows blocks PowerShell scripts by default (the `Restricted` execution policy), so `activate.ps1` fails until local
scripts are allowed. To allow them for the current PowerShell session only:

```powershell
Set-ExecutionPolicy -Scope Process RemoteSigned
```

Use `-Scope CurrentUser` to keep the setting. A policy set by Group Policy takes precedence and cannot be changed this
way. `zem shell` and `activate.bat` do not need any of this.

Serial ports are `COM` names there, e.g. `zem west flash --esp-device COM3`. Leave `west espressif monitor` with
Ctrl+]: on Windows, Ctrl+C reaches the monitor as an interrupt, which it forwards to the device instead of exiting.

> **Upgrading from zem 0.3:** `zem.toml`, `zem.lock` and `.zem/state.json` from 0.3 are not read. Run
> `zem init --force --board <board>`, which replaces `zem.toml` and writes a `west.yml` unless one exists, then
> `zem sync`. Copy settings such as `[env]` from the old `zem.toml` by hand.

## Commands

| Command | Description |
|---|---|
| `zem init [--board B] [--zephyr-version REV] [--offline] [--name N] [--force] [-y]` | Create `zem.toml`, `west.yml` (unless one exists) and a hello world app; `--force` replaces `zem.toml` only |
| `zem sync [--dry-run] [--locked] [--update] [--accept-blobs[=MODULE,...]] [-v]` | Prepare the environment |
| `zem west <args...>` | Run west in the project root (`build`, `flash`, `espressif monitor`, ...) |
| `zem run <cmd...>` | Run any command in the isolated environment |
| `zem shell` | Isolated subshell |
| `zem env [--shell bash\|zsh\|fish\|powershell\|cmd\|json]` | Print shell commands that apply the environment |
| `zem cache list` / `zem cache gc [--dry-run]` | Show `~/.zem` usage and remove unused entries |
| `zem doctor [--fix]` | Check host tools, configuration and project state (`--fix` prints fix commands; it does not run them) |

If `zem.toml` or `west.yml` changed since the last `zem sync`, `west` / `run` / `shell` / `env` stop and ask you to
run `zem sync`. They never sync automatically.

## Reproducibility: `zem.lock`

`zem sync` writes `zem.lock` next to `zem.toml`. It contains the sha256 of `west.yml`, the URL and commit of every
project west.yml resolves to (imports included), the SDK version and toolchains, and the installed Python packages.
**Commit `zem.lock`.**

- Plain `zem sync`: while west.yml is unchanged, takes the lock's commits for its branches and tags (no network
  needed); if the result differs, warns and updates the lock.
- `zem sync --locked`: fails without touching the lock unless west.yml resolves exactly to what it records (for CI).
- `zem sync --update`: ignores the lock and resolves branches and tags again.

## `~/.zem` and cache management

Everything zem downloads or generates outside your project goes into `~/.zem` (override with the `ZEM_HOME` environment variable).
The project's `.zem/` holds only lightweight files and is git-ignored.

```
~/.zem/
├── tools/        # the pinned uv and the shared west venv
├── workspaces/   # one per resolved manifest, shared across projects
├── checkouts/    # each project at each commit once; workspaces hold copies that share its disk
├── venvs/        # project Python environments (built once, never modified)
├── sdk/          # Zephyr SDK (only the toolchains you need)
├── python/       # Python interpreters managed by uv
└── cache/        # downloads, uv / git / ccache caches, Zephyr board metadata for `zem init`
```

```sh
zem cache list        # what uses how much space, and which projects use it
zem cache gc          # remove anything no project uses (including the board metadata `zem init` fetched)
```

Deleting `~/.zem` removes everything zem has created.

## Isolation

By default, commands launched by zem do not receive:

- ESP-IDF variables (`IDF_PATH`, ...), other Zephyr variables (`ZEPHYR_*`), Python environment variables
  (`VIRTUAL_ENV`, `CONDA_*`, `PYTHONPATH`, `PIP_*`, `UV_*`, ...)
- `PATH` entries for `.espressif`, `esp-idf`, `zephyr-sdk-*`, and other venv / conda `bin` directories

For stricter isolation, there is a mode that passes only allowlisted variables:

```toml
[env]
isolation = "strict"       # pass only PATH and a minimal set (HOME, LANG, proxy settings, ...)
passthrough = ["MY_TOKEN"] # variables to pass through explicitly
set = { FOO = "bar" }      # extra variables to set
```

`zem env` and the activate scripts apply to your own shell, so they keep your personal variables even in strict mode.
Strict mode also keeps the variables west's runners read for their settings (`ESPTOOL_PORT`, `PYOCD_DAPARG`, ...),
and those git needs to reach private repositories (`SSH_AUTH_SOCK`, `GIT_SSH_COMMAND`, `GIT_ASKPASS`,
`SSH_ASKPASS`, `GCM_*`, `GIT_CONFIG_*`, `GIT_SSL_CAINFO`, ...). `zem sync` and `zem west` drop `GIT_DIR`,
`GIT_WORK_TREE` and the like (unless listed in `[env].passthrough`): set inside a git hook, they would redirect every
git command west runs. `zem run`, `zem shell` and the activate scripts keep them.
Variables a flash tool itself reads (for example `PROBE_RS_*`) go through `[env].passthrough`.

## Supported boards

Any board in Zephyr's `boards/` (or a [custom board](#custom-boards)) whose SoC belongs to a supported vendor can be
used, including boards zem has no entry for (`ttgo_t8c3`, `m5stack_atoms3`, `adafruit_kb2040`, ...):

| Vendor | SoCs | Flash and monitor |
|---|---|---|
| Espressif | ESP32, ESP32-S2, ESP32-S3, ESP32-C2, ESP32-C3, ESP32-C6, ESP32-H2 | `zem west flash`, `zem west espressif monitor` (tools come with `hal_espressif`) |
| Raspberry Pi | RP2040, RP2350 (Cortex-M33 core by default) | not set up by zem yet (see below) |
| Renesas | RA (tested); RX, RZ, R-Car, SmartBond (build untested) | FPB and EK boards: `zem west flash` with the SEGGER J-Link Software, which you install (see below) |

`zem sync` looks the board up in the fetched Zephyr tree (`board.yml`, `soc.yml` and the board's
twister metadata) and takes the SoC, CPU architecture, toolchain and HAL module from there.

- A board name without a CPU cluster gets the SoC's main core: `esp32s3_devkitc` becomes
  `esp32s3_devkitc/esp32s3/procpu`. Boards with several SoCs need the SoC in the name (`board/soc`).
- ESP32-H2 requires a Zephyr newer than 4.2.
- Arm targets also need Zephyr's CMSIS modules (`cmsis`, and `cmsis_6` from Zephyr v4.1 on); `zem init` adds them
  to west.yml.
- Raspberry Pi boards flash and log the usual Zephyr way, through west:
  - `zem west flash -r uf2` copies `zephyr.uf2` to a board held in BOOTSEL mode and needs no other tools.
  - On RP2040 boards (`rpi_pico`), `zem west flash -r pyocd` works with a CMSIS-DAP probe such as the Raspberry Pi
    Debug Probe; pyOCD is in the project venv. Zephyr v4.2 has no pyocd runner for `rpi_pico2` yet.
  - The default runner of `rpi_pico` / `rpi_pico2` is OpenOCD, which you install yourself.
  - The console is on UART0 (GPIO0/1). Build with `-- -DSNIPPET=cdc-acm-console` to get it on the board's USB
    instead. Open the port with any serial terminal, or with the venv's pyserial:
    `zem run python -m serial.tools.miniterm <port> 115200`. Other boards may not route that UART to the J-Link OB:
    on the EK-RA6M5 it is SCI0 on pins P411 (TX) and P410 (RX), whose virtual COM port zem has not checked. Without
    a port, use RTT (below) or a USB-UART adapter on those pins.
  - For RTT logs over the probe instead, add `segger` to the `name-allowlist` in west.yml and build with
    `-- -DSNIPPET=rtt-console`, then run `zem west rtt -r pyocd`.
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
    (the FPB-RA4E1's): add `segger` to the `name-allowlist` in west.yml, run `zem sync`, and build with
    `zem west build -- -DSNIPPET=rtt-console -DCONFIG_UART_CONSOLE=n` (with the UART console left on, stdout stays on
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
  - `hal_renesas` has a blob (the SmartBond Bluetooth controller) that RA boards do not need; `zem sync` offers it
    on every run until accepted, and declining it does not affect RA builds.
  - Other Renesas series (RX, RZ, R-Car, SmartBond) use the same profile but are untested. RZ and R-Car SoCs with
    several CPU clusters need the cluster in the board name (`rcar_h3ulcb/r8a77951/a57`).
- `zem init` offers a short list of common boards; any other board name can be typed in.

As noted above, only `esp32_devkitc`, `xiao_esp32c3`, `fpb_ra6e2` and `fpb_ra4e1` have been tested on real hardware.

### Custom boards

A product board (your own PCB around an ESP32-series SoC or module) can be defined next to the application, as
Zephyr describes in [Custom board, devicetree and SoC definitions][custom-boards]:

```text
my-product/
├── zem.toml            # [target] boards = ["acme_sensor"]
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

When the project's `boards/` defines a board, `zem sync` searches it before Zephyr's own boards and `zem west build`
passes the project directory to Zephyr as `BOARD_ROOT`.

Boards shared by several products go in a Zephyr module: a repository listed in west.yml whose `zephyr/module.yml`
names a board root. Zephyr and `zem sync` then find its boards like Zephyr's own:

```yaml
# zephyr/module.yml of git@github.com:acme/zephyr-boards
name: acme-boards
build:
  settings:
    board_root: .           # holds boards/acme/acme_sensor/
package-managers:
  pip:
    requirement-files:      # installed into the project venv by `zem sync`
      - scripts/requirements.txt
```

Copying an existing board (for example `boards/seeed/xiao_esp32c3` in Zephyr) and renaming it is the quickest
start. The SoC must still be one Zephyr defines; a board name defined in two roots is an error, as in Zephyr.
For small changes to an existing board (an LED or a bus on other pins), a devicetree overlay
(`boards/<board>.overlay` or `app.overlay`) is enough and needs no custom board.

[custom-boards]: https://docs.zephyrproject.org/latest/develop/application/index.html#custom-board-definition

## Known limitations

Details and the plan are in [`docs/multi-mcu-progress.md`](docs/multi-mcu-progress.md) (Japanese).

1. **Custom boards: boards only.** Boards in the project's `boards/` and in a module's `board_root` work. Custom SoCs
   (`SOC_ROOT`) and board extensions (`board.yml` with `extend:`) are not read by `zem sync` yet, and `zem init`
   cannot find a board that only a module defines (it writes a west.yml without modules; add them yourself).
   The project's own `zephyr/module.yml` (as in Zephyr's example-application) is not read: west.yml is copied into
   `~/.zem`, so the project is not a module of the workspace. Its `boards/` still works; for its other roots, add
   `list(APPEND ZEPHYR_EXTRA_MODULES ${CMAKE_CURRENT_SOURCE_DIR})` before `find_package(Zephyr)` in `CMakeLists.txt`,
   and list its Python requirements in `[python].requirements`.
2. **Host tools for flashing and debugging.** zem manages the environment and leaves flashing, monitoring and
   debugging to west. Python-based tools (pyOCD, pyserial) are in the project venv, and ESP32's esptool comes with
   `hal_espressif`. Native tools (OpenOCD, J-Link, STM32CubeProgrammer, ...) you install yourself. After a build,
   `zem doctor` lists the board's flash runners, checks each tool where that runner looks for it (PATH, the path CMake
   recorded, or the vendor's install location), and says where to get the missing ones.
   zem does not download them: some need their own license acceptance. The same goes for OS-level
   USB setup (udev rules on Linux, USB drivers on Windows). See [`docs/host-tools.md`](docs/host-tools.md)
   (Japanese) for the full split and the plan.
3. **Only Espressif, Raspberry Pi and Renesas SoCs.** Each vendor is one profile in [`src/vendor/`](src/vendor/); boards of
   other vendors stop `zem sync` at the Board step.
4. **Board-specific modules.** `zem init` imports only the SoC's HAL (and CMSIS on Arm). For example
   `rpi_pico/rp2040/w` needs its Wi-Fi chip's `hal_infineon` too: add it to west.yml; sync asks about its blobs.
5. **One workspace per manifest, files shared per commit.** Each distinct manifest has its own workspace, but its
   projects are copies of `~/.zem/checkouts/` that share their disk (APFS clones on macOS, hard links on Linux and
   Windows), so Zephyr at one commit is on disk once. A new manifest is filled from those checkouts and fetches
   the rest (projects at tags or branches in an imported manifest, and those with submodules, are always fetched).
   Blobs fetched into a copy are added to its checkout, so the next workspace with that commit gets them with its
   copy and `west blobs fetch` is not needed (blob files are cloned or copied, never hard-linked). Blobs
   of a module whose licenses one project accepted are therefore in the workspaces of other projects in the same
   `ZEM_HOME` too, and their builds use them without asking again. Where copies are hard links (Linux, Windows, or a macOS volume that is not APFS), a file edited
   in place in `~/.zem` changes for every workspace with that commit: edit a module in your own repository (see
   above); `zem doctor` warns when the project's workspace has changed copies. `zem cache` sizes of workspaces leave
   out their copies, so they are lower bounds.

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

Design notes are in [`docs/`](docs/) (Japanese): the MVP design and per-phase notes in [`docs/mvp-plan.md`](docs/mvp-plan.md), the design for using the project's own west.yml in [`docs/west-yml-design.md`](docs/west-yml-design.md), the plan for supporting more MCUs in [`docs/multi-mcu-readiness.md`](docs/multi-mcu-readiness.md), and its progress and remaining issues in [`docs/multi-mcu-progress.md`](docs/multi-mcu-progress.md). Changes per release are in [`CHANGELOG.md`](CHANGELOG.md).

## License

[MIT](LICENSE)
