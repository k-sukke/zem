use std::collections::BTreeSet;

use crate::board::ResolvedTarget;
use crate::config::ZemConfig;

/// Modules this project builds with; a subset of what the shared workspace contains.
/// Without a target (board not resolved yet), only the modules the config names.
pub fn project_modules(config: &ZemConfig, target: Option<&ResolvedTarget>) -> BTreeSet<String> {
    target
        .into_iter()
        .flat_map(|t| t.hal_modules.iter().cloned())
        .chain(
            config
                .modules
                .features
                .iter()
                // Each feature is named after the west project that provides it.
                .map(|f| f.as_str().to_string()),
        )
        .chain(config.modules.extra.iter().cloned())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::config::parse;

    #[test]
    fn combines_features_and_extra() {
        let text = r#"
schema = 1
[project]
name = "demo"
[zephyr]
version = "v4.2.0"
[target]
board = "esp32c3_devkitm"
[modules]
features = ["mbedtls"]
extra = ["littlefs", "hal_espressif"]
"#;
        let cfg = parse(Path::new("zem.toml"), text).unwrap();
        // The board's HAL joins once sync has resolved it; extras may name it already.
        let modules: Vec<_> = project_modules(&cfg, None).into_iter().collect();
        assert_eq!(modules, ["hal_espressif", "littlefs", "mbedtls"]);
    }
}
