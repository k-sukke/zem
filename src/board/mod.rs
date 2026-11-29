pub mod board_yml;
#[cfg(test)]
mod fixtures;
mod qualifier;
mod resolve;
mod soc;

use std::fmt;

use miette::Diagnostic;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use qualifier::BoardId;
pub use resolve::{ResolutionSource, ResolvedTarget, resolve_static};
pub use soc::SocId;

/// CPU architecture, one per directory under Zephyr's `arch/` (v4.0 and later).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Arch {
    Arc,
    Arm,
    Arm64,
    Mips,
    Posix,
    Riscv,
    Rx,
    Sparc,
    X86,
    Xtensa,
}

impl Arch {
    pub fn as_str(self) -> &'static str {
        match self {
            Arch::Arc => "arc",
            Arch::Arm => "arm",
            Arch::Arm64 => "arm64",
            Arch::Mips => "mips",
            Arch::Posix => "posix",
            Arch::Riscv => "riscv",
            Arch::Rx => "rx",
            Arch::Sparc => "sparc",
            Arch::X86 => "x86",
            Arch::Xtensa => "xtensa",
        }
    }
}

impl Arch {
    /// Zephyr SDK toolchain for the architecture when it does not depend on the SoC.
    /// Xtensa toolchains are per SoC (vendor profiles name them), and posix builds with the
    /// host compiler.
    pub fn default_toolchain(self) -> Option<&'static str> {
        match self {
            Arch::Arc => Some("arc-zephyr-elf"),
            Arch::Arm => Some("arm-zephyr-eabi"),
            Arch::Arm64 => Some("aarch64-zephyr-elf"),
            Arch::Mips => Some("mips-zephyr-elf"),
            Arch::Riscv => Some("riscv64-zephyr-elf"),
            Arch::Rx => Some("rx-zephyr-elf"),
            Arch::Sparc => Some("sparc-zephyr-elf"),
            Arch::X86 => Some("x86_64-zephyr-elf"),
            Arch::Posix | Arch::Xtensa => None,
        }
    }

    /// West projects every target of the architecture may build with, whatever the vendor.
    /// Arm's CMSIS moved between releases (Cortex-M uses `cmsis` up to v4.1 and `cmsis_6`
    /// from v4.2), so callers keep the ones the Zephyr release's west.yml has.
    pub fn modules(self) -> &'static [&'static str] {
        match self {
            Arch::Arm => &["cmsis", "cmsis_6"],
            _ => &[],
        }
    }
}

impl fmt::Display for Arch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Error, Diagnostic, PartialEq, Eq)]
pub enum BoardError {
    #[error("invalid board name `{board}`: {reason}")]
    #[diagnostic(
        code(zem::board::invalid),
        help("board names look like `name[@revision][/soc[/cpucluster[/variant]]]`")
    )]
    Invalid { board: String, reason: &'static str },

    #[error(
        "board `{board}` targets SoC `{soc}` (soc/{soc_dir}), whose vendor zem does not support yet"
    )]
    #[diagnostic(
        code(zem::board::unsupported_soc),
        help("zem supports SoCs of: {supported}")
    )]
    UnsupportedSoc {
        board: String,
        soc: String,
        soc_dir: String,
        supported: String,
    },

    #[error("cannot tell the CPU architecture of `{board}`")]
    #[diagnostic(
        code(zem::board::unknown_arch),
        help("the board has no twister metadata with `arch`; set [target].arch in zem.toml")
    )]
    UnknownArch { board: String },

    #[error("no Zephyr SDK toolchain is known for SoC {soc} ({arch})")]
    #[diagnostic(
        code(zem::board::no_toolchain),
        help("{arch} toolchains differ per SoC; the vendor profile has to name it")
    )]
    NoToolchain { soc: String, arch: Arch },

    #[error("board `{board}` uses SoC {expected}, but the qualifier says `{actual}`")]
    #[diagnostic(code(zem::board::soc_mismatch))]
    SocMismatch {
        board: String,
        expected: String,
        actual: String,
    },

    #[error("board `{board}` does not exist in Zephyr {version} or the project's board roots")]
    #[diagnostic(
        code(zem::board::not_in_zephyr),
        help(
            "board names change between Zephyr releases; check boards/ in this release or pick another version. A custom board goes in the project's boards/<vendor>/<board>/board.yml, or in a directory listed in [target].board_roots"
        )
    )]
    NotInZephyr { board: String, version: String },

    #[error("board `{board}` is defined twice: in {first} and in {second}")]
    #[diagnostic(
        code(zem::board::defined_twice),
        help(
            "Zephyr refuses duplicate board names; rename the custom board or drop one of the board roots"
        )
    )]
    DefinedTwice {
        board: String,
        first: String,
        second: String,
    },

    #[error("board root {root} has no boards/ directory")]
    #[diagnostic(
        code(zem::board::no_boards_dir),
        help(
            "[target].board_roots lists directories that hold boards/<vendor>/<board>/, not the board directories themselves"
        )
    )]
    NoBoardsDir { root: String },

    #[error("board `{board}` does not have SoC {soc} (available: {available})")]
    #[diagnostic(code(zem::board::soc_not_on_board))]
    SocNotOnBoard {
        board: String,
        soc: String,
        available: String,
    },

    #[error("`{board}` is not a valid build target")]
    #[diagnostic(code(zem::board::invalid_target), help("valid targets: {valid}"))]
    InvalidTarget { board: String, valid: String },

    #[error("[target].arch = \"{requested}\" conflicts with SoC {soc}, which is {actual}")]
    #[diagnostic(
        code(zem::board::arch_mismatch),
        help("remove [target].arch; it is detected from the board automatically")
    )]
    ArchMismatch {
        requested: Arch,
        soc: String,
        actual: Arch,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arch_serde_matches_zephyr_arch_dirs() {
        for name in [
            "arc", "arm", "arm64", "mips", "posix", "riscv", "rx", "sparc", "x86", "xtensa",
        ] {
            let arch: Arch = serde_json::from_value(serde_json::json!(name)).unwrap();
            assert_eq!(arch.as_str(), name);
            assert_eq!(serde_json::to_value(arch).unwrap(), name);
        }
        assert!(serde_json::from_value::<Arch>(serde_json::json!("avr")).is_err());
    }

    #[test]
    fn default_toolchains_follow_sdk_names() {
        assert_eq!(Arch::Arm.default_toolchain(), Some("arm-zephyr-eabi"));
        assert_eq!(Arch::Arm64.default_toolchain(), Some("aarch64-zephyr-elf"));
        assert_eq!(Arch::Riscv.default_toolchain(), Some("riscv64-zephyr-elf"));
        assert_eq!(Arch::Xtensa.default_toolchain(), None);
        assert_eq!(Arch::Posix.default_toolchain(), None);
    }
}
