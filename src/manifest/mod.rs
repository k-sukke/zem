//! West manifests: the internal one of a version's workspace and Zephyr's `module.yml`.

pub mod module_yml;
pub mod template;

/// Directory of the internal manifest inside a version's workspace (`manifest.path`).
pub const MANIFEST_DIR: &str = "manifest";

/// The west project that holds Zephyr itself.
pub const ZEPHYR_PROJECT: &str = "zephyr";
