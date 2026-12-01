//! Consent for binary blobs. Fetching a module's blobs means accepting their licenses, which
//! is asked at sync time and never stored: not in zem.toml, not in zem.lock. Blobs that are
//! already present are not fetched again, so they are not asked about either.

use std::path::PathBuf;

use crate::error::Result;
use crate::manifest::module_yml::ZephyrModule;

/// A module whose blobs are not in the workspace yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The west project, as west.yml names it.
    pub project: String,
    /// The module name `west blobs fetch` takes.
    pub module: String,
    pub licenses: Vec<PathBuf>,
    pub description: Option<String>,
}

impl Candidate {
    pub fn new(m: &ZephyrModule) -> Self {
        Candidate {
            project: m.project.clone(),
            module: m.name.clone(),
            licenses: m.blob_licenses.clone(),
            description: m.blob_description.clone(),
        }
    }
}

/// What `zem sync --accept-blobs[=MODULE,...]` accepts, without asking.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Accept {
    #[default]
    Nothing,
    All,
    /// Project or module names.
    Named(Vec<String>),
}

impl Accept {
    /// From the flag's values: absent, bare, or a list.
    pub fn from_flag(values: Option<Vec<String>>) -> Self {
        match values {
            None => Accept::Nothing,
            Some(v) if v.is_empty() => Accept::All,
            Some(v) => Accept::Named(v),
        }
    }

    fn covers(&self, c: &Candidate) -> bool {
        match self {
            Accept::Nothing => false,
            Accept::All => true,
            Accept::Named(names) => names.iter().any(|n| *n == c.project || *n == c.module),
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Decision {
    pub accepted: Vec<Candidate>,
    pub declined: Vec<Candidate>,
}

pub type Ask<'a> = dyn FnMut(&Candidate) -> Result<bool> + 'a;

/// `ask` is `None` when there is nobody to ask (no terminal): what the flag does not cover is
/// declined, never fetched.
pub fn decide(
    candidates: Vec<Candidate>,
    accept: &Accept,
    mut ask: Option<&mut Ask>,
) -> Result<Decision> {
    let mut decision = Decision::default();
    for c in candidates {
        let yes = if accept.covers(&c) {
            true
        } else if let Some(ask) = ask.as_mut() {
            ask(&c)?
        } else {
            false
        };
        if yes {
            decision.accepted.push(c);
        } else {
            decision.declined.push(c);
        }
    }
    Ok(decision)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(project: &str, module: &str) -> Candidate {
        Candidate {
            project: project.into(),
            module: module.into(),
            licenses: Vec::new(),
            description: None,
        }
    }

    fn names(v: &[Candidate]) -> Vec<&str> {
        v.iter().map(|c| c.project.as_str()).collect()
    }

    #[test]
    fn without_a_terminal_or_flag_nothing_is_accepted() {
        let d = decide(vec![cand("a", "a")], &Accept::Nothing, None).unwrap();
        assert!(d.accepted.is_empty());
        assert_eq!(names(&d.declined), ["a"]);
    }

    #[test]
    fn the_flag_accepts_without_asking() {
        let mut asked = false;
        let mut ask = |_: &Candidate| {
            asked = true;
            Ok(false)
        };
        let all = decide(
            vec![cand("a", "a"), cand("b", "b")],
            &Accept::All,
            Some(&mut ask),
        )
        .unwrap();
        assert_eq!(names(&all.accepted), ["a", "b"]);
        assert!(!asked);
    }

    #[test]
    fn named_accepts_by_project_or_module_name_and_the_rest_is_declined() {
        let accept = Accept::Named(vec!["proj_a".into(), "mod_b".into()]);
        let d = decide(
            vec![cand("proj_a", "x"), cand("y", "mod_b"), cand("c", "c")],
            &accept,
            None,
        )
        .unwrap();
        assert_eq!(names(&d.accepted), ["proj_a", "y"]);
        assert_eq!(names(&d.declined), ["c"]);
    }

    #[test]
    fn each_module_is_asked_separately() {
        let mut ask = |c: &Candidate| Ok(c.project == "b");
        let d = decide(
            vec![cand("a", "a"), cand("b", "b")],
            &Accept::Nothing,
            Some(&mut ask),
        )
        .unwrap();
        assert_eq!(names(&d.accepted), ["b"]);
        assert_eq!(names(&d.declined), ["a"]);
    }

    #[test]
    fn names_that_do_not_match_fall_through_to_the_prompt() {
        let mut ask = |c: &Candidate| Ok(c.project == "b");
        let accept = Accept::Named(vec!["a".into()]);
        let d = decide(
            vec![cand("a", "a"), cand("b", "b"), cand("c", "c")],
            &accept,
            Some(&mut ask),
        )
        .unwrap();
        assert_eq!(names(&d.accepted), ["a", "b"]);
        assert_eq!(names(&d.declined), ["c"]);
    }

    #[test]
    fn a_failed_prompt_aborts_before_anything_is_accepted() {
        let mut ask = |_: &Candidate| Err(crate::error::ZemError::CommandNotFound("prompt".into()));
        let r = decide(vec![cand("a", "a")], &Accept::Nothing, Some(&mut ask));
        assert!(r.is_err());
    }

    #[test]
    fn flag_values() {
        assert_eq!(Accept::from_flag(None), Accept::Nothing);
        assert_eq!(Accept::from_flag(Some(vec![])), Accept::All);
        assert_eq!(
            Accept::from_flag(Some(vec!["a".into()])),
            Accept::Named(vec!["a".into()])
        );
    }
}
