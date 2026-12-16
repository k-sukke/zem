//! Python environments, created by the uv that zem manages. Each Zephyr version has its own
//! (`versions/<ver>/venv`), built by `zem install` and grown by `zem board add`.

use std::path::{Path, PathBuf};

use crate::env::EnvBuilder;
use crate::error::Result;
use crate::home::ZemHome;
use crate::platform;
use crate::process::Runner;

pub const DEFAULT_PYTHON_VERSION: &str = "3.12";

/// Zephyr's requirements installed into a version's venv, relative to the zephyr checkout:
/// the base set, plus run-test for the flash and debug tools west's runners import (pyOCD for
/// `west flash -r pyocd` and `west rtt`). Build-test and compliance are for Zephyr's own CI;
/// extras holds vendor tools (NXP's spsdk) to add with that vendor's profile.
pub const REQUIREMENTS: &[&str] = &[
    "scripts/requirements-base.txt",
    "scripts/requirements-run-test.txt",
];

pub fn west_bin(dir: &Path) -> PathBuf {
    platform::venv_bin_dir(dir).join(platform::exe_name("west"))
}

/// `west manifest --freeze --active-only` needs west 1.4.
pub const WEST_REQUIREMENT: &str = "west>=1.4";

/// What uv says when requirements conflict.
pub const UNSATISFIABLE: &str = "No solution found when resolving dependencies";

/// What every build needs. Venvs are always created by the managed uv, never a host tool.
pub struct Builder<'a> {
    pub home: &'a ZemHome,
    pub uv: &'a Path,
    pub env: &'a EnvBuilder,
    pub runner: &'a Runner,
}

impl Builder<'_> {
    pub fn create(&self, python: &str, dir: &Path) -> Result<()> {
        let mut cmd = self.env.command(self.uv);
        cmd.arg("venv").arg(dir).args([
            "--python",
            python,
            "--python-preference",
            "only-managed",
            "--no-project",
        ]);
        self.runner.run(&mut cmd)
    }

    pub fn install(
        &self,
        dir: &Path,
        requirements: &[PathBuf],
        constraints: Option<&Path>,
        packages: &[String],
    ) -> Result<()> {
        let mut cmd = self.env.command(self.uv);
        cmd.args(["pip", "install", "--python"])
            .arg(platform::venv_python(dir));
        for requirements in requirements {
            cmd.arg("-r").arg(requirements);
        }
        if let Some(constraints) = constraints {
            cmd.arg("-c").arg(constraints);
        }
        cmd.args(packages);
        self.runner.run(&mut cmd)
    }

    pub fn freeze(&self, dir: &Path) -> Result<Vec<String>> {
        let mut cmd = self.env.command(self.uv);
        cmd.args(["pip", "freeze", "--python"])
            .arg(platform::venv_python(dir));
        Ok(parse_freeze(&self.runner.output(&mut cmd)?))
    }
}

/// `name==version` lines of `pip freeze`, sorted case-insensitively.
pub fn parse_freeze(out: &str) -> Vec<String> {
    let mut pins: Vec<String> = out
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#') && l.contains("=="))
        .map(str::to_string)
        .collect();
    pins.sort_by_key(|p| p.to_ascii_lowercase());
    pins.dedup();
    pins
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freeze_keeps_pins_sorted() {
        let pins = parse_freeze("# comment\nwest==1.4.0\nPyYAML==6.0\n-e git+x\nanytree==2.12\n");
        assert_eq!(pins, ["anytree==2.12", "PyYAML==6.0", "west==1.4.0"]);
    }
}
