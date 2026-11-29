//! What zem knows about each MCU vendor, as data.
//!
//! Vendor-specific values (SoCs, HAL and blob modules, conflicting host SDKs, USB IDs) live
//! in one [`VendorProfile`] per vendor. The rest of zem asks this module instead of naming a
//! vendor, so adding a vendor means adding a profile to [`VENDORS`].

mod espressif;
mod raspberrypi;

use crate::board::Arch;

pub const VENDORS: &[&VendorProfile] = &[&espressif::PROFILE, &raspberrypi::PROFILE];

#[derive(PartialEq, Eq)]
pub struct VendorProfile {
    /// Identifies the SoC vendor (recorded in state.json). Not a board.yml `vendor`, which
    /// names the board maker (`seeed` for `xiao_esp32c3`).
    pub id: &'static str,
    /// Directory under Zephyr's `soc/` that holds this vendor's SoCs. Any SoC defined there
    /// belongs to the vendor, listed in `socs` or not.
    pub soc_dir: &'static str,
    /// Per-SoC exceptions (toolchain, default cluster, arch fallback). Not every SoC of the
    /// vendor: the vendor of a SoC is whoever owns its `soc/<dir>/`.
    pub socs: &'static [SocInfo],
    /// Boards `zem init` offers in its list; not every board.
    pub boards: &'static [KnownBoard],
    /// West projects every target of this vendor builds with.
    pub hal_modules: &'static [&'static str],
    /// Modules that need `west blobs fetch`.
    pub blob_modules: &'static [&'static str],
    /// Variables set by this vendor's own SDK, removed from zem's child processes.
    pub env_prefixes: &'static [&'static str],
    pub env_vars: &'static [&'static str],
    /// Of those, the ones `zem doctor` warns about when set in the user's shell.
    pub notable_env_vars: &'static [&'static str],
    /// PATH components (compared in lower case) that belong to this vendor's own SDK.
    pub path_markers: &'static [PathMarker],
    /// USB devices shown with a friendly name by `zem doctor`.
    pub usb_ids: &'static [UsbId],
}

/// Only the id: the tables would bury every `ResolvedTarget` printed with `{:?}`.
impl std::fmt::Debug for VendorProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "VendorProfile({})", self.id)
    }
}

impl VendorProfile {
    pub fn soc(&self, name: &str) -> Option<&'static SocInfo> {
        self.socs.iter().find(|soc| soc.name == name)
    }
}

/// Per-SoC facts the Zephyr tree does not state: the Xtensa toolchain, the main CPU cluster,
/// and the architecture for boards without twister metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SocInfo {
    pub name: &'static str,
    pub arch: Arch,
    /// Zephyr SDK toolchain, when it differs from the architecture's default (Xtensa).
    pub toolchain: Option<&'static str>,
    /// CPU cluster a board name without one targets, for SoCs with several clusters
    /// (`procpu` on ESP32). The order in soc.yml says nothing about which core is the main one.
    pub default_cpucluster: Option<&'static str>,
}

/// A board `zem init` offers in its list. Any other Zephyr board can be typed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownBoard {
    pub name: &'static str,
    pub description: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathMarker {
    Exact(&'static str),
    Prefix(&'static str),
}

impl PathMarker {
    fn matches(self, component: &str) -> bool {
        match self {
            PathMarker::Exact(name) => component == name,
            PathMarker::Prefix(prefix) => component.starts_with(prefix),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsbId {
    pub vid: u16,
    /// `None` matches every product of the vendor ID.
    pub pid: Option<u16>,
    pub name: &'static str,
}

impl UsbId {
    pub const fn exact(vid: u16, pid: u16, name: &'static str) -> Self {
        UsbId {
            vid,
            pid: Some(pid),
            name,
        }
    }

    pub const fn any(vid: u16, name: &'static str) -> Self {
        UsbId {
            vid,
            pid: None,
            name,
        }
    }

    pub fn matches(&self, vid: u16, pid: u16) -> bool {
        self.vid == vid && self.pid.is_none_or(|p| p == pid)
    }
}

const fn soc(
    name: &'static str,
    arch: Arch,
    toolchain: Option<&'static str>,
    default_cpucluster: Option<&'static str>,
) -> SocInfo {
    SocInfo {
        name,
        arch,
        toolchain,
        default_cpucluster,
    }
}

const fn board(name: &'static str, description: &'static str) -> KnownBoard {
    KnownBoard { name, description }
}

/// The vendor owning `soc/<dir>/` of the Zephyr tree.
pub fn by_soc_dir(dir: &str) -> Option<&'static VendorProfile> {
    VENDORS.iter().copied().find(|v| v.soc_dir == dir)
}

/// Supported vendors for messages: `espressif (soc/espressif)`.
pub fn supported() -> String {
    VENDORS
        .iter()
        .map(|v| format!("{} (soc/{})", v.id, v.soc_dir))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn known_boards() -> impl Iterator<Item = (&'static VendorProfile, &'static KnownBoard)> {
    VENDORS
        .iter()
        .flat_map(|v| v.boards.iter().map(move |b| (*v, b)))
}

/// Variable-name prefixes of every vendor's SDK. Variables of all vendors are removed, not
/// only the target's: an ESP32 project should not see another vendor's SDK either.
pub fn env_prefixes() -> impl Iterator<Item = &'static str> {
    VENDORS.iter().flat_map(|v| v.env_prefixes.iter().copied())
}

pub fn env_vars() -> impl Iterator<Item = &'static str> {
    VENDORS.iter().flat_map(|v| v.env_vars.iter().copied())
}

pub fn notable_env_vars() -> impl Iterator<Item = &'static str> {
    VENDORS
        .iter()
        .flat_map(|v| v.notable_env_vars.iter().copied())
}

/// Whether a PATH component (already lower-cased) belongs to some vendor's SDK.
pub fn is_vendor_path_component(component: &str) -> bool {
    VENDORS
        .iter()
        .flat_map(|v| v.path_markers)
        .any(|m| m.matches(component))
}

/// Friendly name of a vendor's USB device.
pub fn usb_name(vid: u16, pid: u16) -> Option<&'static str> {
    VENDORS
        .iter()
        .flat_map(|v| v.usb_ids)
        .find(|id| id.matches(vid, pid))
        .map(|id| id.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soc_and_board_names_are_unique_across_vendors() {
        let mut socs: Vec<_> = VENDORS
            .iter()
            .flat_map(|v| v.socs)
            .map(|s| s.name)
            .collect();
        let mut boards: Vec<_> = known_boards().map(|(_, b)| b.name).collect();
        let (n_socs, n_boards) = (socs.len(), boards.len());
        socs.sort_unstable();
        socs.dedup();
        boards.sort_unstable();
        boards.dedup();
        assert_eq!(socs.len(), n_socs);
        assert_eq!(boards.len(), n_boards);
    }

    #[test]
    fn usb_ids_prefer_listed_order() {
        assert_eq!(usb_name(0x303a, 0x1001), Some("ESP USB-Serial/JTAG"));
        assert_eq!(usb_name(0x303a, 0x0002), Some("Espressif USB"));
        assert_eq!(usb_name(0x1234, 0x0001), None);
    }

    #[test]
    fn path_markers() {
        assert!(is_vendor_path_component(".espressif"));
        assert!(is_vendor_path_component("esp-idf-v5.3"));
        assert!(!is_vendor_path_component("espressif"));
    }
}
