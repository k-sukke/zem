use std::io;
use std::path::PathBuf;

use miette::Diagnostic;
use thiserror::Error;

use crate::board::BoardError;

pub type Result<T, E = ZemError> = std::result::Result<T, E>;

#[derive(Debug, Error, Diagnostic)]
pub enum ZemError {
    #[error(transparent)]
    #[diagnostic(transparent)]
    Board(#[from] BoardError),

    #[error("{feature} is not supported on {os} yet")]
    #[diagnostic(
        code(zem::unsupported_platform),
        help("zem runs environments on macOS, Linux and Windows")
    )]
    Unsupported {
        feature: &'static str,
        os: &'static str,
    },

    #[error("{} already exists", .0.display())]
    #[diagnostic(code(zem::init::exists), help("pass --force to overwrite it"))]
    AlreadyExists(PathBuf),

    #[error("missing required option {0}")]
    #[diagnostic(
        code(zem::cli::missing_argument),
        help("run in an interactive terminal, or pass the option explicitly")
    )]
    MissingArgument(&'static str),

    #[error("{} pins a version for everything under the home directory", path.display())]
    #[diagnostic(
        code(zem::version::file_in_home),
        help("delete it and run `zem use --global <version>` to set a default instead")
    )]
    VersionFileInHome { path: PathBuf },

    #[error("the home directory {} cannot be used as a project root", .0.display())]
    #[diagnostic(
        code(zem::project::is_home),
        help(
            "a .zephyr-version here would pin every folder under it; create a subdirectory for the project"
        )
    )]
    ProjectIsHome(PathBuf),

    #[error("could not determine the home directory")]
    #[diagnostic(code(zem::no_home), help("set ZEM_HOME explicitly"))]
    NoHomeDir,

    #[error("I/O error on {}", path.display())]
    #[diagnostic(code(zem::io))]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error("state file {} is corrupt: {message}", path.display())]
    #[diagnostic(
        code(zem::state::corrupt),
        help(
            "delete the file and run the command again; for a version's state.json, `zem uninstall --force` and `zem install` the version"
        )
    )]
    CorruptState { path: PathBuf, message: String },

    #[error("{} is not a usable archive: {message}", path.display())]
    #[diagnostic(
        code(zem::store::invalid_archive),
        help(
            "the archive passed its checksum, so the release is laid out differently than this zem expects; please report it"
        )
    )]
    InvalidArchive { path: PathBuf, message: String },

    #[error("failed to start `{command}`")]
    #[diagnostic(code(zem::process::spawn))]
    Spawn {
        command: String,
        #[source]
        source: io::Error,
    },

    #[error("`{command}` failed ({status})\n{tail}")]
    #[diagnostic(code(zem::process::failed))]
    CommandFailed {
        command: String,
        status: String,
        tail: String,
        #[help]
        advice: Option<String>,
    },

    #[error("{tool} was not found")]
    #[diagnostic(code(zem::tool::missing))]
    ToolNotFound {
        tool: &'static str,
        #[help]
        advice: Option<String>,
    },

    #[error("{tool} {version} has no release asset `{asset}`")]
    #[diagnostic(
        code(zem::tool::asset),
        help("this host may not be supported by that release")
    )]
    ToolAsset {
        tool: &'static str,
        version: String,
        asset: String,
    },

    #[error("{}: {message}", path.display())]
    #[diagnostic(code(zem::manifest::invalid), help("{help}"))]
    ManifestInvalid {
        path: PathBuf,
        message: String,
        help: String,
    },

    #[error("download of {url} failed: {message}")]
    #[diagnostic(
        code(zem::download),
        help("check the network connection; proxies are taken from HTTPS_PROXY / ALL_PROXY")
    )]
    Download { url: String, message: String },

    #[error("checksum mismatch for {}", file.display())]
    #[diagnostic(
        code(zem::download::checksum),
        help(
            "expected {expected}, got {actual}; the corrupt file was removed, run the command again"
        )
    )]
    ChecksumMismatch {
        file: PathBuf,
        expected: String,
        actual: String,
    },

    #[error("Zephyr SDK {version} has no asset `{asset}`")]
    #[diagnostic(
        code(zem::sdk::asset),
        help(
            "this host or toolchain may not be supported by that SDK release; set [sdk].version explicitly"
        )
    )]
    SdkAsset { version: String, asset: String },

    #[error("`{0}` was not found in the zem environment's PATH")]
    #[diagnostic(code(zem::run::not_found))]
    CommandNotFound(String),

    #[error("already inside a zem shell for {}", .0.display())]
    #[diagnostic(code(zem::shell::nested), help("run `exit` to leave it first"))]
    NestedShell(PathBuf),

    #[error("`west {0}` is managed by zem")]
    #[diagnostic(
        code(zem::west::managed),
        help(
            "each Zephyr version's workspace is zem's: `zem board add <board>` fetches what a board needs, `zem use <version>` switches versions"
        )
    )]
    WestManaged(String),

    #[error("{board} needs more than Zephyr {version} has here:\n{missing}")]
    #[diagnostic(code(zem::board::not_ready), help("run `{command}`, then build again"))]
    BoardNotReady {
        board: String,
        version: String,
        missing: String,
        command: String,
    },

    #[error("{origin}: `{value}` is not a Zephyr version")]
    #[diagnostic(
        code(zem::version::invalid),
        help(
            "use a release tag such as v4.2.0 or a full 40-character commit SHA (no branches); `zem use <version>` writes an exact one"
        )
    )]
    VersionInvalid { origin: String, value: String },

    #[error("{}: {message}", path.display())]
    #[diagnostic(
        code(zem::version::file_invalid),
        help(
            "it holds one line: a release tag such as v4.2.0 or a full commit SHA; `zem use <version>` rewrites it"
        )
    )]
    VersionFileInvalid { path: PathBuf, message: String },

    #[error(
        "Zephyr {version} is not supported; zem requires Zephyr v{}.0 or later",
        crate::version::MIN_ZEPHYR_MAJOR
    )]
    #[diagnostic(code(zem::version::too_old))]
    VersionTooOld { version: String },

    #[error("`{spec}` is not a Zephyr version")]
    #[diagnostic(
        code(zem::version::spec_invalid),
        help(
            "give a release (v4.2.0, 4.2.0), a series (4.2 picks the newest v4.2.x), `latest`, or a full commit SHA"
        )
    )]
    VersionSpecInvalid { spec: String },

    #[error("Zephyr has no release matching `{spec}`")]
    #[diagnostic(
        code(zem::version::unknown),
        help("`zem list --all` shows the releases")
    )]
    VersionUnknown { spec: String },

    #[error("no Zephyr version is set for {}", start.display())]
    #[diagnostic(
        code(zem::version::not_set),
        help(
            "run `zem use <version>` here, or `zem use --global <version>`; `zem list` shows the versions"
        )
    )]
    VersionNotSet { start: PathBuf },

    #[error("{} belongs to a zem 0.5 project, which this zem no longer reads", file.display())]
    #[diagnostic(
        code(zem::version::legacy_project),
        help("run `zem use <version>` in {} to write .zephyr-version, then delete zem.toml and zem.lock", root.display())
    )]
    LegacyProject { root: PathBuf, file: PathBuf },

    #[error("Zephyr {version} is not installed")]
    #[diagnostic(
        code(zem::version::not_installed),
        help("run `zem install {version}`; `zem list --installed` shows the installed versions")
    )]
    VersionNotInstalled { version: String },

    #[error("Zephyr {version} is still used by:{}", bullet_list(.users))]
    #[diagnostic(
        code(zem::version::in_use),
        help("switch those to another version first, or pass --force to remove it anyway")
    )]
    VersionInUse { version: String, users: Vec<String> },

    #[error("could not list Zephyr's releases from {url}")]
    #[diagnostic(
        code(zem::version::release_list),
        help(
            "check the network connection and that git can reach {url}; until then, only installed versions (`zem list --installed`) and full commit SHAs can be used"
        )
    )]
    ReleaseListUnavailable {
        url: String,
        #[source]
        source: Box<ZemError>,
    },

    #[error("interactive prompt failed")]
    #[diagnostic(code(zem::prompt))]
    Prompt(#[source] dialoguer::Error),
}

impl ZemError {
    pub fn io(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> ZemError {
        let path = path.into();
        move |source| ZemError::Io { path, source }
    }

    /// Put `hint` before the advice of a failed command when `applies` holds for its output
    /// tail; any other error is returned unchanged.
    pub fn with_command_hint(self, hint: &str, applies: impl FnOnce(&str) -> bool) -> ZemError {
        match self {
            ZemError::CommandFailed {
                command,
                status,
                tail,
                advice,
            } if applies(&tail) => ZemError::CommandFailed {
                command,
                status,
                tail,
                advice: Some(match advice {
                    Some(advice) => format!("{hint}; {advice}"),
                    None => hint.to_string(),
                }),
            },
            other => other,
        }
    }
}

fn bullet_list(items: &[String]) -> String {
    items.iter().map(|item| format!("\n  - {item}")).collect()
}
