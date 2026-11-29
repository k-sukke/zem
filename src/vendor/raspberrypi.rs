//! Raspberry Pi RP2040 / RP2350 (Cortex-M). The Pico SDK's variables are removed from zem's
//! environment, but not its tool directories: they hold the OpenOCD and picotool that flash
//! these boards.

use super::{KnownBoard, SocInfo, UsbId, VendorProfile, board, soc};
use crate::board::Arch;

pub const PROFILE: VendorProfile = VendorProfile {
    id: "raspberrypi",
    soc_dir: "raspberrypi",
    socs: SOCS,
    boards: BOARDS,
    hal_modules: &["hal_rpi_pico"],
    blob_modules: &[],
    // The Pico SDK and its VS Code extension (`~/.pico-sdk`) configure their own builds through
    // `PICO_*` variables. Zephyr does not read them; removing them is a precaution.
    env_prefixes: &["PICO_"],
    env_vars: &[],
    notable_env_vars: &["PICO_SDK_PATH", "PICO_TOOLCHAIN_PATH"],
    // Not `~/.pico-sdk`: the VS Code extension keeps OpenOCD and picotool there, which flash
    // Raspberry Pi boards. Zephyr builds with its own SDK, so the extension's toolchain on PATH
    // does not get in the way.
    path_markers: &[],
    usb_ids: &[
        // Only serial ports are named, so BOOTSEL mode (mass storage, no serial) is not listed.
        UsbId::exact(0x2e8a, 0x000c, "Raspberry Pi Debug Probe"),
        UsbId::any(0x2e8a, "Raspberry Pi USB"),
    ],
};

/// RP2350 has an Arm (`m33`) and, from Zephyr v4.3, a RISC-V (`hazard3`) cluster; a bare
/// board name targets the Arm core. The arch here is only the static guess: the tree's
/// twister metadata decides (a `.../hazard3` target builds for RISC-V).
const SOCS: &[SocInfo] = &[
    soc("rp2040", Arch::Arm, None, None),
    soc("rp2350a", Arch::Arm, None, Some("m33")),
    soc("rp2350b", Arch::Arm, None, Some("m33")),
];

/// Must be re-checked against `boards/` of each supported Zephyr release.
const BOARDS: &[KnownBoard] = &[
    board("rpi_pico", "rp2040", "Raspberry Pi Pico"),
    board("rpi_pico2", "rp2350a", "Raspberry Pi Pico 2"),
    board("xiao_rp2040", "rp2040", "Seeed XIAO RP2040"),
];
