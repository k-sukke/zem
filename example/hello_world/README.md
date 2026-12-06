# example — hello world

Minimal Zephyr app managed by zem. It prints `Hello World! <board>` once a second on the USB Serial/JTAG console.

Target board in `zem.toml`: `esp32c3_devkitc` (change `[target].boards` for another ESP32 board).

`boards/esp32c3_devkitc.overlay` routes the Zephyr console to `usb_serial` (the board DTS defaults to UART0 on the header pins, which is invisible on the USB-C monitor).

## Run

```sh
cd example/hello_world
zem sync          # fetches Zephyr, modules, SDK, Python; accept blobs when asked
zem west build
zem west flash
zem west espressif monitor -d -p /dev/cu.usbmodem1101   # exit with Ctrl+]
```

First `zem sync` downloads a shared workspace under `~/.zem` (several hundred MB). Later runs are fast when nothing changed. In CI, pass `--accept-blobs` so blob licenses are accepted non-interactively.

To pin the serial port for every flash, uncomment in `zem.toml`:

```toml
[env.set]
ESPTOOL_PORT = "/dev/cu.usbserial-10"   # or COM3 on Windows
```

## Files

| File | Role |
|---|---|
| `zem.toml` | Board, SDK, Python |
| `west.yml` | Zephyr v4.2.0 + `hal_espressif` |
| `src/main.c` | Application |
| `boards/esp32c3_devkitc.overlay` | Console → USB Serial/JTAG |
| `prj.conf` | Kconfig (empty for this sample) |
| `zem.lock` | Pins resolved commits / SDK / packages for `zem sync --locked` |
