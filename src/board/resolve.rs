use std::path::PathBuf;

use super::{Arch, BoardError, BoardId, SocId};
use crate::vendor::VendorProfile;

/// A board resolved from the Zephyr tree (or a project board root) by `board_yml::resolve`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTarget {
    /// Passed verbatim to `west build -b` (with the default CPU cluster added if needed).
    pub board: String,
    pub vendor: &'static VendorProfile,
    pub soc: SocId,
    pub arch: Arch,
    pub toolchains: Vec<String>,
    pub hal_modules: Vec<String>,
    pub blob_modules: Vec<String>,
    /// Directory of the board's board.yml.
    pub board_dir: PathBuf,
}

/// `[target].arch` must agree with what zem found.
pub(super) fn check_arch(
    requested: Option<Arch>,
    soc: &str,
    actual: Arch,
) -> Result<(), BoardError> {
    match requested {
        Some(requested) if requested != actual => Err(BoardError::ArchMismatch {
            requested,
            soc: soc.to_string(),
            actual,
        }),
        _ => Ok(()),
    }
}

/// The target for `board` (the full name passed to `west build -b`) on `soc` of `vendor`.
/// The toolchain is the SoC's own when the profile names one, else the architecture's.
pub(super) fn build(
    board: &BoardId,
    board_dir: PathBuf,
    vendor: &'static VendorProfile,
    soc: &str,
    arch: Arch,
    soc_toolchain: Option<&str>,
) -> Result<ResolvedTarget, BoardError> {
    let toolchains = match soc_toolchain.or(arch.default_toolchain()) {
        Some(toolchain) => vec![toolchain.to_string()],
        // Host builds (native_sim) use the host compiler.
        None if arch == Arch::Posix => Vec::new(),
        None => {
            return Err(BoardError::NoToolchain {
                soc: soc.to_string(),
                arch,
            });
        }
    };
    Ok(ResolvedTarget {
        board: board.to_string(),
        vendor,
        soc: SocId::new(soc),
        arch,
        toolchains,
        hal_modules: vendor.hal_modules.iter().map(|m| m.to_string()).collect(),
        blob_modules: vendor.blob_modules.iter().map(|m| m.to_string()).collect(),
        board_dir,
    })
}
