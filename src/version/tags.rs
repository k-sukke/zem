//! Zephyr's release tags, from `git ls-remote --tags` with a one-day cache, and the version
//! specs `zem use` accepts (`4.2`, `v4.2.0`, `latest`, a SHA).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::{Release, ZephyrVersion, is_full_sha};
use crate::env::EnvBuilder;
use crate::error::{Result, ZemError};
use crate::fsutil;
use crate::home::ZemHome;
use crate::home::keys::normalize_git_url;
use crate::manifest::template::zephyr_url;
use crate::process::Runner;

const CACHE_SCHEMA: u32 = 1;
const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Cache {
    schema: u32,
    url: String,
    /// Seconds since the Unix epoch.
    fetched_at: u64,
    tags: Vec<String>,
}

/// Supported releases (v4.0 and later), newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagList {
    pub releases: Vec<Release>,
    /// Set when the list is an outdated cache because the remote could not be read.
    pub stale: Option<String>,
    /// The list came from the cache rather than the remote just now.
    pub cached: bool,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Release tags in `git ls-remote --tags --refs` output, supported ones only, newest first.
pub fn parse_ls_remote_tags(out: &str) -> Vec<Release> {
    let mut releases: Vec<Release> = out
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1))
        .filter_map(|name| name.strip_prefix("refs/tags/"))
        .filter_map(Release::parse)
        .filter(Release::is_supported)
        .collect();
    releases.sort_by(|a, b| b.cmp(a));
    releases.dedup();
    releases
}

fn fetch(url: &str) -> Result<Vec<Release>> {
    let mut env = EnvBuilder::from_current();
    env.set("GIT_TERMINAL_PROMPT", "0");
    let mut cmd = env.command("git");
    cmd.args(["ls-remote", "--tags", "--refs", "--", url]);
    let out = Runner::new(None, false)?.output(&mut cmd)?;
    Ok(parse_ls_remote_tags(&out))
}

fn read_cache(home: &ZemHome, url: &str) -> Option<Cache> {
    fsutil::read_json::<Cache>(&home.zephyr_tags_cache_path())
        .ok()
        .flatten()
        .filter(|c| c.schema == CACHE_SCHEMA && c.url == url)
}

fn releases_of(cache: &Cache) -> Vec<Release> {
    let mut releases: Vec<Release> = cache
        .tags
        .iter()
        .filter_map(|t| Release::parse(t))
        .filter(Release::is_supported)
        .collect();
    releases.sort_by(|a, b| b.cmp(a));
    releases
}

/// Zephyr's releases, from the cache when it is less than a day old. When the remote cannot
/// be read, an older cache is used (with `stale` set); without one this is an error.
pub fn load(home: &ZemHome) -> Result<TagList> {
    load_with(home, false, fetch)
}

/// Like [`load`], but always asks the remote first (a fresh cache may miss a tag made today).
pub fn refresh(home: &ZemHome) -> Result<TagList> {
    load_with(home, true, fetch)
}

/// A cache from the future (a clock that was ahead) counts as outdated.
fn is_fresh(cache: &Cache, now: u64) -> bool {
    cache.fetched_at <= now && now - cache.fetched_at < MAX_AGE.as_secs()
}

fn load_with(
    home: &ZemHome,
    force: bool,
    fetch: impl Fn(&str) -> Result<Vec<Release>>,
) -> Result<TagList> {
    let url = normalize_git_url(&zephyr_url());
    let cached = read_cache(home, &url);
    if !force
        && let Some(cache) = &cached
        && is_fresh(cache, now())
    {
        return Ok(TagList {
            releases: releases_of(cache),
            stale: None,
            cached: true,
        });
    }
    match fetch(&url) {
        Ok(releases) => {
            let cache = Cache {
                schema: CACHE_SCHEMA,
                url,
                fetched_at: now(),
                tags: releases.iter().map(ToString::to_string).collect(),
            };
            // A cache that cannot be written only costs another ls-remote next time.
            let _ = fsutil::write_json(&home.zephyr_tags_cache_path(), &cache);
            Ok(TagList {
                releases,
                stale: None,
                cached: false,
            })
        }
        Err(err) => match cached {
            Some(cache) => {
                let days = now().saturating_sub(cache.fetched_at) / MAX_AGE.as_secs();
                Ok(TagList {
                    releases: releases_of(&cache),
                    stale: Some(format!(
                        "could not refresh Zephyr's release list; showing the one from {days} day(s) ago"
                    )),
                    cached: true,
                })
            }
            None => Err(ZemError::ReleaseListUnavailable {
                url,
                source: Box::new(err),
            }),
        },
    }
}

/// A version as `zem use` and friends accept it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spec {
    /// A tag or SHA, written as is.
    Exact(ZephyrVersion),
    /// The newest stable release with this major (and minor) version.
    Series {
        major: u32,
        minor: Option<u32>,
    },
    Latest,
}

impl Spec {
    pub fn parse(s: &str) -> Result<Self> {
        let s = s.trim();
        let invalid = || ZemError::VersionSpecInvalid {
            spec: s.to_string(),
        };
        if s == "latest" {
            return Ok(Spec::Latest);
        }
        if is_full_sha(s) {
            return Ok(Spec::Exact(ZephyrVersion::Commit(s.to_ascii_lowercase())));
        }
        let tag = if s.starts_with('v') {
            s.to_string()
        } else {
            format!("v{s}")
        };
        if let Some(release) = Release::parse(&tag) {
            return Ok(Spec::Exact(ZephyrVersion::Release(release)));
        }
        let parts: Vec<&str> = tag[1..].split('.').collect();
        // Like tags, no leading zeros (`04.2` is not `4.2`).
        let num = |p: &str| {
            super::number(p)
                .filter(|_| p == "0" || !p.starts_with('0'))
                .ok_or_else(invalid)
        };
        let (major, minor) = match parts.as_slice() {
            [major] => (num(major)?, None),
            [major, minor] => (num(major)?, Some(num(minor)?)),
            _ => return Err(invalid()),
        };
        if major < super::MIN_ZEPHYR_MAJOR {
            return Err(ZemError::VersionTooOld {
                version: Spec::Series { major, minor }.to_string(),
            });
        }
        Ok(Spec::Series { major, minor })
    }

    /// The exact version, if it can be known without the release list.
    pub fn exact(&self) -> Option<&ZephyrVersion> {
        match self {
            Spec::Exact(v) => Some(v),
            _ => None,
        }
    }

    /// Picks the version from `releases` (newest first). An exact tag must be one of them.
    pub fn pick(&self, releases: &[Release]) -> Result<ZephyrVersion> {
        let unknown = || ZemError::VersionUnknown {
            spec: self.to_string(),
        };
        match self {
            Spec::Exact(ZephyrVersion::Release(r)) => {
                ZephyrVersion::Release(*r).ensure_supported()?;
                releases
                    .contains(r)
                    .then_some(ZephyrVersion::Release(*r))
                    .ok_or_else(unknown)
            }
            Spec::Exact(commit) => Ok(commit.clone()),
            Spec::Series { major, minor } => releases
                .iter()
                .filter(|r| r.is_stable() && r.major == *major)
                .find(|r| minor.is_none_or(|m| r.minor == m))
                .map(|r| ZephyrVersion::Release(*r))
                .ok_or_else(unknown),
            Spec::Latest => releases
                .iter()
                .find(|r| r.is_stable())
                .map(|r| ZephyrVersion::Release(*r))
                .ok_or_else(unknown),
        }
    }
}

impl std::fmt::Display for Spec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Spec::Exact(v) => v.fmt(f),
            Spec::Series { major, minor: None } => write!(f, "v{major}"),
            Spec::Series {
                major,
                minor: Some(minor),
            } => write!(f, "v{major}.{minor}"),
            Spec::Latest => f.write_str("latest"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "413b789deb391d3a37d06b463288a5fe765ee57e";

    fn releases(tags: &[&str]) -> Vec<Release> {
        let mut v: Vec<Release> = tags.iter().map(|t| Release::parse(t).unwrap()).collect();
        v.sort_by(|a, b| b.cmp(a));
        v
    }

    #[test]
    fn ls_remote_keeps_supported_release_tags_newest_first() {
        let out = format!(
            "{A}\trefs/tags/v3.7.0\n{A}\trefs/tags/v4.1.0\n{A}\trefs/tags/v4.2.0-rc1\n\
             {A}\trefs/tags/v4.2.0\n{A}\trefs/tags/zephyr-v2.0.0\n{A}\trefs/tags/v4.2-branch\n"
        );
        let names: Vec<String> = parse_ls_remote_tags(&out)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(names, ["v4.2.0", "v4.2.0-rc1", "v4.1.0"]);
    }

    fn seed(home: &ZemHome, fetched_at: u64, tags: &[&str]) {
        let cache = Cache {
            schema: CACHE_SCHEMA,
            url: normalize_git_url(&zephyr_url()),
            fetched_at,
            tags: tags.iter().map(|t| t.to_string()).collect(),
        };
        fsutil::write_json(&home.zephyr_tags_cache_path(), &cache).unwrap();
    }

    fn offline(_: &str) -> Result<Vec<Release>> {
        Err(ZemError::CommandNotFound("git".into()))
    }

    #[test]
    fn cache_freshness_refresh_and_offline_fallbacks() {
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().to_path_buf());
        let online = |_: &str| Ok(releases(&["v4.3.0", "v4.2.0"]));

        // No cache and no network.
        assert!(matches!(
            load_with(&home, false, offline),
            Err(ZemError::ReleaseListUnavailable { .. })
        ));
        // A fresh cache is used without asking the remote...
        seed(&home, now(), &["v4.2.0"]);
        let list = load_with(&home, false, |_: &str| panic!("fetched")).unwrap();
        assert!(list.cached && list.stale.is_none());
        // ...unless forced, which also rewrites it.
        let list = load_with(&home, true, online).unwrap();
        assert!(!list.cached && list.releases.len() == 2);
        assert_eq!(
            read_cache(&home, &normalize_git_url(&zephyr_url()))
                .unwrap()
                .tags
                .len(),
            2
        );
        // An old cache is refreshed, and used with a warning when that fails.
        seed(&home, 0, &["v4.2.0"]);
        let list = load_with(&home, false, offline).unwrap();
        assert!(list.stale.is_some());
        assert_eq!(list.releases.len(), 1);
        // A cache from the future is not fresh.
        seed(&home, now() + 3600, &["v4.2.0"]);
        assert!(!load_with(&home, false, online).unwrap().cached);
    }

    #[test]
    fn series_are_checked_like_tags() {
        assert!(matches!(
            Spec::parse("3.7"),
            Err(ZemError::VersionTooOld { .. })
        ));
        assert!(matches!(
            Spec::parse("04.2"),
            Err(ZemError::VersionSpecInvalid { .. })
        ));
        assert!(matches!(
            Spec::parse("4.0"),
            Ok(Spec::Series {
                major: 4,
                minor: Some(0)
            })
        ));
    }

    #[test]
    fn specs() {
        let list = releases(&["v4.0.0", "v4.1.0", "v4.2.0", "v4.2.1", "v4.3.0-rc1"]);
        let pick = |s: &str| {
            Spec::parse(s)
                .and_then(|spec| spec.pick(&list))
                .map(|v| v.to_string())
        };
        assert_eq!(pick("4.2").unwrap(), "v4.2.1");
        assert_eq!(pick("v4.2").unwrap(), "v4.2.1");
        assert_eq!(pick("4").unwrap(), "v4.2.1");
        assert_eq!(pick("latest").unwrap(), "v4.2.1");
        assert_eq!(pick("4.2.0").unwrap(), "v4.2.0");
        assert_eq!(pick("v4.3.0-rc1").unwrap(), "v4.3.0-rc1");
        assert_eq!(pick(A).unwrap(), A);
        assert!(matches!(pick("4.3"), Err(ZemError::VersionUnknown { .. })));
        assert!(matches!(
            pick("v4.9.0"),
            Err(ZemError::VersionUnknown { .. })
        ));
        assert!(matches!(
            pick("v3.7.0"),
            Err(ZemError::VersionTooOld { .. })
        ));
        for bad in ["main", "4.x", "", "v4.2.0.1", &A[..12]] {
            assert!(
                matches!(Spec::parse(bad), Err(ZemError::VersionSpecInvalid { .. })),
                "{bad}"
            );
        }
    }

    #[test]
    fn exact_specs_need_no_list() {
        assert_eq!(
            Spec::parse("4.2.0")
                .unwrap()
                .exact()
                .map(ToString::to_string),
            Some("v4.2.0".to_string())
        );
        assert_eq!(Spec::parse("4.2").unwrap().exact(), None);
    }

    #[test]
    fn fresh_cache_is_used_without_the_network() {
        let tmp = tempfile::tempdir().unwrap();
        let home = ZemHome::new(tmp.path().to_path_buf());
        let cache = Cache {
            schema: CACHE_SCHEMA,
            url: normalize_git_url(&zephyr_url()),
            fetched_at: now(),
            tags: vec!["v4.1.0".into(), "v4.2.0".into()],
        };
        fsutil::write_json(&home.zephyr_tags_cache_path(), &cache).unwrap();
        let list = load(&home).unwrap();
        assert_eq!(list.releases, releases(&["v4.1.0", "v4.2.0"]));
        assert_eq!(list.stale, None);
    }
}
