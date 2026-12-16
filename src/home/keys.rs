//! Hashed directory names under ZEM_HOME.
//!
//! Directory names must stay identical across OSes and zem releases, otherwise existing
//! caches are silently orphaned. Changing the hashing scheme requires bumping the domain tag.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_names_are_stable_and_per_root() {
        use std::path::Path;
        let a = project_dir_name(Path::new("/work/app"));
        assert!(a.starts_with("app-"), "{a}");
        assert_eq!(a, project_dir_name(Path::new("/work/app")));
        assert_ne!(a, project_dir_name(Path::new("/other/app")));
        assert_eq!(slug("a b/c", 32), "a-b-c");
    }
}
