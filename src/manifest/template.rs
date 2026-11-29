//! The minimal west.yml `zem init` writes: Zephyr at one revision, importing only the modules
//! the board needs.

use std::fmt::Write as _;

pub const ZEPHYR_REMOTE: &str = "zephyrproject-rtos";
pub const ZEPHYR_URL_BASE: &str = "https://github.com/zephyrproject-rtos";

pub fn zephyr_url() -> String {
    format!("{ZEPHYR_URL_BASE}/zephyr")
}

/// `modules` is `None` when the board could not be resolved: Zephyr is then imported without
/// any module (an empty allowlist would make west import every module of Zephyr).
pub fn render(revision: &str, modules: Option<&[String]>) -> String {
    let mut out = String::from(
        "# Sources of this project: Zephyr and the modules it imports. Run `zem sync` after editing.\n",
    );
    let _ = write!(
        out,
        "manifest:\n  remotes:\n    - name: {ZEPHYR_REMOTE}\n      url-base: {ZEPHYR_URL_BASE}\n  \
         projects:\n    - name: zephyr\n      remote: {ZEPHYR_REMOTE}\n      revision: {}\n",
        quote(revision)
    );
    match modules {
        Some(modules) if !modules.is_empty() => {
            out.push_str(
                "      import:\n        # Modules of Zephyr's own west.yml to fetch.\n        name-allowlist:\n",
            );
            for module in modules {
                let _ = writeln!(out, "          - {}", quote(module));
            }
        }
        _ => out.push_str(
            "      # Zephyr's west commands (build, flash, blobs, ...); an import below brings them too.\n      \
             west-commands: scripts/west-commands.yml\n      \
             # To fetch modules of Zephyr's own west.yml (the board's HAL, ...), add:\n      \
             # import:\n      #   name-allowlist:\n      #     - hal_xxx\n",
        ),
    }
    out
}

/// JSON strings are valid double-quoted YAML scalars; plain names stay unquoted.
fn quote(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'))
        && s.starts_with(|c: char| c.is_ascii_alphanumeric());
    if plain {
        s.to_string()
    } else {
        serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::manifest::ProjectManifest;

    #[test]
    fn renders_board_modules() {
        let text = render("v4.2.0", Some(&["hal_espressif".to_string()]));
        insta::assert_snapshot!(text);
        let m = ProjectManifest::parse(Path::new("west.yml"), &text).unwrap();
        assert_eq!(m.projects()[0].url, zephyr_url());
        assert_eq!(m.projects()[0].revision, "v4.2.0");
    }

    #[test]
    fn without_modules_imports_nothing() {
        let text = render("main", None);
        let yaml: serde_yaml_ng::Value = serde_yaml_ng::from_str(&text).unwrap();
        assert!(yaml["manifest"]["projects"][0].get("import").is_none());
        let text = render("main", Some(&[]));
        assert!(!text.contains("\n      import:"), "{text}");
    }

    #[test]
    fn quotes_odd_revisions() {
        let text = render("my branch: x", None);
        let m = ProjectManifest::parse(Path::new("west.yml"), &text).unwrap();
        assert_eq!(m.projects()[0].revision, "my branch: x");
    }
}
