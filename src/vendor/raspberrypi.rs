//! Raspberry Pi RP2040 / RP2350 (Cortex-M).

use super::{KnownBoard, PathMarker, SocInfo, UsbId, VendorProfile, board, soc};
use crate::board::Arch;

pub const PROFILE: VendorProfile = VendorProfile {
    id: "raspberrypi",
    soc_dir: "raspberrypi",
    socs: SOCS,
    boards: BOARDS,
    hal_modules: &["hal_rpi_pico"],
    blob_modules: &[],
    // The Pico SDK and its VS Code extension (`~/.pico-sdk`) configure builds through
    // `PICO_*` variables, which would leak into Zephyr's CMake.
    env_prefixes: &["PICO_"],
    env_vars: &[],
    notable_env_vars: &["PICO_SDK_PATH", "PICO_TOOLCHAIN_PATH"],
    path_markers: &[
        PathMarker::Exact(".pico-sdk"),
        PathMarker::Prefix("pico-sdk"),
    ],
    usb_ids: &[
        UsbId::exact(0x2e8a, 0x0003, "RP2040 BOOTSEL (UF2)"),
        UsbId::exact(0x2e8a, 0x000f, "RP2350 BOOTSEL (UF2)"),
        UsbId::exact(0x2e8a, 0x000c, "Raspberry Pi Debug Probe"),
        UsbId::any(0x2e8a, "Raspberry Pi USB"),
    ],
};

/// The Cortex-M toolchain and the single `m33` cluster come from the tree; nothing to add.
const SOCS: &[SocInfo] = &[
    soc("rp2040", Arch::Arm, None, None),
    soc("rp2350a", Arch::Arm, None, None),
    soc("rp2350b", Arch::Arm, None, None),
];

/// Must be re-checked against `boards/` of each supported Zephyr release.
const BOARDS: &[KnownBoard] = &[
    board("rpi_pico", "rp2040", "Raspberry Pi Pico"),
    board("rpi_pico2", "rp2350a", "Raspberry Pi Pico 2"),
    board("xiao_rp2040", "rp2040", "Seeed XIAO RP2040"),
];
