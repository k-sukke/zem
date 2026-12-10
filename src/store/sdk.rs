//! Minimal Zephyr SDK plus only the toolchains a project needs, downloaded straight from the
//! sdk-ng release assets. `west sdk install` is not used: it relies on the rate-limited GitHub
//! API and always runs `setup.sh`, which registers the SDK in `~/.cmake/packages`.
//!
//! Nothing here is per SDK release. A toolchain's asset is the one the release's `sha256.sum`
//! lists for the host and toolchain (`toolchain_<host>_<tc>` up to 0.17, `toolchain_gnu_<host>_<tc>`
//! from 1.0), and it is unpacked where the SDK's own cmake looks for toolchains (`TOOLCHAIN_HOME`:
//! the SDK's top directory up to 0.17, `gnu/` from 1.0).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::config::SdkVersion;
use crate::error::{Result, ZemError};
use crate::fsutil;
use crate::home::ZemHome;
use crate::platform;
use crate::store::download;
use crate::store::{StagedDir, lock};

pub const RELEASE_BASE: &str = "https://github.com/zephyrproject-rtos/sdk-ng/releases/download";
pub const SDK_VERSION_FILE: &str = "SDK_VERSION";

/// `[sdk].version`, or the `SDK_VERSION` file of the Zephyr checkout for `auto`.
pub fn resolve_version(cfg: &SdkVersion, zephyr_base: &Path) -> Result<String> {
    match cfg {
        SdkVersion::Exact(v) => Ok(v.clone()),
        SdkVersion::Auto => {
            let path = zephyr_base.join(SDK_VERSION_FILE);
            let text = fs::read_to_string(&path).map_err(ZemError::io(&path))?;
            Ok(text.trim().trim_start_matches('v').to_string())
        }
    }
}

/// Where the SDK keeps its GNU toolchains: `TOOLCHAIN_HOME` of the SDK's GNU cmake, picked as
/// Zephyr's `cmake/toolchain/zephyr/generic.cmake` picks it (`cmake/zephyr/gnu/generic.cmake`,
/// else `cmake/zephyr/generic.cmake`). `None` until the minimal SDK is installed.
pub fn toolchain_home(sdk_dir: &Path) -> Option<PathBuf> {
    let cmake = sdk_dir.join("cmake").join("zephyr");
    let generic = [
        cmake.join("gnu").join("generic.cmake"),
        cmake.join("generic.cmake"),
    ]
    .into_iter()
    .find(|p| p.is_file())?;
    let text = fs::read_to_string(generic).ok()?;
    let relative = parse_toolchain_home(&text)?;
    Some(
        relative
            .split('/')
            .filter(|c| !c.is_empty())
            .fold(sdk_dir.to_path_buf(), |dir, c| dir.join(c)),
    )
}

/// `set(TOOLCHAIN_HOME ${ZEPHYR_SDK_INSTALL_DIR}/gnu)` → `/gnu`; `""` for the SDK's top directory.
fn parse_toolchain_home(cmake: &str) -> Option<&str> {
    cmake.lines().find_map(|line| {
        let args = line.trim().strip_prefix("set(")?.strip_suffix(')')?;
        let value = args.trim().strip_prefix("TOOLCHAIN_HOME")?.trim();
        value.strip_prefix("${ZEPHYR_SDK_INSTALL_DIR}")
    })
}

/// The toolchain's gcc. Before the minimal SDK is installed (nothing says where toolchains go
/// yet), a path under the SDK's top directory, which does not exist either.
pub fn toolchain_gcc(sdk_dir: &Path, toolchain: &str) -> PathBuf {
    toolchain_home(sdk_dir)
        .unwrap_or_else(|| sdk_dir.to_path_buf())
        .join(toolchain)
        .join("bin")
        .join(platform::exe_name(&format!("{toolchain}-gcc")))
}

pub fn minimal_installed(sdk_dir: &Path) -> bool {
    sdk_dir.join("sdk_version").is_file()
        && sdk_dir
            .join("cmake")
            .join("Zephyr-sdkConfig.cmake")
            .is_file()
}

pub fn missing_toolchains<'a, S: AsRef<str>>(sdk_dir: &Path, toolchains: &'a [S]) -> Vec<&'a str> {
    toolchains
        .iter()
        .map(AsRef::as_ref)
        .filter(|tc| !toolchain_gcc(sdk_dir, tc).is_file())
        .collect()
}

pub fn minimal_asset(version: &str, host: &str) -> String {
    format!(
        "zephyr-sdk-{version}_{host}_minimal{}",
        platform::sdk_archive_ext()
    )
}

/// The release asset of a GNU toolchain for the host, among the names in its `sha256.sum`:
/// `toolchain_[<kind>_]<host>_<toolchain><ext>`. More than one match is an error rather than a
/// guess.
pub fn toolchain_asset<'a>(
    assets: impl IntoIterator<Item = &'a str>,
    host: &str,
    toolchain: &str,
) -> std::result::Result<&'a str, Vec<&'a str>> {
    let suffix = format!("{host}_{toolchain}{}", platform::sdk_archive_ext());
    let found: Vec<&str> = assets
        .into_iter()
        .filter(|name| {
            name.strip_prefix("toolchain_")
                .and_then(|rest| rest.strip_suffix(suffix.as_str()))
                // `kind_` (one word such as `gnu_`) or nothing between the prefix and host.
                .is_some_and(|kind| match kind.strip_suffix('_') {
                    Some(word) => !word.is_empty() && !word.contains('_'),
                    None => kind.is_empty(),
                })
        })
        .collect();
    match found.as_slice() {
        [one] => Ok(one),
        _ => Err(found),
    }
}

pub struct SdkStore<'a> {
    pub home: &'a ZemHome,
    pub version: &'a str,
}

pub struct SdkOutcome {
    pub dir: PathBuf,
    pub installed: Vec<String>,
}

impl SdkStore<'_> {
    pub fn dir(&self) -> PathBuf {
        self.home.sdk_install_dir(self.version)
    }

    fn downloads_dir(&self) -> PathBuf {
        self.home
            .downloads_dir()
            .join(format!("sdk-{}", self.version))
    }

    fn url(&self, asset: &str) -> String {
        format!("{RELEASE_BASE}/v{}/{asset}", self.version)
    }

    pub fn ensure<S: AsRef<str>>(&self, toolchains: &[S]) -> Result<SdkOutcome> {
        let dir = self.dir();
        let _lock = lock(self.home, &format!("sdk-{}", self.version))?;
        let missing = missing_toolchains(&dir, toolchains);
        let need_minimal = !minimal_installed(&dir);
        if missing.is_empty() && !need_minimal {
            return Ok(SdkOutcome {
                dir,
                installed: Vec::new(),
            });
        }

        let host = platform::sdk_host().ok_or_else(|| ZemError::SdkAsset {
            version: self.version.to_string(),
            asset: format!("for {}", platform::host_description()),
        })?;
        let sums = self.checksums()?;
        let sdk_root = self.home.sdk_dir();
        fsutil::create_dir_all(&sdk_root)?;
        let mut installed = Vec::new();

        if need_minimal {
            let asset = minimal_asset(self.version, host);
            let archive = self.fetch(&asset, &sums)?;
            let top = format!("{}{}", crate::home::SDK_DIR_PREFIX, self.version);
            let staged = extract_staged(&archive, &sdk_root, &top)?;
            // A partial SDK dir can only hold toolchains installed by an earlier run; keep them.
            if dir.is_dir() {
                for entry in fs::read_dir(staged.path().join(&top)).map_err(ZemError::io(&dir))? {
                    let entry = entry.map_err(ZemError::io(&dir))?;
                    let dest = dir.join(entry.file_name());
                    if !dest.exists() {
                        fs::rename(entry.path(), &dest).map_err(ZemError::io(&dest))?;
                    }
                }
            } else {
                fs::rename(staged.path().join(&top), &dir).map_err(ZemError::io(&dir))?;
            }
            let _ = fs::remove_file(&archive);
            installed.push("minimal".to_string());
        }

        let toolchains_dir = if missing.is_empty() {
            dir.clone()
        } else {
            let home = toolchain_home(&dir).ok_or_else(|| ZemError::SdkAsset {
                version: self.version.to_string(),
                asset: "a toolchain directory (no `TOOLCHAIN_HOME` in its cmake/zephyr)"
                    .to_string(),
            })?;
            fsutil::create_dir_all(&home)?;
            home
        };
        for toolchain in missing {
            let asset = toolchain_asset(sums.keys().map(String::as_str), host, toolchain)
                .map_err(|found| ZemError::SdkAsset {
                    version: self.version.to_string(),
                    asset: if found.is_empty() {
                        format!("for the `{toolchain}` toolchain on {host}")
                    } else {
                        format!(
                            "that is the only `{toolchain}` toolchain on {host} (several: {})",
                            found.join(", ")
                        )
                    },
                })?
                .to_string();
            let archive = self.fetch(&asset, &sums)?;
            let staged = extract_staged(&archive, &toolchains_dir, toolchain)?;
            let dest = toolchains_dir.join(toolchain);
            fsutil::remove_dir_all_if_exists(&dest)?;
            fs::rename(staged.path().join(toolchain), &dest).map_err(ZemError::io(&dest))?;
            let _ = fs::remove_file(&archive);
            installed.push(toolchain.to_string());
        }

        Ok(SdkOutcome { dir, installed })
    }

    fn checksums(&self) -> Result<BTreeMap<String, String>> {
        let path = self.downloads_dir().join("sha256.sum");
        if !path.is_file() {
            let body = download::get_text(&self.url("sha256.sum"))?;
            fsutil::atomic_write(&path, body.as_bytes())?;
        }
        let text = fs::read_to_string(&path).map_err(ZemError::io(&path))?;
        Ok(download::parse_sha256_sum(&text))
    }

    /// Download `asset` into the cache unless a verified copy is already there.
    fn fetch(&self, asset: &str, sums: &BTreeMap<String, String>) -> Result<PathBuf> {
        let expected = sums.get(asset).ok_or_else(|| ZemError::SdkAsset {
            version: self.version.to_string(),
            asset: asset.to_string(),
        })?;
        let path = self.downloads_dir().join(asset);
        download::fetch_verified(&self.url(asset), expected, &path)?;
        Ok(path)
    }
}

/// Extract into a staging directory next to the destination (same filesystem, so the final
/// rename is atomic) and check that the archive contains `top/`.
fn extract_staged(archive: &Path, parent: &Path, top: &str) -> Result<StagedDir> {
    let staged = StagedDir::new_in(parent)?;
    platform::extract_sdk_archive(archive, staged.path()).map_err(ZemError::io(archive))?;
    if !staged.path().join(top).is_dir() {
        return Err(ZemError::InvalidArchive {
            path: archive.to_path_buf(),
            message: format!("it does not contain `{top}/`"),
        });
    }
    Ok(staged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_names_follow_sdk_ng() {
        let ext = platform::sdk_archive_ext();
        assert_eq!(
            minimal_asset("0.17.2", "linux-x86_64"),
            format!("zephyr-sdk-0.17.2_linux-x86_64_minimal{ext}")
        );
    }

    #[test]
    fn finds_toolchain_assets_in_the_release() {
        let ext = platform::sdk_archive_ext();
        // Trimmed sha256.sum names of v0.17.2 and v1.0.1.
        let v0_17 = [
            format!("toolchain_macos-aarch64_arm-zephyr-eabi{ext}"),
            format!("toolchain_linux-x86_64_arm-zephyr-eabi{ext}"),
            format!("toolchain_macos-aarch64_xtensa-espressif_esp32_zephyr-elf{ext}"),
            format!("zephyr-sdk-0.17.2_macos-aarch64_minimal{ext}"),
        ];
        let v1_0 = [
            format!("toolchain_gnu_macos-aarch64_arm-zephyr-eabi{ext}"),
            format!("toolchain_gnu_macos-aarch64_xtensa-espressif_esp32_zephyr-elf{ext}"),
            format!("toolchain_llvm_macos-aarch64{ext}"),
            "hosttools_macos-aarch64.tar.xz".to_string(),
        ];
        fn names(v: &[String]) -> Vec<&str> {
            v.iter().map(String::as_str).collect()
        }
        assert_eq!(
            toolchain_asset(names(&v0_17), "macos-aarch64", "arm-zephyr-eabi"),
            Ok(v0_17[0].as_str())
        );
        assert_eq!(
            toolchain_asset(names(&v1_0), "macos-aarch64", "arm-zephyr-eabi"),
            Ok(v1_0[0].as_str())
        );
        // `esp32` must not match the `...esp32_zephyr-elf` of another toolchain name.
        assert_eq!(
            toolchain_asset(
                names(&v1_0),
                "macos-aarch64",
                "xtensa-espressif_esp32_zephyr-elf"
            ),
            Ok(v1_0[1].as_str())
        );
        assert_eq!(
            toolchain_asset(names(&v1_0), "linux-x86_64", "arm-zephyr-eabi"),
            Err(vec![])
        );
        let both = [v0_17[0].clone(), v1_0[0].clone()];
        assert_eq!(
            toolchain_asset(names(&both), "macos-aarch64", "arm-zephyr-eabi")
                .unwrap_err()
                .len(),
            2
        );
    }

    #[test]
    fn toolchain_home_follows_the_sdks_cmake() {
        let tmp = tempfile::tempdir().unwrap();
        let sdk = tmp.path();
        assert_eq!(toolchain_home(sdk), None);
        // SDK 0.17: cmake/zephyr/generic.cmake, toolchains at the top.
        let cmake = sdk.join("cmake/zephyr");
        fs::create_dir_all(cmake.join("gnu")).unwrap();
        fs::write(
            cmake.join("generic.cmake"),
            "# SPDX\n\nset(TOOLCHAIN_HOME ${ZEPHYR_SDK_INSTALL_DIR})\n",
        )
        .unwrap();
        assert_eq!(toolchain_home(sdk).as_deref(), Some(sdk));
        // SDK 1.0: cmake/zephyr/gnu/generic.cmake wins, toolchains under gnu/.
        fs::write(
            cmake.join("gnu/generic.cmake"),
            "set(TOOLCHAIN_HOME ${ZEPHYR_SDK_INSTALL_DIR}/gnu)\nset(COMPILER gcc)\n",
        )
        .unwrap();
        assert_eq!(toolchain_home(sdk), Some(sdk.join("gnu")));
        assert_eq!(
            toolchain_gcc(sdk, "arm-zephyr-eabi"),
            sdk.join("gnu/arm-zephyr-eabi/bin")
                .join(platform::exe_name("arm-zephyr-eabi-gcc"))
        );
    }

    #[test]
    fn version_from_config_or_zephyr() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join(SDK_VERSION_FILE), "0.17.2\n").unwrap();
        assert_eq!(
            resolve_version(&SdkVersion::Auto, tmp.path()).unwrap(),
            "0.17.2"
        );
        assert_eq!(
            resolve_version(&SdkVersion::from("v0.17.4".to_string()), tmp.path()).unwrap(),
            "0.17.4"
        );
    }

    #[test]
    fn detects_missing_toolchains() {
        let tmp = tempfile::tempdir().unwrap();
        let gcc = toolchain_gcc(tmp.path(), "riscv64-zephyr-elf");
        fs::create_dir_all(gcc.parent().unwrap()).unwrap();
        fs::write(&gcc, "").unwrap();
        assert_eq!(
            missing_toolchains(
                tmp.path(),
                &["riscv64-zephyr-elf", "xtensa-espressif_esp32_zephyr-elf"]
            ),
            ["xtensa-espressif_esp32_zephyr-elf"]
        );
    }
}
