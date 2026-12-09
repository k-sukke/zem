//! The only place where OS-specific behaviour may live.
//!
//! Code outside this module must not use `cfg(unix)`, `cfg(windows)` or `cfg(target_os)`;
//! `scripts/check-platform-boundary.sh` enforces this in CI.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{Result, ZemError};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as imp;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as imp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    MacOs,
    Linux,
    Windows,
    Other,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Os::MacOs
        } else if cfg!(target_os = "linux") {
            Os::Linux
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Other
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Os::MacOs => "macOS",
            Os::Linux => "Linux",
            Os::Windows => "Windows",
            Os::Other => "this OS",
        }
    }

    /// Whether zem can create and run environments (not just parse config) on this OS.
    pub fn runs_environments(self) -> bool {
        matches!(self, Os::MacOs | Os::Linux | Os::Windows)
    }
}

pub fn arch_name() -> &'static str {
    std::env::consts::ARCH
}

/// `macOS aarch64`: this host, for messages about missing downloads.
pub fn host_description() -> String {
    format!("{} {}", Os::current().name(), arch_name())
}

pub fn ensure_supported(feature: &'static str) -> Result<()> {
    let os = Os::current();
    if os.runs_environments() {
        Ok(())
    } else {
        Err(ZemError::Unsupported {
            feature,
            os: os.name(),
        })
    }
}

pub fn home_dir() -> Option<PathBuf> {
    home::home_dir().filter(|p| !p.as_os_str().is_empty())
}

pub fn default_zem_home() -> Result<PathBuf> {
    home_dir()
        .map(|h| h.join(".zem"))
        .ok_or(ZemError::NoHomeDir)
}

pub fn exe_name(base: &str) -> OsString {
    let mut name = OsString::from(base);
    name.push(imp::EXE_SUFFIX);
    name
}

pub fn venv_bin_dir(venv: &Path) -> PathBuf {
    venv.join(imp::VENV_BIN_DIR)
}

/// Extensions zem adds to `PATHEXT` in its environments. Zephyr's west runners check scripts
/// such as `esptool.py` with `shutil.which`, which on Windows only accepts files whose
/// extension is in `PATHEXT`, so `west flash` failed with "esptool.py not found".
pub fn script_pathext() -> &'static [&'static str] {
    imp::SCRIPT_PATHEXT
}

/// Windows' own `PATHEXT`, used when the variable is unset.
pub fn default_pathext() -> &'static str {
    imp::DEFAULT_PATHEXT
}

pub fn venv_python(venv: &Path) -> PathBuf {
    venv_bin_dir(venv).join(exe_name("python"))
}

/// Target triple of the uv release asset for this host (`uv-<target><uv_archive_ext>`), or `None`.
pub fn uv_target() -> Option<&'static str> {
    match (Os::current(), arch_name()) {
        (Os::MacOs, "aarch64") => Some("aarch64-apple-darwin"),
        (Os::MacOs, "x86_64") => Some("x86_64-apple-darwin"),
        (Os::Linux, "x86_64") => Some("x86_64-unknown-linux-musl"),
        (Os::Linux, "aarch64") => Some("aarch64-unknown-linux-musl"),
        (Os::Windows, "x86_64") => Some("x86_64-pc-windows-msvc"),
        (Os::Windows, "aarch64") => Some("aarch64-pc-windows-msvc"),
        _ => None,
    }
}

/// Archive format of uv release assets: `.tar.gz` on Unix, `.zip` on Windows.
pub fn uv_archive_ext() -> &'static str {
    imp::UV_ARCHIVE_EXT
}

/// Environment variable names are case-insensitive on Windows (`Path` == `PATH`).
pub fn env_key_eq(a: &OsStr, b: &OsStr) -> bool {
    imp::env_key_eq(a, b)
}

/// Variables kept by the strict (allowlist) isolation mode. A trailing `*` matches a prefix.
pub fn strict_env_allowlist() -> &'static [&'static str] {
    imp::STRICT_ENV_ALLOWLIST
}

/// Path rendered for CMake `-D` values, which mis-handle backslashes.
pub fn to_cmake_path(p: &Path) -> String {
    imp::to_cmake_path(p)
}

/// Where a west runner looks for its host tool, in the runner's own order: a program name
/// searched on PATH, or a fixed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolCandidate {
    OnPath(&'static str),
    File(PathBuf),
}

/// How west's jlink runner finds J-Link Commander on this OS (`jlink.py`).
pub fn jlink_lookup() -> Vec<ToolCandidate> {
    imp::jlink_lookup()
}

/// How west's stm32cubeprogrammer runner finds `STM32_Programmer_CLI` on this OS.
pub fn stm32cubeprogrammer_lookup() -> Vec<ToolCandidate> {
    imp::stm32cubeprogrammer_lookup()
}

/// How west's rfp runner finds `rfp-cli` on this OS. From Zephyr v4.3 (`registry`), the runner
/// on Windows takes it from the folder of Renesas Flash Programmer that the registry names, and
/// uses PATH only when the registry has none; before v4.3, and on other OSes, it uses PATH.
pub fn rfp_lookup(registry: bool) -> Vec<ToolCandidate> {
    imp::rfp_lookup(registry)
}

/// The program of a shell command such as `"C:\...\RFPV3.exe" "%1"`: the first quoted string,
/// which the rfp runner takes with `"(.*?)".*` (nothing unless the command starts with a quote).
#[cfg_attr(not(windows), allow(dead_code))]
fn quoted_program(command: &str) -> Option<&str> {
    command
        .strip_prefix('"')?
        .split_once('"')
        .map(|(program, _)| program)
}

/// Mark a file executable (a no-op on Windows, where the extension decides).
#[cfg(test)]
pub fn make_executable(path: &Path) -> io::Result<()> {
    imp::make_executable(path)
}

/// Create a directory symlink. On Windows this needs Developer Mode or admin rights.
#[cfg(test)]
pub fn symlink_dir(target: &Path, link: &Path) -> io::Result<()> {
    imp::symlink_dir(target, link)
}

/// Copy the file or directory tree `src` to `dst` (which must not exist) as a copy-on-write
/// clone in one call, where the file system can (APFS on macOS). False when it could not; whatever a
/// failure left at `dst` is the caller's to remove.
pub fn clone_tree(src: &Path, dst: &Path) -> bool {
    imp::clone_tree(src, dst)
}

/// Recreate the symlink `src` at `dst`, pointing where `src` points (as is, relative or not).
/// Windows needs to know whether it is a link to a directory; that comes from `src` itself,
/// whose target may not resolve where it is copied from.
pub fn copy_symlink(src: &Path, dst: &Path) -> io::Result<()> {
    imp::copy_symlink(src, dst)
}

#[cfg(test)]
pub fn symlink_file(target: &Path, link: &Path) -> io::Result<()> {
    imp::symlink_file(target, link)
}

/// Identity of a file on disk, the same for all of its hard links (`None` where unknown: on
/// Windows, stable Rust does not expose the file index).
#[cfg(test)]
pub fn file_identity(path: &Path) -> Option<(u64, u64)> {
    imp::file_identity(path)
}

/// Canonicalize without producing `\\?\` verbatim paths on Windows.
pub fn canonicalize(p: &Path) -> io::Result<PathBuf> {
    dunce::canonicalize(p)
}

/// Canonicalize the longest existing ancestor and re-append the rest, so paths that do not
/// exist yet (e.g. a fresh ZEM_HOME) can still be compared with canonical ones.
pub fn canonicalize_lenient(p: &Path) -> PathBuf {
    let mut existing = p;
    let mut rest = Vec::new();
    loop {
        if let Ok(canon) = canonicalize(existing) {
            return rest.iter().rev().fold(canon, |acc, part| acc.join(part));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                existing = parent;
            }
            _ => return p.to_path_buf(),
        }
    }
}

/// Host name used in Zephyr SDK release asset names, e.g. `macos-aarch64`.
pub fn sdk_host() -> Option<&'static str> {
    match (Os::current(), arch_name()) {
        (Os::MacOs, "aarch64") => Some("macos-aarch64"),
        (Os::MacOs, "x86_64") => Some("macos-x86_64"),
        (Os::Linux, "x86_64") => Some("linux-x86_64"),
        (Os::Linux, "aarch64") => Some("linux-aarch64"),
        (Os::Windows, "x86_64") => Some("windows-x86_64"),
        _ => None,
    }
}

pub fn sdk_archive_ext() -> &'static str {
    imp::SDK_ARCHIVE_EXT
}

/// Unpack an SDK release archive (`sdk_archive_ext`) into `dest`.
pub fn extract_sdk_archive(archive: &Path, dest: &Path) -> io::Result<()> {
    imp::extract_sdk_archive(archive, dest)
}

/// TLS backend for downloads: rustls with bundled roots on Unix, the OS (SChannel and the
/// Windows certificate store) on Windows.
pub fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(imp::tls_config())
        .build()
        .into()
}

/// Hand the terminal over to `cmd`: `exec` on Unix, so signals and the exit code pass through
/// unchanged; spawn, wait and exit with the child's code on Windows. Returns only on failure.
pub fn run_replacing(cmd: Command) -> ZemError {
    let command = crate::process::display_command(&cmd);
    ZemError::Spawn {
        command,
        source: imp::run_replacing(cmd),
    }
}

/// The user's login shell: `$SHELL` on Unix. `None` on Windows, where `$SHELL` is only set
/// inside MSYS/Git Bash and holds a path that native programs cannot start.
pub fn user_shell() -> Option<PathBuf> {
    imp::user_shell()
}

/// Shell for `zem shell` when the user has none: `/bin/sh` on Unix, PowerShell on Windows
/// (PowerShell 7 `pwsh` if installed, else the built-in Windows PowerShell).
pub fn fallback_shell() -> PathBuf {
    imp::fallback_shell()
}

/// Whether Win32 paths longer than 260 characters are enabled (the `LongPathsEnabled`
/// registry value). `None` where the limit does not exist or could not be read.
pub fn long_paths_enabled() -> Option<bool> {
    imp::long_paths_enabled()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SerialAccess {
    Ok,
    MissingGroup { candidates: &'static [&'static str] },
    Unknown,
    NotApplicable,
}

pub fn serial_access() -> SerialAccess {
    imp::serial_access()
}

/// How to install a host tool: a command `zem doctor --fix` can print as-is, plus an
/// optional alternative for humans.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstallHint {
    pub command: &'static str,
    pub alternative: Option<&'static str>,
}

impl InstallHint {
    pub const fn new(command: &'static str, alternative: Option<&'static str>) -> Self {
        InstallHint {
            command,
            alternative,
        }
    }
}

impl std::fmt::Display for InstallHint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.alternative {
            Some(alt) => write!(f, "{}  (or: {alt})", self.command),
            None => f.write_str(self.command),
        }
    }
}

pub fn install_hint(tool: &str) -> Option<InstallHint> {
    imp::install_hint(Os::current(), tool)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_quoted_program_of_a_shell_command() {
        assert_eq!(
            quoted_program(r#""C:\Program Files\Renesas\RFP\RFPV3.exe" "%1""#),
            Some(r"C:\Program Files\Renesas\RFP\RFPV3.exe")
        );
        assert_eq!(quoted_program(r"C:\RFP\RFPV3.exe %1"), None);
        assert_eq!(quoted_program(r#""unterminated"#), None);
    }

    #[test]
    fn venv_python_lives_in_bin_dir() {
        let venv = Path::new("venv");
        assert_eq!(venv_python(venv).parent().unwrap(), venv_bin_dir(venv));
    }

    #[test]
    fn exe_name_keeps_base() {
        assert!(exe_name("west").to_string_lossy().starts_with("west"));
    }

    #[test]
    fn env_key_eq_is_reflexive() {
        assert!(env_key_eq(OsStr::new("PATH"), OsStr::new("PATH")));
        assert!(!env_key_eq(OsStr::new("PATH"), OsStr::new("HOME")));
    }

    #[test]
    fn canonicalize_lenient_handles_missing_tail() {
        let tmp = std::env::temp_dir();
        let missing = tmp.join("zem-does-not-exist").join("child");
        let got = canonicalize_lenient(&missing);
        assert_eq!(
            got,
            canonicalize(&tmp)
                .unwrap()
                .join("zem-does-not-exist")
                .join("child")
        );
    }
}
