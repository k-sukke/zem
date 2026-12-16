//! A project's data in `ZEM_HOME/projects/<name>-<hash>/`: its west configuration, activate
//! scripts, shell rc files and logs. The project itself holds only `.zephyr-version`.
//! Everything here is regenerated from the project root and the version's environment.

use std::path::{Path, PathBuf};

use super::activate::{self, ACTIVATE_BAT, ACTIVATE_FISH, ACTIVATE_PS1, ACTIVATE_SH};
use super::ensure_not_home;
use super::west_config::WEST_CONFIG_FILE;
use crate::env::shell::ShellKind;
use crate::error::{Result, ZemError};
use crate::fsutil;
use crate::home::ZemHome;
use crate::home::keys::project_dir_name;
use crate::platform;

/// Holds the project root's path, so `zem cache` can tell whose data a directory is.
pub const ROOT_FILE: &str = "root";

#[derive(Debug, Clone)]
pub struct ProjectData {
    root: PathBuf,
    dir: PathBuf,
}

impl ProjectData {
    pub fn new(root: &Path, home: &ZemHome) -> Result<Self> {
        let root = platform::canonicalize(root).map_err(ZemError::io(root))?;
        ensure_not_home(&root)?;
        let dir = home.projects_dir().join(project_dir_name(&root));
        Ok(ProjectData { root, dir })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The project directory's name, for messages.
    pub fn name(&self) -> String {
        self.root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.root.display().to_string())
    }

    pub fn west_config_path(&self) -> PathBuf {
        self.dir.join(WEST_CONFIG_FILE)
    }

    pub fn shell_dir(&self) -> PathBuf {
        self.dir.join("shell")
    }

    pub fn activate_path(&self, kind: ShellKind) -> PathBuf {
        self.dir.join(match kind {
            ShellKind::Fish => ACTIVATE_FISH,
            ShellKind::PowerShell => ACTIVATE_PS1,
            ShellKind::Cmd => ACTIVATE_BAT,
            _ => ACTIVATE_SH,
        })
    }

    /// Writes the root file and the activate scripts when they differ.
    pub fn prepare(&self, zem_exe: &Path) -> Result<()> {
        let root_file = self.dir.join(ROOT_FILE);
        let root = self.root.to_string_lossy();
        if std::fs::read_to_string(&root_file).ok().as_deref() != Some(&*root) {
            fsutil::atomic_write(&root_file, root.as_bytes())?;
        }
        activate::write_activate_scripts(&self.dir, &self.root, zem_exe)
    }
}

/// The project root a data directory belongs to, from its root file.
pub fn root_of(dir: &Path) -> Option<PathBuf> {
    std::fs::read_to_string(dir.join(ROOT_FILE))
        .ok()
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_lives_in_zem_home_per_root() {
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().join("home"));
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let da = ProjectData::new(&a, &home).unwrap();
        let db = ProjectData::new(&b, &home).unwrap();
        assert!(da.dir().starts_with(home.projects_dir()));
        assert_ne!(da.dir(), db.dir());
        assert!(
            da.dir()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("a-")
        );
        da.prepare(Path::new("/bin/zem")).unwrap();
        assert_eq!(root_of(da.dir()).as_deref(), Some(da.root()));
        assert!(da.activate_path(ShellKind::Posix).is_file());
        assert!(!a.join(".zem").exists());
    }
}
