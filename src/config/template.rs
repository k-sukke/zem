use crate::config::{BuildTools, DEFAULT_PYTHON_VERSION, SdkVersion};

pub struct InitParams<'a> {
    pub board: &'a str,
    /// Modules whose blobs the board needs (`[blobs].accept`).
    pub blobs: &'a [String],
}

pub fn render(p: &InitParams<'_>) -> String {
    let blobs: Vec<String> = p.blobs.iter().map(|b| quote(b)).collect();
    format!(
        r#"# zem settings. Sources (Zephyr and modules) are in west.yml.
# Run `zem sync` after editing either file.

[target]
board = {board}

[blobs]
# Modules whose binary blob licenses you accept; only their blobs are fetched.
accept = [{blobs}]

[sdk]
# "auto" follows SDK_VERSION of the selected Zephyr.
version = "{sdk_version}"
# Installed in addition to the board's.
toolchains = []

[python]
version = "{python_version}"
# cmake and ninja come from the venv ("host": from PATH).
build_tools = "{build_tools}"
# The project's own requirements files.
requirements = []

# [env.set]
# ESPTOOL_PORT = "/dev/cu.usbserial-10"
"#,
        board = quote(p.board),
        blobs = blobs.join(", "),
        sdk_version = String::from(SdkVersion::default()),
        python_version = DEFAULT_PYTHON_VERSION,
        build_tools = BuildTools::default().as_str(),
    )
}

fn quote(s: &str) -> String {
    toml::Value::String(s.to_string()).to_string()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::config::{parse, validate};

    #[test]
    fn rendered_template_is_valid() {
        let text = render(&InitParams {
            board: "esp32s3_devkitc/esp32s3/procpu",
            blobs: &["hal_espressif".to_string()],
        });
        let cfg = parse(Path::new("zem.toml"), &text).unwrap();
        assert_eq!(cfg.blobs.accept, ["hal_espressif"]);
        validate(&cfg).unwrap();
        assert_eq!(cfg.sdk, Default::default());
        assert_eq!(cfg.python, Default::default());
        insta::assert_snapshot!(text);
    }

    #[test]
    fn quotes_special_characters() {
        let text = render(&InitParams {
            board: "a\"b",
            blobs: &[],
        });
        let cfg = parse(Path::new("zem.toml"), &text).unwrap();
        assert_eq!(cfg.target.board, "a\"b");
    }
}
