//! `zem west build` and the boards `[target].boards` declares. With several boards the west
//! config has no default board, so `-b` must say which; and a board that was not declared has
//! no environment (no toolchain was installed for it).

use std::path::Path;

use crate::board::BoardId;
use crate::error::{Result, ZemError};
use crate::project::ProjectState;

/// What `west build` was asked to build, from its own arguments (those after `--` are
/// CMake's).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct BuildArgs {
    /// The last `-b` / `--board` value; argparse takes the last one too.
    pub board: Option<String>,
    /// The last `-d` / `--build-dir` value.
    pub build_dir: Option<String>,
}

/// The value of `flag` in one of west's spellings: `-b X`, `-bX`, `-b=X`, `--board X`,
/// `--board=X`, and argparse's unambiguous abbreviations of the long flag (`--boa`...).
fn value_of<'a>(
    arg: &'a str,
    next: Option<&'a String>,
    short: &str,
    long: &str,
    min_long: usize,
) -> Option<Option<&'a str>> {
    if let Some(rest) = arg
        .strip_prefix(&format!("-{short}"))
        .filter(|_| !arg.starts_with("--"))
    {
        return Some(match rest {
            "" => next.map(String::as_str),
            _ => Some(rest.strip_prefix('=').unwrap_or(rest)),
        });
    }
    if let Some(rest) = arg.strip_prefix("--") {
        let (name, value) = match rest.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (rest, None),
        };
        let full = long.trim_start_matches("--");
        if name.len() + 2 >= min_long && full.starts_with(name) {
            return Some(value.or(next.map(String::as_str)));
        }
    }
    None
}

/// `args` are the arguments after the `build` command.
pub fn parse_build_args(args: &[String]) -> BuildArgs {
    let mut out = BuildArgs::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            break;
        }
        // `-nb x`: argparse takes `b` after store_true flags (`-n`, `-c`, `-f`) as an option.
        let unclustered;
        let arg = match arg.strip_prefix('-') {
            Some(rest) if !rest.starts_with('-') => {
                let tail = rest.trim_start_matches(['n', 'c', 'f']);
                if tail.len() < rest.len() && tail.starts_with(['b', 'd']) {
                    unclustered = format!("-{tail}");
                    unclustered.as_str()
                } else {
                    arg
                }
            }
            _ => arg,
        };
        let next = args.get(i + 1);
        if let Some(v) = value_of(arg, next, "b", "--board", 4) {
            out.board = v.map(str::to_string);
            if arg == "-b" || (arg.starts_with("--") && !arg.contains('=')) {
                i += 1;
            }
        } else if let Some(v) = value_of(arg, next, "d", "--build-dir", 9) {
            out.build_dir = v.map(str::to_string);
            if arg == "-d" || (arg.starts_with("--") && !arg.contains('=')) {
                i += 1;
            }
        }
        i += 1;
    }
    out
}

/// Whether `given` (a `-b` value) names one of the declared boards, in the resolved form the
/// state records. `board`, `board/soc` and `board/soc/cluster` all match a board resolved to
/// `board/soc/cluster`; the revision does not matter.
pub fn is_declared(given: &str, declared: &[&str]) -> bool {
    let Ok(given) = BoardId::parse(given) else {
        return false;
    };
    declared.iter().any(|d| {
        BoardId::parse(d).is_ok_and(|d| {
            d.name == given.name
                && d.qualifiers
                    .iter()
                    .zip(&given.qualifiers)
                    .all(|(a, b)| a == b)
        })
    })
}

/// The check for `zem west build <args>`. `build_dir` is the project's default build
/// directory, `root` the directory west runs in (where a relative `-d` points).
pub fn check(args: &[String], state: &ProjectState, root: &Path, build_dir: &Path) -> Result<()> {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        return Ok(());
    }
    let declared: Vec<&str> = state.boards().collect();
    let parsed = parse_build_args(args);
    match parsed.board {
        Some(board) if !is_declared(&board, &declared) => Err(ZemError::BoardNotDeclared {
            board,
            declared: declared.join(", "),
        }),
        Some(_) => Ok(()),
        None if declared.len() < 2 => Ok(()),
        None => {
            // A build directory that exists already knows its board (west reads the CMake
            // cache), so rebuilding it needs no `-b`.
            let dir = parsed
                .build_dir
                .map(|d| root.join(d))
                .unwrap_or_else(|| build_dir.to_path_buf());
            if let Some(cached) = cached_board(&dir.join("CMakeCache.txt")) {
                // West builds that board; one that is no longer declared has no toolchain.
                if is_declared(&cached, &declared) {
                    Ok(())
                } else {
                    Err(ZemError::BoardNotDeclared {
                        board: cached,
                        declared: declared.join(", "),
                    })
                }
            } else {
                Err(ZemError::BoardRequired {
                    declared: declared.join(", "),
                    example: declared[0].to_string(),
                })
            }
        }
    }
}

/// The board an existing build directory was configured for; `None` without a cache. A cache
/// without a `BOARD` entry counts as unknown, which west cannot build either.
fn cached_board(cache: &Path) -> Option<String> {
    let text = std::fs::read_to_string(cache).ok()?;
    Some(
        text.lines()
            .find_map(|l| l.strip_prefix("BOARD:STRING="))
            .unwrap_or_default()
            .trim()
            .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn board_of(a: &[&str]) -> Option<String> {
        let a = args(a);
        parse_build_args(&a).board
    }

    #[test]
    fn every_spelling_of_the_board_flag() {
        for form in [
            &["-b", "x"][..],
            &["-bx"],
            &["-b=x"],
            &["--board", "x"],
            &["--board=x"],
            &["--bo", "x"],
            &["--boa", "x"],
            &["-nb", "x"],
            &["-cfbx"],
            &["--boar=x"],
            &["-p", "-b", "x", "-d", "out"],
        ] {
            assert_eq!(board_of(form).as_deref(), Some("x"), "{form:?}");
        }
        assert_eq!(board_of(&["-b", "a", "-b", "b"]).as_deref(), Some("b"));
    }

    #[test]
    fn no_board_flag_and_cmake_arguments() {
        assert_eq!(board_of(&[]), None);
        assert_eq!(board_of(&["-p", "-t", "menuconfig"]), None);
        assert_eq!(board_of(&["--", "-b", "x"]), None);
        assert_eq!(board_of(&["-b"]), None);
        // `--b` is ambiguous in argparse, so west rejects it; zem does not guess.
        assert_eq!(board_of(&["--b", "x"]), None);
        // `--build-dir` is not `--board`.
        assert_eq!(board_of(&["--build-dir", "x"]), None);
    }

    #[test]
    fn build_dir_forms() {
        let a = args(&["-b", "x", "-d", "out"]);
        assert_eq!(parse_build_args(&a).build_dir.as_deref(), Some("out"));
        let a = args(&["--build-dir=out2"]);
        assert_eq!(parse_build_args(&a).build_dir.as_deref(), Some("out2"));
        let a = args(&["-dout3"]);
        assert_eq!(parse_build_args(&a).build_dir.as_deref(), Some("out3"));
        let a = args(&["-nd", "out4"]);
        assert_eq!(parse_build_args(&a).build_dir.as_deref(), Some("out4"));
        let a = args(&["--build-d", "out5"]);
        assert_eq!(parse_build_args(&a).build_dir.as_deref(), Some("out5"));
    }

    #[test]
    fn declared_boards_match_with_or_without_the_cpu_cluster() {
        let declared = ["esp32s3_devkitc/esp32s3/procpu", "xiao_esp32c3"];
        for given in [
            "esp32s3_devkitc",
            "esp32s3_devkitc/esp32s3",
            "esp32s3_devkitc/esp32s3/procpu",
            "esp32s3_devkitc@1.0.0/esp32s3/procpu",
            "xiao_esp32c3",
        ] {
            assert!(is_declared(given, &declared), "{given}");
        }
        for given in [
            "esp32s3_devkitc/esp32s3/appcpu",
            "esp32c3_devkitm",
            "xiao_esp32c3x",
            "bad name",
            "",
        ] {
            assert!(!is_declared(given, &declared), "{given}");
        }
    }
}
