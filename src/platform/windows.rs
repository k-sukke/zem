use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{InstallHint, Os, SerialAccess};

pub const EXE_SUFFIX: &str = ".exe";
pub const SDK_ARCHIVE_EXT: &str = ".7z";
pub const UV_ARCHIVE_EXT: &str = ".zip";
pub const SCRIPT_PATHEXT: &[&str] = &[".PY"];
pub const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD;.VBS;.VBE;.JS;.JSE;.WSF;.WSH;.MSC";
pub const VENV_BIN_DIR: &str = "Scripts";

pub const STRICT_ENV_ALLOWLIST: &[&str] = &[
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "USERNAME",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    // 64-bit Program Files even from 32-bit processes; west's stm32cubeprogrammer runner reads it.
    "PROGRAMW6432",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
];

pub fn env_key_eq(a: &OsStr, b: &OsStr) -> bool {
    match (a.to_str(), b.to_str()) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        _ => a == b,
    }
}

/// The console delivers Ctrl-C to every process attached to it. The child decides what it
/// means (west and serial monitors handle it themselves); zem only waits for it to exit, so
/// it must not die first and leave the child running detached from the shell.
pub fn run_replacing(mut cmd: Command) -> io::Error {
    // Fails only if a handler is already installed, which also keeps zem alive.
    let _ = ctrlc::set_handler(|| {});
    match cmd.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(e) => e,
    }
}

pub fn extract_sdk_archive(archive: &Path, dest: &Path) -> io::Result<()> {
    sevenz_rust2::decompress_file(archive, dest).map_err(io::Error::other)
}

pub fn tls_config() -> ureq::tls::TlsConfig {
    ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build()
}

pub fn to_cmake_path(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

pub fn user_shell() -> Option<PathBuf> {
    None
}

pub fn fallback_shell() -> PathBuf {
    which::which("pwsh.exe").unwrap_or_else(|_| PathBuf::from("powershell.exe"))
}

const FILESYSTEM_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\FileSystem";

pub fn long_paths_enabled() -> Option<bool> {
    let out = Command::new("reg")
        .args(["query", FILESYSTEM_KEY, "/v", "LongPathsEnabled"])
        .output()
        .ok()?;
    // A missing value means the default, which is disabled.
    Some(parse_reg_dword(&String::from_utf8_lossy(&out.stdout)).is_some_and(|v| v != 0))
}

/// The value of a `REG_DWORD` line in `reg query` output, e.g. `    X    REG_DWORD    0x1`.
fn parse_reg_dword(output: &str) -> Option<u32> {
    output.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let _name = parts.next()?;
        (parts.next()? == "REG_DWORD").then_some(())?;
        u32::from_str_radix(parts.next()?.trim_start_matches("0x"), 16).ok()
    })
}

pub fn serial_access() -> SerialAccess {
    SerialAccess::NotApplicable
}

pub fn install_hint(_os: Os, tool: &str) -> Option<InstallHint> {
    let hint = |command, alternative| Some(InstallHint::new(command, alternative));
    match tool {
        "git" => hint("winget install --id Git.Git", None),
        "cmake" => hint("winget install --id Kitware.CMake", None),
        "ninja" => hint("winget install --id Ninja-build.Ninja", None),
        "dtc" => hint("choco install dtc-msys2", None),
        _ => None,
    }
}

/// The runner reads the install path from the registry (`HKCU\Software\SEGGER\J-Link`), then
/// falls back to `JLink.exe` on PATH.
pub fn jlink_lookup() -> Vec<super::ToolCandidate> {
    use super::ToolCandidate::{File, OnPath};
    let mut candidates: Vec<_> = registry_value(r"HKCU\Software\SEGGER\J-Link", "InstallPath")
        .map(|dir| File(PathBuf::from(dir).join("JLink.exe")))
        .into_iter()
        .collect();
    candidates.push(OnPath("JLink"));
    candidates
}

/// From Zephyr v4.3: `rfp-cli.exe` next to the program that opens `.rpj` files
/// (`HKLM\SOFTWARE\Classes\rpjfile\shell\Open\command`), without checking it exists, or PATH
/// when that key is missing. Before v4.3: PATH only.
pub fn rfp_lookup(registry: bool) -> Vec<super::ToolCandidate> {
    use super::ToolCandidate::{File, OnPath};
    let program = registry
        .then(|| registry_default(r"HKLM\SOFTWARE\Classes\rpjfile\shell\Open\command"))
        .flatten();
    match program.as_deref().and_then(super::quoted_program) {
        Some(program) => {
            let dir = Path::new(program).parent().unwrap_or(Path::new(""));
            vec![File(dir.join("rfp-cli.exe"))]
        }
        None => vec![OnPath("rfp-cli")],
    }
}

/// PATH, then `%PROGRAMFILES(X86)%`, then `%PROGRAMW6432%`.
pub fn stm32cubeprogrammer_lookup() -> Vec<super::ToolCandidate> {
    use super::ToolCandidate::{File, OnPath};
    let cli =
        Path::new(r"STMicroelectronics\STM32Cube\STM32CubeProgrammer\bin\STM32_Programmer_CLI.exe");
    let mut candidates = vec![OnPath("STM32_Programmer_CLI")];
    for var in ["PROGRAMFILES(X86)", "PROGRAMW6432"] {
        if let Some(dir) = std::env::var_os(var) {
            candidates.push(File(PathBuf::from(dir).join(cli)));
        }
    }
    candidates
}

/// A `REG_SZ` value read with `reg query`, which every Windows has.
fn registry_value(key: &str, name: &str) -> Option<String> {
    let output = std::process::Command::new("reg")
        .args(["query", key, "/v", name])
        .output()
        .ok()?;
    parse_reg_query(&String::from_utf8_lossy(&output.stdout), name)
}

/// The default value of a key (`reg query <key> /ve`). Its name is localized (`(Default)`,
/// `(既定)`), so the line is found by its type.
fn registry_default(key: &str) -> Option<String> {
    let output = std::process::Command::new("reg")
        .args(["query", key, "/ve"])
        .output()
        .ok()?;
    parse_reg_default(&String::from_utf8_lossy(&output.stdout))
}

fn parse_reg_default(out: &str) -> Option<String> {
    out.lines().find_map(|line| {
        let (_, value) = line.split_once("    REG_SZ    ")?;
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_string())
    })
}

fn parse_reg_query(out: &str, name: &str) -> Option<String> {
    out.lines().find_map(|line| {
        let rest = line.trim().strip_prefix(name)?.trim_start();
        let value = rest.strip_prefix("REG_SZ")?.trim();
        (!value.is_empty()).then(|| value.to_string())
    })
}

#[cfg(test)]
pub fn make_executable(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
pub fn symlink_dir(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_dir(target, link)
}

/// No clone: NTFS has none (ReFS block cloning is left out), so trees are hard-linked.
pub fn clone_tree(_src: &Path, _dst: &Path) -> bool {
    false
}

pub fn copy_symlink(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::windows::fs::{FileTypeExt, symlink_dir, symlink_file};
    let target = std::fs::read_link(src)?;
    if std::fs::symlink_metadata(src)?.file_type().is_symlink_dir() {
        symlink_dir(target, dst)
    } else {
        symlink_file(target, dst)
    }
}

#[cfg(test)]
pub fn symlink_file(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}

#[cfg(test)]
pub fn file_identity(_path: &Path) -> Option<(u64, u64)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_reg_query_output() {
        let out = "\r\nHKEY_CURRENT_USER\\Software\\SEGGER\\J-Link\r\n    InstallPath    REG_SZ    C:\\Program Files\\SEGGER\\JLink_V794\r\n\r\n";
        assert_eq!(
            parse_reg_query(out, "InstallPath").as_deref(),
            Some(r"C:\Program Files\SEGGER\JLink_V794")
        );
        assert_eq!(parse_reg_query("", "InstallPath"), None);
    }

    #[test]
    fn parses_reg_query_default_values() {
        let out = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\rpjfile\\shell\\Open\\command\r\n    (既定)    REG_SZ    \"C:\\Program Files (x86)\\Renesas Electronics\\Programming Tools\\Renesas Flash Programmer V3.20\\RFPV3.exe\" \"%1\"\r\n\r\n";
        assert_eq!(
            parse_reg_default(out).as_deref(),
            Some(
                r#""C:\Program Files (x86)\Renesas Electronics\Programming Tools\Renesas Flash Programmer V3.20\RFPV3.exe" "%1""#
            )
        );
        assert_eq!(parse_reg_default(""), None);
    }

    #[test]
    fn env_keys_are_case_insensitive() {
        assert!(env_key_eq(OsStr::new("Path"), OsStr::new("PATH")));
    }

    #[test]
    fn extracts_7z() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let gcc = src.join("tc").join("bin").join("tc-gcc.exe");
        std::fs::create_dir_all(gcc.parent().unwrap()).unwrap();
        std::fs::write(&gcc, b"hello").unwrap();
        let archive = tmp.path().join("t.7z");
        sevenz_rust2::compress_to_path(&src, &archive).unwrap();

        let dest = tmp.path().join("out");
        extract_sdk_archive(&archive, &dest).unwrap();
        assert_eq!(
            std::fs::read(dest.join("tc").join("bin").join("tc-gcc.exe")).unwrap(),
            b"hello"
        );
    }

    #[test]
    fn parses_reg_query_dword() {
        let out = "\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\FileSystem\r\n    LongPathsEnabled    REG_DWORD    0x1\r\n\r\n";
        assert_eq!(parse_reg_dword(out), Some(1));
        assert_eq!(parse_reg_dword("ERROR: not found"), None);
    }

    #[test]
    fn cmake_paths_use_forward_slashes() {
        assert_eq!(
            to_cmake_path(Path::new(r"C:\Users\me\.zem")),
            "C:/Users/me/.zem"
        );
    }
}
