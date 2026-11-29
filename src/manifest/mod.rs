//! The project's west.yml: reading it, pinning its revisions, and the minimal one `zem init`
//! writes.

pub mod module_yml;
pub mod template;
mod west_yml;

pub use west_yml::{
    FrozenProject, ProjectManifest, TopProject, frozen_projects, is_sha, override_revisions,
};

/// Directory of the copied manifest inside a shared workspace (`manifest.path`).
pub const MANIFEST_DIR: &str = "manifest";

/// The west project that holds Zephyr itself.
pub const ZEPHYR_PROJECT: &str = "zephyr";
