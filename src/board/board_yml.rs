//! Resolve a board from the Zephyr tree and the project's board roots (HWMv2 `board.yml`,
//! `soc.yml` and twister metadata), once a workspace exists. This is the only place zem
//! learns a board's SoC, architecture and toolchain.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::resolve::build;
use super::{Arch, BoardError, BoardId, ResolvedTarget};
use crate::vendor;

#[derive(Debug, Deserialize)]
struct BoardFile {
    board: Option<BoardEntry>,
    #[serde(default)]
    boards: Vec<BoardEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BoardEntry {
    pub name: String,
    /// Directory of the board.yml, which also holds the board's twister metadata.
    #[serde(skip)]
    pub dir: PathBuf,
    #[serde(default)]
    pub socs: Vec<BoardSoc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BoardSoc {
    pub name: String,
    #[serde(default)]
    pub variants: Vec<Variant>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Variant {
    pub name: String,
    pub cpucluster: Option<String>,
}

/// HWMv2 `soc.yml`. SoCs may be listed under `family → series`, directly under a family,
/// under a top-level series, or at the top level (e.g. `soc/native/inf_clock/soc.yml`).
#[derive(Debug, Deserialize)]
struct SocFile {
    #[serde(default)]
    family: Vec<Family>,
    #[serde(default)]
    series: Vec<Series>,
    #[serde(default)]
    socs: Vec<SocEntry>,
}

impl SocFile {
    fn into_socs(self) -> impl Iterator<Item = SocEntry> {
        self.family
            .into_iter()
            .flat_map(|f| {
                f.series
                    .into_iter()
                    .chain(std::iter::once(Series { socs: f.socs }))
            })
            .chain(self.series)
            .chain(std::iter::once(Series { socs: self.socs }))
            .flat_map(|s| s.socs)
    }
}

#[derive(Debug, Deserialize)]
struct Family {
    #[serde(default)]
    series: Vec<Series>,
    #[serde(default)]
    socs: Vec<SocEntry>,
}

#[derive(Debug, Deserialize)]
struct Series {
    #[serde(default)]
    socs: Vec<SocEntry>,
}

#[derive(Debug, Clone, Deserialize)]
struct SocEntry {
    name: String,
    #[serde(default)]
    cpuclusters: Vec<Named>,
}

#[derive(Debug, Clone, Deserialize)]
struct Named {
    name: String,
}

/// Every board root to search, in Zephyr's order: the project's roots, then `zephyr_base`.
/// A root is a directory holding `boards/` (what `BOARD_ROOT` takes).
fn search_roots(board_roots: &[PathBuf], zephyr_base: &Path) -> Vec<PathBuf> {
    board_roots
        .iter()
        .cloned()
        .chain(std::iter::once(zephyr_base.to_path_buf()))
        .collect()
}

/// Whether `root/boards` defines a board, which makes `root` a board root.
pub fn defines_boards(root: &Path) -> bool {
    !files_named(&root.join("boards"), "board.yml").is_empty()
}

/// Check and deduplicate the project's board roots. Each must hold `boards/`, as Zephyr
/// expects of a `BOARD_ROOT`. Roots are compared as resolved directories (`.` and `./.` are
/// one root, and Zephyr itself is searched anyway), keeping the first spelling of each.
pub fn unique_roots<T>(
    roots: impl IntoIterator<Item = (T, PathBuf)>,
    zephyr_base: &Path,
) -> Result<Vec<(T, PathBuf)>, BoardError> {
    let identity = |p: &Path| crate::platform::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let mut seen = vec![identity(zephyr_base)];
    let mut unique = Vec::new();
    for (key, root) in roots {
        if !root.join("boards").is_dir() {
            return Err(BoardError::NoBoardsDir {
                root: root.display().to_string(),
            });
        }
        let id = identity(&root);
        if !seen.contains(&id) {
            seen.push(id);
            unique.push((key, root));
        }
    }
    Ok(unique)
}

/// Every board entry of `board.yml` files under `<root>/boards` of the roots, in order.
/// `filter` is a cheap pre-filter on the file's text.
fn read_boards(roots: &[PathBuf], filter: impl Fn(&str) -> bool) -> Vec<BoardEntry> {
    roots
        .iter()
        .flat_map(|root| files_named(&root.join("boards"), "board.yml"))
        .filter_map(|path| fs::read_to_string(&path).ok().map(|text| (path, text)))
        .filter(|(_, text)| filter(text))
        .filter_map(|(path, text)| {
            let file = serde_yaml_ng::from_str::<BoardFile>(&text).ok()?;
            let dir = path.parent()?.to_path_buf();
            Some(
                file.board
                    .into_iter()
                    .chain(file.boards)
                    .map(move |b| BoardEntry {
                        dir: dir.clone(),
                        ..b
                    }),
            )
        })
        .flatten()
        .collect()
}

/// The one board named `name` among `boards`. Zephyr refuses a board that more than one
/// board.yml defines, so this does too.
fn unique_board<'a>(
    mut found: impl Iterator<Item = &'a BoardEntry>,
    name: &str,
) -> Result<Option<BoardEntry>, BoardError> {
    let Some(first) = found.next() else {
        return Ok(None);
    };
    if let Some(second) = found.next() {
        return Err(BoardError::DefinedTwice {
            board: name.to_string(),
            first: first.dir.display().to_string(),
            second: second.dir.display().to_string(),
        });
    }
    Ok(Some(first.clone()))
}

/// The board named `name` under `<root>/boards` of any root.
pub fn find_board(roots: &[PathBuf], name: &str) -> Result<Option<BoardEntry>, BoardError> {
    // Only a cheap pre-filter: names may be quoted, so the parsed name decides.
    let boards = read_boards(roots, |text| text.contains(name));
    unique_board(boards.iter().filter(|b| b.name == name), name)
}

/// Twister metadata next to a board.yml (`<board_target>.yaml`).
#[derive(Debug, Deserialize)]
struct TwisterBoard {
    identifier: String,
    arch: String,
}

/// A target without its board revision: `rsk_rx130@512kb/r5f51308axfp` → `rsk_rx130/r5f51308axfp`.
/// Revisions of one board share its SoC, so they share its architecture.
fn without_revision(target: &str) -> String {
    match target.split_once('@') {
        Some((board, rest)) => match rest.find('/') {
            Some(i) => format!("{board}{}", &rest[i..]),
            None => board.to_string(),
        },
        None => target.to_string(),
    }
}

/// Architecture of a build target, from the twister metadata in the board's directory.
/// Without a CPU cluster, twister may name the target `board` or `board/soc`. Twister files
/// of boards with revisions name one revision (`rsk_rx130@512kb`), which is ignored.
fn twister_arch(board: &BoardEntry, soc: &str, target: &str) -> Option<Arch> {
    let target = without_revision(target);
    let target = target.as_str();
    let with_soc = format!("{}/{soc}", board.name);
    let names: Vec<&str> = if target == board.name || target == with_soc {
        vec![board.name.as_str(), with_soc.as_str()]
    } else {
        vec![target]
    };
    fs::read_dir(&board.dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "yaml"))
        .filter_map(|p| fs::read_to_string(p).ok())
        .filter_map(|text| serde_yaml_ng::from_str::<TwisterBoard>(&text).ok())
        .find(|t| names.contains(&without_revision(&t.identifier).as_str()))
        .and_then(|t| serde_yaml_ng::from_str::<Arch>(&t.arch).ok())
}

fn files_named(dir: &Path, file_name: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            // Like Zephyr's `rglob`, do not follow directory symlinks (they can form cycles).
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(path);
            } else if path.file_name().is_some_and(|n| n == file_name) && path.is_file() {
                found.push(path);
            }
        }
    }
    found
}

/// CPU clusters of `soc`, from whichever `soc/**/soc.yml` defines it (vendors keep it at
/// different depths, e.g. `soc/espressif/soc.yml` and `soc/st/stm32/soc.yml`).
pub fn soc_cpuclusters(zephyr_base: &Path, soc: &str) -> Vec<String> {
    find_soc(zephyr_base, soc)
        .map(|(s, _)| s.cpuclusters.into_iter().map(|c| c.name).collect())
        .unwrap_or_default()
}

/// Every SoC of the tree's `soc/**/soc.yml`, with the vendor directory holding it.
fn read_socs(zephyr_base: &Path) -> Vec<(SocEntry, String)> {
    let soc_root = zephyr_base.join("soc");
    files_named(&soc_root, "soc.yml")
        .into_iter()
        .filter_map(|path| {
            let text = fs::read_to_string(&path).ok()?;
            let file = serde_yaml_ng::from_str::<SocFile>(&text).ok()?;
            let dir = path.strip_prefix(&soc_root).ok()?.components().next()?;
            let dir = dir.as_os_str().to_string_lossy().into_owned();
            Some(file.into_socs().map(move |s| (s, dir.clone())))
        })
        .flatten()
        .collect()
}

/// The SoC's soc.yml entry and the vendor directory holding it (`soc/<dir>/...`).
fn find_soc(zephyr_base: &Path, soc: &str) -> Option<(SocEntry, String)> {
    read_socs(zephyr_base)
        .into_iter()
        .find(|(s, _)| s.name == soc)
}

/// All `west build -b` targets the board offers for `soc`.
pub fn valid_targets(board: &BoardEntry, soc: &BoardSoc, clusters: &[String]) -> Vec<String> {
    let base = format!("{}/{}", board.name, soc.name);
    let mut targets = Vec::new();
    if clusters.is_empty() {
        // The bare name only picks a SoC when the board has one.
        targets.push(if board.socs.len() == 1 {
            board.name.clone()
        } else {
            base.clone()
        });
        targets.extend(
            soc.variants
                .iter()
                .filter(|v| v.cpucluster.is_none())
                .map(|v| format!("{base}/{}", v.name)),
        );
    } else {
        for cluster in clusters {
            targets.push(format!("{base}/{cluster}"));
            targets.extend(
                soc.variants
                    .iter()
                    .filter(|v| v.cpucluster.as_deref() == Some(cluster))
                    .map(|v| format!("{base}/{cluster}/{}", v.name)),
            );
        }
    }
    targets
}

/// The CPU cluster a name without one targets: the only cluster, or the vendor profile's
/// default for the SoC. With several clusters and no default the user has to pick one.
fn default_cluster<'a>(clusters: &'a [String], profile_default: Option<&str>) -> Option<&'a str> {
    match clusters {
        [only] => Some(only),
        _ => clusters
            .iter()
            .find(|c| Some(c.as_str()) == profile_default)
            .map(String::as_str),
    }
}

/// Resolve `input` against the Zephyr tree: the board must exist, have the SoC, and name a
/// valid build target. A bare name of a single-SoC board picks that SoC, and a name without a
/// CPU cluster gets the SoC's only cluster or the vendor profile's default (`procpu`, ...).
/// The SoC must belong to a vendor profile, which supplies the toolchain and HAL modules.
pub fn resolve(
    zephyr_base: &Path,
    board_roots: &[PathBuf],
    input: &str,
    zephyr_version: &str,
) -> Result<ResolvedTarget, BoardError> {
    // Reads only the board.yml files that may define the board.
    let name = BoardId::parse(input)?.name;
    let roots = search_roots(board_roots, zephyr_base);
    let catalog = Catalog {
        boards: read_boards(&roots, |text| text.contains(name.as_str())),
        socs: read_socs(zephyr_base),
        projects: manifest_projects(zephyr_base),
    };
    catalog.resolve(input, zephyr_version)
}

/// The boards and SoCs of a tree (and the project's board roots), read once, for resolving
/// many boards (`zem board list`).
#[derive(Debug, Clone)]
pub struct Catalog {
    boards: Vec<BoardEntry>,
    socs: Vec<(SocEntry, String)>,
    /// Project names of Zephyr's own west.yml.
    projects: Vec<String>,
}

impl Catalog {
    pub fn load(zephyr_base: &Path, board_roots: &[PathBuf]) -> Self {
        Catalog {
            boards: read_boards(&search_roots(board_roots, zephyr_base), |_| true),
            socs: read_socs(zephyr_base),
            projects: manifest_projects(zephyr_base),
        }
    }

    pub fn boards(&self) -> &[BoardEntry] {
        &self.boards
    }

    fn soc(&self, name: &str) -> Option<(SocEntry, String)> {
        self.socs.iter().find(|(s, _)| s.name == name).cloned()
    }

    fn clusters(&self, soc: &str) -> Vec<String> {
        self.soc(soc)
            .map(|(s, _)| s.cpuclusters.into_iter().map(|c| c.name).collect())
            .unwrap_or_default()
    }

    /// See [`resolve`].
    pub fn resolve(&self, input: &str, zephyr_version: &str) -> Result<ResolvedTarget, BoardError> {
        let id = BoardId::parse(input)?;
        let board = unique_board(self.boards.iter().filter(|b| b.name == id.name), &id.name)?
            .ok_or_else(|| BoardError::NotInZephyr {
                board: id.name.clone(),
                version: zephyr_version.to_string(),
            })?;
        let soc = match id.soc() {
            Some(name) => board.socs.iter().find(|s| s.name == name).ok_or_else(|| {
                BoardError::SocNotOnBoard {
                    board: board.name.clone(),
                    soc: name.to_string(),
                    available: board
                        .socs
                        .iter()
                        .map(|s| s.name.clone())
                        .collect::<Vec<_>>()
                        .join(", "),
                }
            })?,
            None => match board.socs.as_slice() {
                [only] => only,
                socs => {
                    return Err(BoardError::InvalidTarget {
                        board: input.trim().to_string(),
                        valid: socs
                            .iter()
                            .flat_map(|s| valid_targets(&board, s, &self.clusters(&s.name)))
                            .collect::<Vec<_>>()
                            .join(", "),
                    });
                }
            },
        };
        // The vendor is whoever owns the soc/<dir>/ that defines the SoC; the profile's SoC
        // table only adds exceptions.
        let (soc_entry, soc_dir) = self.soc(&soc.name).ok_or_else(|| BoardError::NotInZephyr {
            board: format!("{}/{}", board.name, soc.name),
            version: zephyr_version.to_string(),
        })?;
        let vendor = vendor::by_soc_dir(&soc_dir).ok_or_else(|| BoardError::UnsupportedSoc {
            board: input.trim().to_string(),
            soc: soc.name.clone(),
            soc_dir: soc_dir.clone(),
            supported: vendor::supported(),
        })?;
        let info = vendor.soc(&soc.name);
        let clusters: Vec<String> = soc_entry.cpuclusters.into_iter().map(|c| c.name).collect();
        let valid = valid_targets(&board, soc, &clusters);

        let is_valid = |id: &BoardId| {
            let mut requested = id.clone();
            requested.revision = None;
            let requested = requested.to_string();
            valid.contains(&requested)
                || (clusters.is_empty() && requested == format!("{}/{}", board.name, soc.name))
        };
        let target = if is_valid(&id) {
            id.clone()
        } else if let Some(cluster) =
            default_cluster(&clusters, info.and_then(|i| i.default_cpucluster))
                .filter(|_| id.qualifiers.len() <= 1)
        {
            id.with_qualifiers(&format!("{}/{cluster}", soc.name))
        } else {
            return Err(BoardError::InvalidTarget {
                board: input.trim().to_string(),
                valid: valid.join(", "),
            });
        };

        let mut plain = target.clone();
        plain.revision = None;
        let found_arch =
            twister_arch(&board, &soc.name, &plain.to_string()).or(info.map(|i| i.arch));
        let arch = found_arch.ok_or_else(|| BoardError::UnknownArch {
            board: target.to_string(),
        })?;
        let mut resolved = build(
            &target,
            board.dir,
            vendor,
            &soc.name,
            arch,
            info.and_then(|i| i.toolchain),
        )?;
        resolved.hal_modules.extend(
            arch.modules()
                .iter()
                .filter(|m| self.projects.iter().any(|a| a == *m))
                .map(|m| m.to_string()),
        );
        Ok(resolved)
    }
}

#[derive(Debug, Deserialize)]
struct WestYml {
    manifest: WestManifestSection,
}

#[derive(Debug, Deserialize)]
struct WestManifestSection {
    #[serde(default)]
    projects: Vec<Named>,
}

/// Project names in the Zephyr release's own west.yml.
pub fn manifest_projects(zephyr_base: &Path) -> Vec<String> {
    fs::read_to_string(zephyr_base.join("west.yml"))
        .ok()
        .and_then(|text| serde_yaml_ng::from_str::<WestYml>(&text).ok())
        .map(|w| w.manifest.projects.into_iter().map(|p| p.name).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::fixtures;

    fn board_in(base: &Path, name: &str) -> Option<BoardEntry> {
        find_board(&[base.to_path_buf()], name).unwrap()
    }

    fn check(base: &Path, board: &str) -> Result<ResolvedTarget, BoardError> {
        resolve(base, &[], board, "v4.2.0")
    }

    /// All `west build -b` targets of `board` on its first SoC, as the tree describes them.
    fn targets(base: &Path, board: &str) -> Vec<String> {
        let entry = board_in(base, board).unwrap();
        let clusters = soc_cpuclusters(base, &entry.socs[0].name);
        valid_targets(&entry, &entry.socs[0], &clusters)
    }

    #[test]
    fn accepts_valid_targets() {
        let tree = fixtures::zephyr_tree();
        check(tree.path(), "esp32s3_devkitc/esp32s3/procpu").unwrap();
        check(tree.path(), "esp32s3_devkitc/esp32s3/appcpu").unwrap();
        check(tree.path(), "esp32c3_devkitm").unwrap();
        check(tree.path(), "esp32c3_devkitm/esp32c3").unwrap();
        check(tree.path(), "xiao_esp32s3/esp32s3/procpu/sense").unwrap();
    }

    #[test]
    fn rejects_missing_cpucluster_and_unknown_boards() {
        let tree = fixtures::zephyr_tree();
        assert!(matches!(
            check(tree.path(), "esp32s3_devkitc/esp32s3/lpcore"),
            Err(BoardError::InvalidTarget { .. })
        ));
        assert!(matches!(
            check(tree.path(), "esp32h2_devkitm"),
            Err(BoardError::NotInZephyr { .. })
        ));
    }

    #[test]
    fn lists_valid_targets_with_variants() {
        let tree = fixtures::zephyr_tree();
        assert_eq!(
            targets(tree.path(), "xiao_esp32s3"),
            [
                "xiao_esp32s3/esp32s3/procpu",
                "xiao_esp32s3/esp32s3/procpu/sense",
                "xiao_esp32s3/esp32s3/appcpu"
            ]
        );
    }

    #[test]
    fn reads_boards_of_other_vendors() {
        let tree = fixtures::zephyr_tree();
        let base = tree.path();
        // Multi-core SoC with a variant on one cluster only.
        assert_eq!(
            targets(base, "nrf5340dk"),
            [
                "nrf5340dk/nrf5340/cpuapp",
                "nrf5340dk/nrf5340/cpuapp/ns",
                "nrf5340dk/nrf5340/cpunet"
            ]
        );
        // soc.yml one level deeper (soc/st/stm32/), and a board name that does not name its SoC.
        assert_eq!(targets(base, "nucleo_f401re"), ["nucleo_f401re"]);
        assert_eq!(
            board_in(base, "nucleo_f401re").unwrap().socs[0].name,
            "stm32f401xe"
        );
        assert_eq!(targets(base, "rpi_pico"), ["rpi_pico", "rpi_pico/rp2040/w"]);
        assert_eq!(
            targets(base, "max32690evkit"),
            ["max32690evkit/max32690/m4"]
        );
        assert_eq!(
            targets(base, "native_sim"),
            ["native_sim", "native_sim/native/64"]
        );
    }

    #[test]
    fn reads_socs_in_every_soc_yml_layout() {
        let tree = fixtures::zephyr_tree();
        let base = tree.path();
        // family → series, family → socs, top-level series, top-level socs.
        assert_eq!(soc_cpuclusters(base, "nrf5340"), ["cpuapp", "cpunet"]);
        assert_eq!(soc_cpuclusters(base, "max32690"), ["m4"]);
        for soc in ["native", "xenvm", "rts5912"] {
            assert!(find_soc(base, soc).is_some(), "{soc}");
        }
        assert!(find_soc(base, "missing_soc").is_none());
    }

    #[test]
    fn reads_multi_board_files() {
        let tree = fixtures::zephyr_tree();
        let base = tree.path();
        assert!(board_in(base, "some_other_board").is_some());
        assert!(board_in(base, "missing_board").is_none());
    }

    #[test]
    fn expands_names_without_a_cpucluster() {
        let tree = fixtures::zephyr_tree();
        for input in ["esp32s3_devkitc", "esp32s3_devkitc/esp32s3"] {
            let t = check(tree.path(), input).unwrap();
            assert_eq!(t.board, "esp32s3_devkitc/esp32s3/procpu");
        }
        let t = check(tree.path(), "esp32c3_devkitm").unwrap();
        assert_eq!(t.board, "esp32c3_devkitm");
    }

    #[test]
    fn resolves_boards_missing_from_the_vendor_tables() {
        let tree = fixtures::zephyr_tree();
        // Not a known board and its name does not start with a SoC name.
        let t = check(tree.path(), "m5stack_atoms3").unwrap();
        assert_eq!(t.board, "m5stack_atoms3/esp32s3/procpu");
        assert_eq!(t.vendor.id, "espressif");
        assert_eq!(t.soc.as_str(), "esp32s3");
        assert_eq!(t.toolchains, ["xtensa-espressif_esp32s3_zephyr-elf"]);
        assert_eq!(t.hal_modules, ["hal_espressif"]);
    }

    #[test]
    fn rejects_socs_without_a_vendor_profile() {
        let tree = fixtures::zephyr_tree();
        for board in ["nucleo_f401re", "nrf5340dk"] {
            assert!(
                matches!(
                    check(tree.path(), board),
                    Err(BoardError::UnsupportedSoc { .. })
                ),
                "{board}"
            );
        }
    }

    #[test]
    fn default_cluster_needs_a_single_cluster_or_a_profile_default() {
        let clusters = |names: &[&str]| names.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(default_cluster(&clusters(&["m4"]), None), Some("m4"));
        assert_eq!(
            default_cluster(&clusters(&["procpu", "appcpu"]), Some("procpu")),
            Some("procpu")
        );
        // The soc.yml order does not decide: mimx8ml8 lists its DSP first.
        assert_eq!(
            default_cluster(&clusters(&["adsp", "a53", "m7"]), None),
            None
        );
        assert_eq!(default_cluster(&clusters(&["a", "b"]), Some("c")), None);
        assert_eq!(default_cluster(&[], Some("procpu")), None);
    }

    #[test]
    fn profile_defaults_exist_in_the_tree() {
        let tree = fixtures::zephyr_tree();
        // Every default must be one of the SoC's clusters (the fixture mirrors v4.2.0).
        for soc in crate::vendor::VENDORS.iter().flat_map(|v| v.socs) {
            if let Some(cluster) = soc.default_cpucluster {
                let clusters = soc_cpuclusters(tree.path(), soc.name);
                assert!(
                    clusters.iter().any(|c| c == cluster),
                    "{}: {clusters:?}",
                    soc.name
                );
            }
        }
    }

    #[test]
    fn resolves_unlisted_socs_of_a_supported_vendor() {
        let tree = fixtures::zephyr_tree();
        // esp32c5 is not in the espressif profile: vendor from soc/espressif, arch from
        // twister, toolchain from the architecture.
        let t = check(tree.path(), "esp32c5_devkitc/esp32c5/hpcore").unwrap();
        assert_eq!(t.vendor.id, "espressif");
        assert_eq!(t.arch, Arch::Riscv);
        assert_eq!(t.toolchains, ["riscv64-zephyr-elf"]);
        // Two clusters and no profile default: the user has to pick one.
        assert!(matches!(
            check(tree.path(), "esp32c5_devkitc"),
            Err(BoardError::InvalidTarget { .. })
        ));
    }

    #[test]
    fn needs_an_arch_from_twister_or_the_tables() {
        let tree = fixtures::zephyr_tree();
        assert!(matches!(
            check(tree.path(), "esp32c5_devkitc/esp32c5/lpcore"),
            Err(BoardError::UnknownArch { .. })
        ));
    }

    #[test]
    fn reads_twister_arch_with_or_without_the_soc() {
        let tree = fixtures::zephyr_tree();
        let arch = |board: &str, soc: &str, target: &str| {
            twister_arch(&board_in(tree.path(), board).unwrap(), soc, target)
        };
        assert_eq!(
            arch("esp32c3_devkitm", "esp32c3", "esp32c3_devkitm"),
            Some(Arch::Riscv)
        );
        assert_eq!(
            arch("esp32c3_devkitm", "esp32c3", "esp32c3_devkitm/esp32c3"),
            Some(Arch::Riscv)
        );
        assert_eq!(
            arch(
                "esp32s3_devkitc",
                "esp32s3",
                "esp32s3_devkitc/esp32s3/procpu"
            ),
            Some(Arch::Xtensa)
        );
        assert_eq!(
            arch(
                "esp32s3_devkitc",
                "esp32s3",
                "esp32s3_devkitc/esp32s3/appcpu"
            ),
            None
        );
    }

    #[test]
    fn names_the_soc_dir_of_unsupported_vendors() {
        let tree = fixtures::zephyr_tree();
        match check(tree.path(), "nucleo_f401re") {
            Err(BoardError::UnsupportedSoc { soc_dir, .. }) => assert_eq!(soc_dir, "st"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn multi_soc_boards_list_qualified_targets() {
        let tree = fixtures::zephyr_tree();
        let base = tree.path();
        match check(base, "dual_soc_board") {
            Err(BoardError::InvalidTarget { valid, .. }) => {
                assert_eq!(
                    valid,
                    "dual_soc_board/esp32c3, dual_soc_board/esp32c6/hpcore, dual_soc_board/esp32c6/lpcore"
                )
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            check(base, "dual_soc_board/esp32c3").unwrap().soc.as_str(),
            "esp32c3"
        );
    }

    fn write(root: &Path, files: &[(&str, &str)]) {
        for (path, text) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }

    /// A product board on a Zephyr SoC, defined next to the application.
    const CUSTOM_BOARD: &[(&str, &str)] = &[
        (
            "boards/acme/acme_sensor/board.yml",
            "board:\n  name: acme_sensor\n  vendor: acme\n  socs:\n  - name: esp32c3\n",
        ),
        (
            "boards/acme/acme_sensor/acme_sensor.yaml",
            "identifier: acme_sensor\nname: ACME Sensor\ntype: mcu\narch: riscv\n",
        ),
    ];

    #[test]
    fn resolves_boards_from_the_project() {
        let tree = fixtures::zephyr_tree();
        let project = tempfile::tempdir().unwrap();
        write(project.path(), CUSTOM_BOARD);
        assert!(defines_boards(project.path()));
        let roots = [project.path().to_path_buf()];

        let t = resolve(tree.path(), &roots, "acme_sensor", "v4.2.0").unwrap();
        assert_eq!(t.board, "acme_sensor");
        assert_eq!(t.soc.as_str(), "esp32c3");
        assert_eq!(t.arch, Arch::Riscv);
        assert_eq!(t.hal_modules, ["hal_espressif"]);
        assert_eq!(t.board_dir, project.path().join("boards/acme/acme_sensor"));
        // Zephyr boards still resolve, from Zephyr.
        let t = resolve(tree.path(), &roots, "esp32c3_devkitm", "v4.2.0").unwrap();
        assert!(t.board_dir.starts_with(tree.path()));
        // Without the project root the custom board is unknown.
        assert!(matches!(
            check(tree.path(), "acme_sensor"),
            Err(BoardError::NotInZephyr { .. })
        ));
    }

    #[test]
    fn project_is_a_board_root_only_with_a_board() {
        let project = tempfile::tempdir().unwrap();
        // Overlays alone (boards/<board>.overlay) do not make a board root.
        write(
            project.path(),
            &[("boards/xiao_esp32c3.overlay", "/ {};\n")],
        );
        assert!(!defines_boards(project.path()));
    }

    #[test]
    fn reads_extra_board_roots() {
        let tree = fixtures::zephyr_tree();
        let elsewhere = tempfile::tempdir().unwrap();
        let shared = elsewhere.path().join("shared");
        write(&shared, CUSTOM_BOARD);
        let roots: Vec<PathBuf> = unique_roots([((), shared.clone())], tree.path())
            .unwrap()
            .into_iter()
            .map(|(_, p)| p)
            .collect();
        assert_eq!(roots, std::slice::from_ref(&shared));
        assert!(resolve(tree.path(), &roots, "acme_sensor", "v4.2.0").is_ok());

        // A board directory instead of its root is a mistake Zephyr only warns about.
        let wrong = shared.join("boards/acme");
        assert!(matches!(
            unique_roots([((), wrong)], tree.path()),
            Err(BoardError::NoBoardsDir { .. })
        ));
    }

    #[test]
    fn rejects_boards_defined_twice() {
        let tree = fixtures::zephyr_tree();
        let project = tempfile::tempdir().unwrap();
        write(
            project.path(),
            &[(
                "boards/espressif/esp32c3_devkitm/board.yml",
                "board:\n  name: esp32c3_devkitm\n  socs:\n  - name: esp32c3\n",
            )],
        );
        let roots = [project.path().to_path_buf()];
        assert!(matches!(
            resolve(tree.path(), &roots, "esp32c3_devkitm", "v4.2.0"),
            Err(BoardError::DefinedTwice { .. })
        ));
    }

    #[test]
    fn reads_quoted_board_names() {
        let tree = fixtures::zephyr_tree();
        let project = tempfile::tempdir().unwrap();
        write(
            project.path(),
            &[(
                "boards/acme/acme_sensor/board.yml",
                "board:\n  name: \"acme_sensor\"\n  socs:\n  - name: 'esp32c3'\n",
            )],
        );
        let roots = [project.path().to_path_buf()];
        let t = resolve(tree.path(), &roots, "acme_sensor", "v4.2.0").unwrap();
        assert_eq!(t.soc.as_str(), "esp32c3");
    }

    #[test]
    fn deduplicates_roots_by_directory() {
        let tree = fixtures::zephyr_tree();
        let project = tempfile::tempdir().unwrap();
        write(project.path(), CUSTOM_BOARD);
        let p = project.path();
        let roots = unique_roots(
            [
                (".", p.to_path_buf()),
                ("./.", p.join(".")),
                ("zephyr", tree.path().to_path_buf()),
            ],
            tree.path(),
        )
        .unwrap();
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].0, ".");
    }

    #[test]
    fn survives_symlink_cycles() {
        let project = tempfile::tempdir().unwrap();
        write(project.path(), CUSTOM_BOARD);
        let boards = project.path().join("boards");
        if crate::platform::symlink_dir(&boards, &boards.join("acme/loop")).is_err() {
            return; // Windows without the symlink privilege
        }
        let found = board_in(project.path(), "acme_sensor").unwrap();
        assert_eq!(found.name, "acme_sensor");
    }

    #[test]
    fn resolves_raspberry_pi_boards() {
        let tree = fixtures::zephyr_tree();
        let t = check(tree.path(), "rpi_pico").unwrap();
        assert_eq!(t.vendor.id, "raspberrypi");
        assert_eq!((t.soc.as_str(), t.arch), ("rp2040", Arch::Arm));
        assert_eq!(t.toolchains, ["arm-zephyr-eabi"]);
        assert_eq!(t.hal_modules, ["hal_rpi_pico", "cmsis", "cmsis_6"]);
        // Espressif targets get no architecture modules.
        let t = check(tree.path(), "esp32c3_devkitm").unwrap();
        assert_eq!(t.hal_modules, ["hal_espressif"]);
    }

    #[test]
    fn resolves_renesas_ra_boards() {
        let tree = fixtures::zephyr_tree();
        let t = check(tree.path(), "fpb_ra6e2").unwrap();
        assert_eq!(t.vendor.id, "renesas");
        assert_eq!(t.board, "fpb_ra6e2");
        assert_eq!((t.soc.as_str(), t.arch), ("r7fa6e2bb3cfm", Arch::Arm));
        assert_eq!(t.toolchains, ["arm-zephyr-eabi"]);
        assert_eq!(t.hal_modules, ["hal_renesas", "cmsis", "cmsis_6"]);
    }

    #[test]
    fn twister_files_of_board_revisions_give_the_arch() {
        // Zephyr v4.2.0's rsk_rx130: the only twister file names the default revision.
        let tree = fixtures::zephyr_tree();
        let t = check(tree.path(), "rsk_rx130").unwrap();
        assert_eq!((t.vendor.id, t.arch), ("renesas", Arch::Rx));
        assert_eq!(t.toolchains, ["rx-zephyr-elf"]);
        assert_eq!(t.hal_modules, ["hal_renesas"]);
        assert_eq!(
            check(tree.path(), "rsk_rx130@128kb").unwrap().arch,
            Arch::Rx
        );
    }

    #[test]
    fn strips_board_revisions() {
        assert_eq!(without_revision("rsk_rx130@512kb"), "rsk_rx130");
        assert_eq!(
            without_revision("nrf9160dk@0.14.0/nrf52811"),
            "nrf9160dk/nrf52811"
        );
        assert_eq!(without_revision("rpi_pico/rp2040/w"), "rpi_pico/rp2040/w");
    }

    #[test]
    fn rp2350_defaults_to_the_arm_core() {
        let tree = fixtures::zephyr_tree();
        let t = check(tree.path(), "rpi_pico2").unwrap();
        assert_eq!(t.board, "rpi_pico2/rp2350a/m33");
        assert_eq!(t.toolchains, ["arm-zephyr-eabi"]);
        // The RISC-V core takes its arch from twister, not from the profile.
        let t = check(tree.path(), "rpi_pico2/rp2350a/hazard3").unwrap();
        assert_eq!(t.arch, Arch::Riscv);
        assert_eq!(t.toolchains, ["riscv64-zephyr-elf"]);
        assert_eq!(t.hal_modules, ["hal_rpi_pico"]);
    }

    #[test]
    fn arch_modules_follow_the_releases_west_yml() {
        let tree = fixtures::zephyr_tree();
        // Zephyr v4.0 has no cmsis_6.
        fs::write(
            tree.path().join("west.yml"),
            "manifest:\n  projects:\n    - name: cmsis\n    - name: hal_rpi_pico\n",
        )
        .unwrap();
        let t = check(tree.path(), "rpi_pico").unwrap();
        assert_eq!(t.hal_modules, ["hal_rpi_pico", "cmsis"]);
    }

    #[test]
    fn rejects_a_soc_the_board_does_not_have() {
        let tree = fixtures::zephyr_tree();
        match check(tree.path(), "esp32s3_devkitc/esp32/procpu") {
            Err(BoardError::SocNotOnBoard { soc, available, .. }) => {
                assert_eq!((soc.as_str(), available.as_str()), ("esp32", "esp32s3"));
            }
            other => panic!("{other:?}"),
        }
    }
}
