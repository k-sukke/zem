//! Renesas (`soc/renesas`). Every Renesas SoC in Zephyr builds with `hal_renesas`; the RA
//! family (Cortex-M) is the one zem targets. Its FPB and EK boards flash through an on-board
//! SEGGER J-Link, whose software the user installs (docs/host-tools.md).

use super::{KnownBoard, SocInfo, UsbId, VendorProfile, board};

pub const PROFILE: VendorProfile = VendorProfile {
    id: "renesas",
    soc_dir: "renesas",
    socs: SOCS,
    boards: BOARDS,
    hal_modules: &["hal_renesas"],
    // e² studio and the FSP set up their own builds and need nothing from the environment.
    env_prefixes: &[],
    env_vars: &[],
    notable_env_vars: &[],
    path_markers: &[],
    usb_ids: &[
        // The J-Link OB on FPB and EK boards, but every SEGGER probe matches: a later vendor's
        // exact SEGGER ID would have to come before this profile in `VENDORS`.
        UsbId::any(0x1366, "SEGGER J-Link"),
        UsbId::any(0x045b, "Renesas USB"),
    ],
};

/// The tree's metadata states every Renesas SoC's arch (Arm, Arm64, RX). SoCs with several CPU
/// clusters (some RZ and R-Car) need the cluster in the board name.
const SOCS: &[SocInfo] = &[];

/// Must be re-checked against `boards/` of each supported Zephyr release.
const BOARDS: &[KnownBoard] = &[
    board("fpb_ra6e2", "Renesas FPB-RA6E2"),
    board("fpb_ra4e1", "Renesas FPB-RA4E1"),
    board("ek_ra6m5", "Renesas EK-RA6M5"),
    board("ek_ra8m1", "Renesas EK-RA8M1"),
];
