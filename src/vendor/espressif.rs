//! Espressif ESP32 series.

use super::{PathMarker, SocInfo, UsbId, VendorProfile, soc};
use crate::board::Arch;

pub const PROFILE: VendorProfile = VendorProfile {
    id: "espressif",
    soc_dir: "espressif",
    socs: SOCS,
    hal_modules: &["hal_espressif"],
    env_prefixes: &["IDF_"],
    env_vars: &[
        "ESP_IDF_VERSION",
        "ESP_ROM_ELF_DIR",
        "ESPRESSIF_TOOLCHAIN_PATH",
    ],
    notable_env_vars: &[
        "IDF_PATH",
        "IDF_TOOLS_PATH",
        "IDF_PYTHON_ENV_PATH",
        "ESPRESSIF_TOOLCHAIN_PATH",
    ],
    path_markers: &[
        PathMarker::Exact(".espressif"),
        PathMarker::Prefix("esp-idf"),
    ],
    usb_ids: &[
        UsbId::exact(0x303a, 0x1001, "ESP USB-Serial/JTAG"),
        UsbId::any(0x303a, "Espressif USB"),
    ],
};

const SOCS: &[SocInfo] = &[
    soc(
        "esp32",
        Arch::Xtensa,
        Some("xtensa-espressif_esp32_zephyr-elf"),
        Some("procpu"),
    ),
    soc(
        "esp32s2",
        Arch::Xtensa,
        Some("xtensa-espressif_esp32s2_zephyr-elf"),
        None,
    ),
    soc(
        "esp32s3",
        Arch::Xtensa,
        Some("xtensa-espressif_esp32s3_zephyr-elf"),
        Some("procpu"),
    ),
    soc("esp32c2", Arch::Riscv, None, None),
    soc("esp32c3", Arch::Riscv, None, None),
    soc("esp32c6", Arch::Riscv, None, Some("hpcore")),
    soc("esp32h2", Arch::Riscv, None, None),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolchain_matches_arch() {
        for soc in SOCS {
            // Only Xtensa needs a per-SoC toolchain; RISC-V uses the architecture default.
            match soc.arch {
                Arch::Xtensa => assert!(soc.toolchain.unwrap().starts_with("xtensa-espressif_")),
                _ => assert_eq!(soc.toolchain, None),
            }
        }
    }

    #[test]
    fn xtensa_toolchains_are_per_soc() {
        let tc = |name| PROFILE.soc(name).unwrap().toolchain.unwrap();
        assert_eq!(tc("esp32"), "xtensa-espressif_esp32_zephyr-elf");
        assert_eq!(tc("esp32s2"), "xtensa-espressif_esp32s2_zephyr-elf");
        assert_eq!(tc("esp32s3"), "xtensa-espressif_esp32s3_zephyr-elf");
    }
}
