//! Which board `zem west build` builds, so zem can fetch what the board needs first.

use std::path::Path;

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

/// The board `west build <args>` builds: `-b`, else the one the build directory's CMake cache
/// was configured for. `build_dir` is the project's default build directory, `root` the
/// directory west runs in (where a relative `-d` points). `None` for `--help`, and when west
/// has no board either (it then says so itself).
pub fn board_for_build(args: &[String], root: &Path, build_dir: &Path) -> Option<String> {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        return None;
    }
    let parsed = parse_build_args(args);
    if let Some(board) = parsed.board {
        return Some(board);
    }
    let dir = parsed
        .build_dir
        .map(|d| root.join(d))
        .unwrap_or_else(|| build_dir.to_path_buf());
    // Like west: the cache's board, else `BOARD` from the environment.
    cached_board(&dir.join("CMakeCache.txt"))
        .filter(|b| !b.is_empty())
        .or_else(|| std::env::var("BOARD").ok().filter(|b| !b.is_empty()))
}

/// The board an existing build directory was configured for; `None` without a cache. A cache
/// without a `BOARD` entry counts as unknown, which west cannot build either.
pub fn cached_board(cache: &Path) -> Option<String> {
    let text = std::fs::read_to_string(cache).ok()?;
    let entry = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .map(str::trim)
            .filter(|b| !b.is_empty())
    };
    Some(
        entry("BOARD:STRING=")
            .or_else(|| entry("CACHED_BOARD:STRING="))
            .unwrap_or_default()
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
    fn the_board_comes_from_b_or_the_build_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let build = tmp.path().join("build");
        assert_eq!(board_for_build(&args(&["-p"]), tmp.path(), &build), None);
        assert_eq!(
            board_for_build(&args(&["-b", "x"]), tmp.path(), &build).as_deref(),
            Some("x")
        );
        std::fs::create_dir_all(&build).unwrap();
        std::fs::write(build.join("CMakeCache.txt"), "BOARD:STRING=xiao_esp32c3\n").unwrap();
        assert_eq!(
            board_for_build(&args(&[]), tmp.path(), &build).as_deref(),
            Some("xiao_esp32c3")
        );
        assert_eq!(
            board_for_build(&args(&["-d", "other"]), tmp.path(), &build),
            None
        );
        assert_eq!(
            board_for_build(&args(&["-b", "x", "--help"]), tmp.path(), &build),
            None
        );
    }
}
