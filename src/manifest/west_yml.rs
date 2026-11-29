use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_yaml_ng::{Mapping, Value};

use super::{MANIFEST_DIR, ZEPHYR_PROJECT};
use crate::error::{Result, ZemError};
use crate::home::keys::normalize_git_url;

/// West's default revision when neither the project nor `defaults` names one.
const WEST_DEFAULT_REVISION: &str = "master";

/// A project listed directly in the project's west.yml (not one it imports).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopProject {
    index: usize,
    pub name: String,
    pub url: String,
    pub revision: String,
    /// Where west puts it in the workspace (`path`, or the name).
    pub path: String,
    /// False when the manifest's `group-filter` disables every group of the project.
    pub active: bool,
}

/// The project's west.yml, read as YAML so keys zem does not know (groups, userdata,
/// submodules, ...) reach west unchanged.
#[derive(Debug, Clone)]
pub struct ProjectManifest {
    path: PathBuf,
    value: Value,
    projects: Vec<TopProject>,
    pub warnings: Vec<String>,
}

/// Whether a project's `import:` imports anything (`false` and empty lists do not).
fn imports_something(import: Option<&Value>) -> bool {
    match import {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Sequence(s)) => !s.is_empty(),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

pub fn is_sha(rev: &str) -> bool {
    rev.len() == 40 && rev.bytes().all(|b| b.is_ascii_hexdigit())
}

fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

impl ProjectManifest {
    pub fn parse(path: &Path, text: &str) -> Result<Self> {
        let invalid = |message: String, help: &str| ZemError::ManifestInvalid {
            path: path.to_path_buf(),
            message,
            help: help.to_string(),
        };
        let mut value: Value = serde_yaml_ng::from_str(text)
            .map_err(|e| invalid(e.to_string(), "west.yml must be valid YAML"))?;
        let manifest = value
            .get_mut("manifest")
            .and_then(Value::as_mapping_mut)
            .ok_or_else(|| invalid("no `manifest:` mapping".into(), "see `zem init`"))?;

        let mut warnings = Vec::new();
        // The manifest is copied into the shared workspace alone, so nothing it refers to
        // inside the project's own repository is reachable from there.
        if let Some(own) = manifest.get("self").and_then(Value::as_mapping) {
            if own.contains_key("import") {
                return Err(invalid(
                    "`self: import:` is not supported by zem yet".into(),
                    "move the imported manifest files into their own repository and import that \
                     repository as a project",
                ));
            }
            if own.contains_key("west-commands") {
                warnings.push(
                    "west.yml's `self: west-commands:` is ignored: zem copies west.yml into a \
                     shared workspace, where the project's own extension commands are not available"
                        .to_string(),
                );
            }
        }
        let mut own = Mapping::new();
        own.insert("path".into(), MANIFEST_DIR.into());
        manifest.insert("self".into(), Value::Mapping(own));

        let mut remotes = BTreeMap::new();
        for remote in manifest
            .get("remotes")
            .and_then(Value::as_sequence)
            .into_iter()
            .flatten()
        {
            let name = remote.get("name").and_then(scalar).ok_or_else(|| {
                invalid("a remote has no name".into(), "every remote needs `name:`")
            })?;
            let base = remote.get("url-base").and_then(scalar).ok_or_else(|| {
                invalid(
                    format!("remote `{name}` has no url-base"),
                    "every remote needs `url-base:`",
                )
            })?;
            remotes.insert(name, base.trim_end_matches('/').to_string());
        }
        // Groups the manifest itself disables; west never fetches a project all of whose
        // groups are disabled, so zem does not resolve its revision either.
        let disabled: Vec<String> = manifest
            .get("group-filter")
            .and_then(Value::as_sequence)
            .into_iter()
            .flatten()
            .filter_map(scalar)
            .filter_map(|g| g.strip_prefix('-').map(str::to_string))
            .collect();
        let defaults = manifest.get("defaults");
        let default_remote = defaults.and_then(|d| d.get("remote")).and_then(scalar);
        let default_revision = defaults
            .and_then(|d| d.get("revision"))
            .and_then(scalar)
            .unwrap_or_else(|| WEST_DEFAULT_REVISION.to_string());

        let entries = manifest
            .get("projects")
            .and_then(Value::as_sequence)
            .ok_or_else(|| invalid("no `projects:` list".into(), "see `zem init`"))?;
        let mut projects = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            let name = entry.get("name").and_then(scalar).ok_or_else(|| {
                invalid(
                    format!("project #{} has no name", index + 1),
                    "every project needs `name:`",
                )
            })?;
            let url = match entry.get("url").and_then(scalar) {
                Some(url) => url,
                None => {
                    let remote = entry
                        .get("remote")
                        .and_then(scalar)
                        .or_else(|| default_remote.clone())
                        .ok_or_else(|| {
                            invalid(
                                format!("project `{name}` has neither `url` nor `remote`"),
                                "add `url:`, `remote:` or `defaults: remote:`",
                            )
                        })?;
                    let base = remotes.get(&remote).ok_or_else(|| {
                        invalid(
                            format!(
                                "project `{name}` uses remote `{remote}`, which is not defined"
                            ),
                            "add it to `remotes:`",
                        )
                    })?;
                    let repo = entry
                        .get("repo-path")
                        .and_then(scalar)
                        .unwrap_or_else(|| name.clone());
                    format!("{base}/{repo}")
                }
            };
            let revision = entry
                .get("revision")
                .and_then(scalar)
                .unwrap_or_else(|| default_revision.clone());
            let groups: Vec<String> = entry
                .get("groups")
                .and_then(Value::as_sequence)
                .into_iter()
                .flatten()
                .filter_map(scalar)
                .collect();
            let active = groups.is_empty() || groups.iter().any(|g| !disabled.contains(g));
            let path = entry
                .get("path")
                .and_then(scalar)
                .unwrap_or_else(|| name.clone());
            // west puts a project that imports with `path-prefix` under that prefix too.
            let path = match entry
                .get("import")
                .and_then(|i| i.get("path-prefix"))
                .and_then(scalar)
            {
                Some(prefix) => format!("{}/{path}", prefix.trim_end_matches('/')),
                None => path,
            };
            projects.push(TopProject {
                index,
                name,
                url,
                revision,
                path,
                active,
            });
        }
        // Projects of an imported manifest (T3) can provide zephyr too, but zem needs to know
        // Zephyr's revision before anything is fetched, so it must be named here.
        let names_zephyr = projects.iter().any(|p| p.name == ZEPHYR_PROJECT)
            || entries.iter().any(|e| e.get("import").is_some());
        // `west build`, `flash` and `blobs` are Zephyr's extension commands: they exist only
        // when Zephyr's own manifest is imported or the project names them.
        if let Some(entry) = entries
            .iter()
            .find(|e| e.get("name").and_then(scalar).as_deref() == Some(ZEPHYR_PROJECT))
            && !imports_something(entry.get("import"))
            && entry.get("west-commands").is_none()
        {
            return Err(invalid(
                format!(
                    "project `{ZEPHYR_PROJECT}` neither imports Zephyr's west.yml nor names its west commands"
                ),
                "add `west-commands: scripts/west-commands.yml` to the zephyr project (or an `import:`), \
                 or `west build` / `flash` / `blobs` do not exist",
            ));
        }
        if !names_zephyr {
            return Err(invalid(
                format!("no project named `{ZEPHYR_PROJECT}`"),
                "list Zephyr as a project named `zephyr` (see `zem init`)",
            ));
        }
        Ok(ProjectManifest {
            path: path.to_path_buf(),
            value,
            projects,
            warnings,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn projects(&self) -> &[TopProject] {
        &self.projects
    }

    /// Replace the revision of `project` (a branch or tag) with the commit it points to.
    pub fn pin(&mut self, project: &str, commit: &str) {
        let Some(top) = self.projects.iter_mut().find(|p| p.name == project) else {
            return;
        };
        top.revision = commit.to_string();
        if let Some(entry) = self
            .value
            .get_mut("manifest")
            .and_then(|m| m.get_mut("projects"))
            .and_then(Value::as_sequence_mut)
            .and_then(|s| s.get_mut(top.index))
            .and_then(Value::as_mapping_mut)
        {
            entry.insert("revision".into(), commit.into());
        }
    }

    /// Active projects whose revision is not a commit yet.
    pub fn unpinned(&self) -> impl Iterator<Item = &TopProject> {
        self.projects
            .iter()
            .filter(|p| p.active && !is_sha(&p.revision))
    }

    /// The manifest as west reads it in the shared workspace.
    pub fn to_yaml(&self) -> String {
        let body = serde_yaml_ng::to_string(&self.value).expect("manifest serializes");
        format!("# Copied from {} by zem.\n{body}", self.path.display())
    }

    /// Key-sorted JSON of the manifest: manifests that differ only in comments, layout or key
    /// order are the same.
    pub fn canonical(&self) -> String {
        // serde_json's map is ordered by key (no `preserve_order`), so this is canonical.
        serde_json::to_value(&self.value)
            .and_then(|v| serde_json::to_string(&v))
            .unwrap_or_else(|_| self.to_yaml())
    }
}

/// A project of the frozen manifest `west manifest --freeze` prints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrozenProject {
    pub name: String,
    pub url: String,
    pub revision: String,
    /// Where west puts it in the workspace (`path`, or the name).
    pub path: String,
}

fn frozen_entries(value: &Value) -> impl Iterator<Item = &Value> {
    value
        .get("manifest")
        .and_then(|m| m.get("projects"))
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
}

pub fn frozen_projects(text: &str) -> Result<Vec<FrozenProject>> {
    let value: Value = serde_yaml_ng::from_str(text).map_err(|e| ZemError::NotSynced {
        reason: format!("west printed a manifest zem cannot read: {e}"),
    })?;
    Ok(frozen_entries(&value)
        .filter_map(|p| {
            let name = scalar(p.get("name")?)?;
            Some(FrozenProject {
                url: scalar(p.get("url")?)?,
                revision: scalar(p.get("revision")?)?,
                path: p
                    .get("path")
                    .and_then(scalar)
                    .unwrap_or_else(|| name.clone()),
                name,
            })
        })
        .collect())
}

/// Set the revision of every frozen project that `locked` (name → (url, commit)) pins to
/// another commit of the same URL. Returns the new manifest and what changed.
pub fn override_revisions(
    text: &str,
    locked: &BTreeMap<String, (String, String)>,
) -> Result<(String, BTreeMap<String, String>)> {
    let mut value: Value = serde_yaml_ng::from_str(text).map_err(|e| ZemError::NotSynced {
        reason: format!("west printed a manifest zem cannot read: {e}"),
    })?;
    let mut changed = BTreeMap::new();
    if let Some(projects) = value
        .get_mut("manifest")
        .and_then(|m| m.get_mut("projects"))
        .and_then(Value::as_sequence_mut)
    {
        for project in projects.iter_mut().filter_map(Value::as_mapping_mut) {
            let (Some(name), Some(url), Some(rev)) = (
                project.get("name").and_then(scalar),
                project.get("url").and_then(scalar),
                project.get("revision").and_then(scalar),
            ) else {
                continue;
            };
            if let Some((locked_url, commit)) = locked.get(&name)
                && normalize_git_url(locked_url) == normalize_git_url(&url)
                && *commit != rev
            {
                project.insert("revision".into(), commit.as_str().into());
                changed.insert(name, commit.clone());
            }
        }
    }
    let body = serde_yaml_ng::to_string(&value).expect("manifest serializes");
    Ok((body, changed))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "413b789deb391d3a37d06b463288a5fe765ee57e";

    fn parse(text: &str) -> Result<ProjectManifest> {
        ProjectManifest::parse(Path::new("west.yml"), text)
    }

    const T2: &str = r#"
manifest:
  defaults:
    remote: upstream
  remotes:
    - name: upstream
      url-base: https://github.com/zephyrproject-rtos/
    - name: acme
      url-base: git@github.com:acme
  projects:
    - name: zephyr
      revision: v4.2.0
      import:
        name-allowlist: [hal_espressif]
    - name: acme-drivers
      remote: acme
      repo-path: drivers.git
      revision: main
      groups: [optional]
    - name: pinned
      url: https://example.com/pinned
      revision: 413b789deb391d3a37d06b463288a5fe765ee57e
  self:
    path: app
    west-commands: scripts/west-commands.yml
"#;

    #[test]
    fn resolves_urls_and_revisions() {
        let m = parse(T2).unwrap();
        let projects: Vec<_> = m
            .projects()
            .iter()
            .map(|p| (p.name.as_str(), p.url.as_str(), p.revision.as_str()))
            .collect();
        assert_eq!(
            projects,
            [
                (
                    "zephyr",
                    "https://github.com/zephyrproject-rtos/zephyr",
                    "v4.2.0"
                ),
                ("acme-drivers", "git@github.com:acme/drivers.git", "main"),
                ("pinned", "https://example.com/pinned", SHA),
            ]
        );
        let unpinned: Vec<_> = m.unpinned().map(|p| p.name.as_str()).collect();
        assert_eq!(unpinned, ["zephyr", "acme-drivers"]);
        // A project in groups the manifest disables is never fetched, so never resolved.
        let filtered = T2.replace("  defaults:", "  group-filter: [-optional]\n  defaults:");
        let m = parse(&filtered).unwrap();
        let unpinned: Vec<_> = m.unpinned().map(|p| p.name.as_str()).collect();
        assert_eq!(unpinned, ["zephyr"]);
        assert_eq!(m.warnings.len(), 1, "{:?}", m.warnings);
        assert_eq!(m.projects()[1].path, "acme-drivers");
    }

    #[test]
    fn import_path_prefix_moves_the_importing_project_too() {
        let m = parse(
            "manifest:\n  projects:\n    - name: zephyr\n      url: https://x/zephyr\n      west-commands: scripts/west-commands.yml\n    - name: imp\n      url: https://x/imp\n      path: deps/imp\n      import:\n        path-prefix: pre/\n",
        )
        .unwrap();
        assert_eq!(m.projects()[0].path, "zephyr");
        assert_eq!(m.projects()[1].path, "pre/deps/imp");
    }

    #[test]
    fn pinning_keeps_unknown_keys_and_rewrites_self() {
        let mut m = parse(T2).unwrap();
        m.pin("acme-drivers", SHA);
        let yaml: Value = serde_yaml_ng::from_str(&m.to_yaml()).unwrap();
        let drivers = &yaml["manifest"]["projects"][1];
        assert_eq!(drivers["revision"].as_str(), Some(SHA));
        assert_eq!(drivers["groups"][0].as_str(), Some("optional"));
        assert_eq!(
            yaml["manifest"]["self"]["path"].as_str(),
            Some(MANIFEST_DIR)
        );
        assert!(yaml["manifest"]["self"].get("west-commands").is_none());
        assert_eq!(
            yaml["manifest"]["projects"][0]["import"]["name-allowlist"][0].as_str(),
            Some("hal_espressif")
        );
    }

    #[test]
    fn canonical_form_ignores_layout_and_comments() {
        let a = parse(T2).unwrap();
        let reordered = "manifest:\n  projects:\n    - revision: v4.2.0  # tag\n      url: https://x/zephyr\n      west-commands: scripts/west-commands.yml\n      name: zephyr\n";
        let b = parse(reordered).unwrap();
        let c =
            parse("manifest:\n  projects:\n    - name: zephyr\n      url: https://x/zephyr\n      west-commands: scripts/west-commands.yml\n      revision: v4.2.0\n").unwrap();
        assert_eq!(b.canonical(), c.canonical());
        assert_ne!(a.canonical(), c.canonical());
    }

    #[test]
    fn defaults_and_west_default_revision() {
        let m = parse(
            "manifest:\n  defaults:\n    revision: develop\n  projects:\n    - name: zephyr\n      url: https://x/zephyr\n      west-commands: scripts/west-commands.yml\n    - name: b\n      url: https://x/b\n      revision: 1.0\n",
        )
        .unwrap();
        assert_eq!(m.projects()[0].revision, "develop");
        assert_eq!(m.projects()[1].revision, "1.0");
        let m = parse("manifest:\n  projects:\n    - name: zephyr\n      url: https://x/zephyr\n      west-commands: scripts/west-commands.yml\n")
            .unwrap();
        assert_eq!(m.projects()[0].revision, "master");
    }

    #[test]
    fn rejects_what_zem_cannot_copy() {
        let self_import = "manifest:\n  projects:\n    - name: zephyr\n      url: https://x\n  self:\n    import: submanifests\n";
        let err = parse(self_import).unwrap_err();
        assert!(err.to_string().contains("self: import"), "{err}");
        let no_zephyr = "manifest:\n  projects:\n    - name: lib\n      url: https://x\n";
        assert!(parse(no_zephyr).unwrap_err().to_string().contains("zephyr"));
        let no_base = "manifest:\n  remotes:\n    - name: up\n  projects:\n    - name: zephyr\n      remote: up\n";
        assert!(parse(no_base).unwrap_err().to_string().contains("url-base"));
        let no_commands = "manifest:\n  projects:\n    - name: zephyr\n      url: https://x/zephyr\n      revision: main\n";
        let err = parse(no_commands).unwrap_err().to_string();
        assert!(err.contains("west commands"), "{err}");
        for import in ["false", "[]"] {
            let text = format!("{no_commands}      import: {import}\n");
            assert!(parse(&text).is_err(), "import: {import}");
        }
        assert!(parse(&format!("{no_commands}      import: true\n")).is_ok());
        let unknown_remote = "manifest:\n  projects:\n    - name: zephyr\n      remote: nope\n";
        assert!(
            parse(unknown_remote)
                .unwrap_err()
                .to_string()
                .contains("nope")
        );
        assert!(parse("not: [a manifest]").is_err());
    }

    #[test]
    fn imported_zephyr_is_allowed() {
        // T3: a company manifest provides zephyr.
        let t3 = "manifest:\n  projects:\n    - name: company\n      url: https://x/m\n      import: true\n";
        assert!(parse(t3).is_ok());
    }

    const FROZEN: &str = "manifest:\n  projects:\n  - name: zephyr\n    url: https://github.com/zephyrproject-rtos/zephyr\n    revision: 413b789deb391d3a37d06b463288a5fe765ee57e\n    west-commands: scripts/west-commands.yml\n  - name: hal_espressif\n    url: https://github.com/zephyrproject-rtos/hal_espressif\n    revision: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n    path: modules/hal/espressif\n  self:\n    path: manifest\n";

    #[test]
    fn reads_frozen_projects() {
        let projects = frozen_projects(FROZEN).unwrap();
        assert_eq!(projects.len(), 2);
        assert_eq!(projects[1].name, "hal_espressif");
        assert_eq!(projects[1].revision, "a".repeat(40));
        assert_eq!(projects[0].path, "zephyr");
        assert_eq!(projects[1].path, "modules/hal/espressif");
    }

    #[test]
    fn overrides_only_matching_urls() {
        let locked = BTreeMap::from([
            (
                "hal_espressif".to_string(),
                (
                    "https://github.com/zephyrproject-rtos/hal_espressif.git".to_string(),
                    "b".repeat(40),
                ),
            ),
            (
                "zephyr".to_string(),
                (
                    "https://example.com/fork/zephyr".to_string(),
                    "c".repeat(40),
                ),
            ),
        ]);
        let (text, changed) = override_revisions(FROZEN, &locked).unwrap();
        assert_eq!(
            changed,
            BTreeMap::from([("hal_espressif".to_string(), "b".repeat(40))])
        );
        let projects = frozen_projects(&text).unwrap();
        assert_eq!(projects[0].revision, SHA);
        assert_eq!(projects[1].revision, "b".repeat(40));
        assert!(text.contains("west-commands: scripts/west-commands.yml"));
        assert!(text.contains("path: modules/hal/espressif"));
    }
}
