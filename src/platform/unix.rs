use std::ffi::OsStr;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{InstallHint, Os, SerialAccess};

pub const EXE_SUFFIX: &str = "";
pub const SDK_ARCHIVE_EXT: &str = ".tar.xz";
pub const UV_ARCHIVE_EXT: &str = ".tar.gz";
pub const SCRIPT_PATHEXT: &[&str] = &[];
pub const DEFAULT_PATHEXT: &str = "";
pub const VENV_BIN_DIR: &str = "bin";

pub const STRICT_ENV_ALLOWLIST: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_*",
    "TERM",
    "COLORTERM",
    "TMPDIR",
    "SHELL",
    "SSH_AUTH_SOCK",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "all_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
];

const SERIAL_GROUPS: &[&str] = &["dialout", "uucp"];

pub fn env_key_eq(a: &OsStr, b: &OsStr) -> bool {
    a == b
}

pub fn run_replacing(mut cmd: Command) -> io::Error {
    cmd.exec()
}

pub fn extract_sdk_archive(archive: &Path, dest: &Path) -> io::Result<()> {
    let file = std::fs::File::open(archive)?;
    let xz = liblzma::read::XzDecoder::new_multi_decoder(io::BufReader::new(file));
    let mut tar = tar::Archive::new(xz);
    tar.set_preserve_permissions(true);
    tar.unpack(dest)
}

pub fn tls_config() -> ureq::tls::TlsConfig {
    ureq::tls::TlsConfig::default()
}

pub fn to_cmake_path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub fn user_shell() -> Option<PathBuf> {
    std::env::var_os("SHELL")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

pub fn fallback_shell() -> PathBuf {
    PathBuf::from("/bin/sh")
}

pub fn long_paths_enabled() -> Option<bool> {
    None
}

pub fn serial_access() -> SerialAccess {
    if !cfg!(target_os = "linux") {
        return SerialAccess::NotApplicable;
    }
    let Ok(out) = Command::new("id").arg("-Gn").output() else {
        return SerialAccess::Unknown;
    };
    let groups = String::from_utf8_lossy(&out.stdout);
    if groups
        .split_whitespace()
        .any(|g| SERIAL_GROUPS.contains(&g))
    {
        SerialAccess::Ok
    } else {
        SerialAccess::MissingGroup {
            candidates: SERIAL_GROUPS,
        }
    }
}

pub fn install_hint(os: Os, tool: &str) -> Option<InstallHint> {
    let hint = |command, alternative| Some(InstallHint::new(command, alternative));
    match (os, tool) {
        (Os::MacOs, "git") => hint("xcode-select --install", Some("brew install git")),
        (Os::MacOs, "cmake") => hint("brew install cmake", None),
        (Os::MacOs, "ninja") => hint("brew install ninja", None),
        (Os::MacOs, "dtc") => hint("brew install dtc", None),
        (Os::Linux, "git") => hint(
            "sudo apt install git",
            Some("your distribution's equivalent"),
        ),
        (Os::Linux, "cmake") => hint("sudo apt install cmake", None),
        (Os::Linux, "ninja") => hint("sudo apt install ninja-build", None),
        (Os::Linux, "dtc") => hint("sudo apt install device-tree-compiler", None),
        _ => None,
    }
}

/// Not on Windows, the runner runs `JLinkExe` from PATH and nothing else.
pub fn jlink_lookup() -> Vec<super::ToolCandidate> {
    vec![super::ToolCandidate::OnPath("JLinkExe")]
}

/// Not on Windows, the runner runs `rfp-cli` from PATH, whatever the Zephyr version.
pub fn rfp_lookup(_registry: bool) -> Vec<super::ToolCandidate> {
    vec![super::ToolCandidate::OnPath("rfp-cli")]
}

/// Linux: PATH, then `~/STMicroelectronics/...`. macOS: only the app bundle, never PATH.
pub fn stm32cubeprogrammer_lookup() -> Vec<super::ToolCandidate> {
    use super::ToolCandidate::{File, OnPath};
    let bin = Path::new("STMicroelectronics/STM32Cube/STM32CubeProgrammer");
    if cfg!(target_os = "macos") {
        vec![File(Path::new("/Applications").join(bin).join(
            "STM32CubeProgrammer.app/Contents/MacOs/bin/STM32_Programmer_CLI",
        ))]
    } else {
        let mut candidates = vec![OnPath("STM32_Programmer_CLI")];
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(File(
                PathBuf::from(home)
                    .join(bin)
                    .join("bin/STM32_Programmer_CLI"),
            ));
        }
        candidates
    }
}

#[cfg(test)]
pub fn make_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

#[cfg(test)]
pub fn symlink_dir(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// `clonefile(2)` of a whole directory: blocks are shared copy-on-write, files independent.
#[cfg(target_os = "macos")]
pub fn clone_tree(src: &Path, dst: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let (Ok(src), Ok(dst)) = (
        std::ffi::CString::new(src.as_os_str().as_bytes()),
        std::ffi::CString::new(dst.as_os_str().as_bytes()),
    ) else {
        return false;
    };
    /// `CLONE_NOFOLLOW` of <sys/clonefile.h>: do not follow a symlink at `src`.
    const CLONE_NOFOLLOW: u32 = 0x0001;
    // SAFETY: both are valid NUL-terminated paths for the duration of the call.
    unsafe { libc::clonefile(src.as_ptr(), dst.as_ptr(), CLONE_NOFOLLOW) == 0 }
}

/// Linux file systems that clone (btrfs, XFS) do it per file; hard links are used instead.
#[cfg(not(target_os = "macos"))]
pub fn clone_tree(_src: &Path, _dst: &Path) -> bool {
    false
}

pub fn copy_symlink(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(std::fs::read_link(src)?, dst)
}

#[cfg(test)]
pub fn symlink_file(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(test)]
pub fn file_identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.dev(), meta.ino()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jlink_lookup_skips_the_jdks_jlink() {
        // The JDK ships `jlink`, which a case-insensitive file system would match as `JLink`.
        assert_eq!(
            jlink_lookup(),
            [super::super::ToolCandidate::OnPath("JLinkExe")]
        );
    }

    #[test]
    fn extracts_tar_xz_with_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("t.tar.xz");
        let xz = liblzma::write::XzEncoder::new(std::fs::File::create(&archive).unwrap(), 1);
        let mut builder = tar::Builder::new(xz);
        let mut header = tar::Header::new_gnu();
        header.set_size(5);
        header.set_mode(0o755);
        header.set_cksum();
        builder
            .append_data(&mut header, "tc/bin/tc-gcc", &b"hello"[..])
            .unwrap();
        builder.into_inner().unwrap().finish().unwrap();

        let dest = tmp.path().join("out");
        extract_sdk_archive(&archive, &dest).unwrap();
        let gcc = dest.join("tc/bin/tc-gcc");
        assert_eq!(std::fs::read(&gcc).unwrap(), b"hello");
        assert_eq!(
            std::fs::metadata(&gcc).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
}
