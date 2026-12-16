pub mod activate;
pub mod data;
pub mod west_config;

use std::path::Path;

use crate::error::{Result, ZemError};
use crate::platform;

pub fn ensure_not_home(root: &Path) -> Result<()> {
    let root = platform::canonicalize_lenient(root);
    match platform::home_dir().map(|h| platform::canonicalize_lenient(&h)) {
        Some(home) if home == root => Err(ZemError::ProjectIsHome(root)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_home_directory() {
        if let Some(home) = platform::home_dir() {
            assert!(matches!(
                ensure_not_home(&home),
                Err(ZemError::ProjectIsHome(_))
            ));
        }
    }
}
