//! Content-addressed keys for shared components under ZEM_HOME.
//!
//! Directory names must stay identical across OSes and zem releases, otherwise existing
//! caches are silently orphaned. Changing the hashing scheme requires bumping the domain tag.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

const HASH_LEN: usize = 8;

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn short_hash(domain: &str, parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(domain.as_bytes());
    for part in parts {
        hasher.update([0u8]);
        hasher.update(part.as_bytes());
    }
    let mut digest = hex(&hasher.finalize());
    digest.truncate(HASH_LEN);
    digest
}

fn slug(s: &str, max_len: usize) -> String {
    let slug: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .take(max_len)
        .collect();
    let slug = slug.trim_matches(|c| c == '-' || c == '.');
    if slug.is_empty() {
        "x".to_string()
    } else {
        slug.to_string()
    }
}

pub fn normalize_git_url(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    url.strip_suffix(".git").unwrap_or(url).to_string()
}

/// A shared workspace holds exactly one resolved manifest: projects share it only when their
/// pinned manifests are the same.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WorkspaceKey {
    digest: String,
}

impl WorkspaceKey {
    /// `manifest` is the canonical pinned manifest; `overrides` are commits from zem.lock that
    /// replace those of imported projects (name → commit).
    pub fn new(manifest: &str, overrides: &BTreeMap<String, String>) -> Self {
        let overrides: Vec<String> = overrides.iter().map(|(n, c)| format!("{n}={c}")).collect();
        let mut digest = sha256_hex(
            format!("zem-workspace-v2\0{manifest}\0{}", overrides.join("\n")).as_bytes(),
        );
        digest.truncate(WORKSPACE_HASH_LEN);
        WorkspaceKey { digest }
    }

    pub fn dir_name(&self) -> String {
        format!("ws-{}", self.digest)
    }
}

const WORKSPACE_HASH_LEN: usize = 16;

/// Project venv: one per workspace, Python version, build-tool setting and the content of
/// the project's own requirements files. Locked projects with a different package set get a
/// sibling directory (see `store::venv::select_project`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VenvKey {
    workspace: String,
    python: String,
    build_tools: String,
    requirements: String,
}

impl VenvKey {
    pub fn new(
        workspace: &WorkspaceKey,
        python: &str,
        build_tools: crate::config::BuildTools,
        requirements_sha256: &str,
    ) -> Self {
        VenvKey {
            workspace: workspace.dir_name(),
            python: python.trim().to_string(),
            build_tools: build_tools.as_str().to_string(),
            requirements: requirements_sha256.to_string(),
        }
    }

    pub fn dir_name(&self) -> String {
        format!(
            "py{}-{}",
            slug(&self.python, 8),
            short_hash(
                "zem-venv-v2",
                &[
                    &self.workspace,
                    &self.python,
                    &self.build_tools,
                    &self.requirements
                ],
            )
        )
    }
}

/// A project's data under `projects/`: one directory per project root (canonical path), so
/// the project itself holds only `.zephyr-version`.
pub fn project_dir_name(root: &std::path::Path) -> String {
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "root".to_string());
    format!(
        "{}-{}",
        slug(&name, 32),
        short_hash("zem-project-v1", &[&root.to_string_lossy()])
    )
}

/// A project checkout shared by every workspace that has the same URL at the same commit:
/// `<name>-<url hash>/<commit>` under `checkouts/`.
pub fn checkout_dir_name(url: &str, commit: &str) -> (String, String) {
    let url = normalize_git_url(url);
    let name = url
        .rsplit(['/', ':'])
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or("project");
    (
        format!(
            "{}-{}",
            slug(name, 32),
            short_hash("zem-checkout-v1", &[&url])
        ),
        commit.trim().to_string(),
    )
}

/// The shared venv that runs west before a workspace exists. It depends only on the Python
/// version and the bootstrap packages, so every project with the same pair reuses it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WestVenvKey {
    python: String,
    packages: Vec<String>,
}

impl WestVenvKey {
    pub fn new(python: &str, packages: &[String]) -> Self {
        let mut packages: Vec<String> = packages.iter().map(|p| p.trim().to_string()).collect();
        packages.sort();
        packages.dedup();
        WestVenvKey {
            python: python.trim().to_string(),
            packages,
        }
    }

    pub fn dir_name(&self) -> String {
        format!(
            "west-py{}-{}",
            slug(&self.python, 8),
            short_hash(
                "zem-west-venv-v1",
                &[&self.python, &self.packages.join("\n")]
            )
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(manifest: &str) -> WorkspaceKey {
        WorkspaceKey::new(manifest, &BTreeMap::new())
    }

    #[test]
    fn workspace_key_is_stable() {
        insta::assert_snapshot!(key("{}").dir_name(), @"ws-0001195f0390daa0");
    }

    #[test]
    fn workspace_key_depends_on_manifest_and_overrides() {
        let a = key(r#"{"manifest":1}"#);
        assert_ne!(a, key(r#"{"manifest":2}"#));
        let overrides = BTreeMap::from([("hal".to_string(), "a".repeat(40))]);
        assert_ne!(a, WorkspaceKey::new(r#"{"manifest":1}"#, &overrides));
    }

    #[test]
    fn checkout_names_follow_the_url() {
        let (a, commit) = checkout_dir_name(
            "https://github.com/zephyrproject-rtos/zephyr.git/",
            &"a".repeat(40),
        );
        assert!(a.starts_with("zephyr-"), "{a}");
        assert_eq!(commit, "a".repeat(40));
        let (b, _) = checkout_dir_name("https://github.com/zephyrproject-rtos/zephyr", "x");
        assert_eq!(a, b, "cosmetic URL differences are the same repository");
        let (fork, _) = checkout_dir_name("git@github.com:acme/zephyr", "x");
        assert!(fork.starts_with("zephyr-") && fork != a);
    }

    #[test]
    fn venv_key_depends_on_every_input() {
        use crate::config::BuildTools;
        let ws = key("{}");
        let a = VenvKey::new(&ws, "3.12", BuildTools::Venv, "r");
        assert!(a.dir_name().starts_with("py3.12-"));
        assert_eq!(a, VenvKey::new(&ws, " 3.12 ", BuildTools::Venv, "r"));
        for other in [
            VenvKey::new(&key("x"), "3.12", BuildTools::Venv, "r"),
            VenvKey::new(&ws, "3.13", BuildTools::Venv, "r"),
            VenvKey::new(&ws, "3.12", BuildTools::Host, "r"),
            VenvKey::new(&ws, "3.12", BuildTools::Venv, "s"),
        ] {
            assert_ne!(a.dir_name(), other.dir_name());
        }
    }
}
