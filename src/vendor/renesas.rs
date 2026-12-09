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
        // The J-Link OB on FPB and EK boards; its virtual COM port carries the console.
        UsbId::any(0x1366, "SEGGER J-Link"),
        UsbId::any(0x045b, "Renesas USB"),
    ],
};

/// RA SoCs have one Cortex-M core and the Arm toolchain, which the tree's metadata states.
/// SoCs of other Renesas series with several clusters (RZ) need the cluster in the board name.
const SOCS: &[SocInfo] = &[];

/// Must be re-checked against `boards/` of each supported Zephyr release.
const BOARDS: &[KnownBoard] = &[
    board("fpb_ra6e2", "Renesas FPB-RA6E2"),
    board("ek_ra6m5", "Renesas EK-RA6M5"),
    board("ek_ra8m1", "Renesas EK-RA8M1"),
];
