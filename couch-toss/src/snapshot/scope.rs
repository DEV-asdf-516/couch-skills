use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use couch_handover::model::Error;
use serde::{Deserialize, Serialize};

use super::git::Git;
use super::{changes, nothing_to_review};
use crate::protocol::is_repository_path;

const WHOLE_REPOSITORY: &str = ".";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub root: PathBuf,
    pub base: String,
    pub goal: String,
    pub criteria: Vec<String>,
    pub paths: Vec<String>,
    pub checks: Vec<ScopeCheck>,
    pub leaves_out_config: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeCheck {
    pub name: String,
    pub command: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeInput {
    pub goal: String,
    pub criteria: Vec<String>,
    pub paths: Vec<String>,
    pub checks: Vec<ScopeCheck>,
    #[serde(default)]
    pub base: Option<String>,
}

impl Scope {
    pub fn confirm(root: &Path, input: ScopeInput, leaves_out_config: bool) -> Result<Self, Error> {
        if input.goal.trim().is_empty() {
            return Err(invalid_scope("goal is empty"));
        }
        if input.criteria.is_empty() || input.criteria.iter().any(|text| text.trim().is_empty()) {
            return Err(invalid_scope(
                "criteria needs at least one text and no empty one",
            ));
        }
        let is_path = |path: &String| path == WHOLE_REPOSITORY || is_repository_path(path);
        if input.paths.is_empty() || !input.paths.iter().all(is_path) {
            return Err(invalid_scope(
                "paths needs files or directories relative to the repository",
            ));
        }
        let mut names = BTreeSet::new();
        for check in &input.checks {
            if !is_check_name(&check.name) || !names.insert(&check.name) {
                return Err(invalid_scope(
                    "a check name is repeated or has other characters than letters, digits, - and _",
                ));
            }
            if check.command.first().is_none_or(String::is_empty) {
                return Err(invalid_scope("a check has no command"));
            }
        }
        let base = find_base(root, input.base.as_deref())?;
        if leaves_out_config && input.base.is_some() && base != find_base(root, None)? {
            return Err(invalid_scope(
                "a session without earlier work reviews against the default base",
            ));
        }
        let scope = Self {
            base,
            root: root.to_owned(),
            goal: input.goal,
            criteria: input.criteria,
            paths: input.paths,
            checks: input.checks,
            leaves_out_config,
        };
        let changed = changed_paths(root, &scope.base, leaves_out_config)?;
        if !changed.iter().any(|path| scope.contains(path)) {
            return Err(nothing_to_review());
        }
        if leaves_out_config && !changed.iter().all(|path| scope.contains(path)) {
            return Err(invalid_scope(
                "paths has to hold every listed change of a session without earlier work",
            ));
        }
        Ok(scope)
    }

    pub(super) fn contains(&self, path: &str) -> bool {
        self.paths.iter().any(|included| {
            let included = included.as_str();
            included == WHOLE_REPOSITORY
                || path
                    .strip_prefix(included)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    }
}

pub fn find_base(root: &Path, named: Option<&str>) -> Result<String, Error> {
    let git = Git::reading(root);
    if let Some(named) = named {
        return git
            .commit(named)
            .ok_or_else(|| Error::selection("BASE_NOT_FOUND", "the named base is not a commit"));
    }
    let remotes = git.lines(&["remote"])?;
    let remote = remotes
        .iter()
        .find(|name| *name == "origin")
        .or(remotes.first());
    let candidates = match remote {
        Some(remote) => ["HEAD", "main", "master"]
            .map(|branch| format!("refs/remotes/{remote}/{branch}"))
            .to_vec(),
        None => {
            let configured = git.lines(&["config", "--get", "init.defaultBranch"]);
            let configured = configured.unwrap_or_default();
            configured
                .iter()
                .map(String::as_str)
                .chain(["main", "master"])
                .map(|branch| format!("refs/heads/{branch}"))
                .collect()
        }
    };
    let default_branch = candidates.iter().find_map(|name| git.commit(name));
    let base = default_branch
        .and_then(|branch| git.lines(&["merge-base", &branch, "HEAD"]).ok())
        .and_then(|lines| lines.into_iter().next());
    base.ok_or_else(|| {
        Error::selection(
            "BASE_NOT_FOUND",
            "no common commit with a default branch was found; name the base",
        )
    })
}

pub fn changed_paths(
    root: &Path,
    base: &str,
    leaves_out_config: bool,
) -> Result<Vec<String>, Error> {
    Ok(changes(root, base, leaves_out_config)?
        .into_keys()
        .collect())
}

fn is_check_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn invalid_scope(problem: &str) -> Error {
    Error::usage("INVALID_SCOPE", problem)
}
