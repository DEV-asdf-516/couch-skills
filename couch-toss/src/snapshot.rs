mod git;
mod scope;
mod trees;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use couch_handover::model::Error;
use serde::{Deserialize, Serialize};

use crate::config;
use crate::store;

use git::{Git, failed};
pub use scope::{Scope, ScopeCheck, ScopeInput, changed_paths, find_base};
pub use trees::{Entry, Trees};

const SCOPE_FILE: &str = "scope.json";
const OBJECTS: &str = "objects";
const MOST_REBUILDS: usize = 3;

const SYMLINK: &str = "120000";
const SUBMODULE: &str = "160000";
const PLAIN_FILE: &str = "100644";
const ABSENT: &str = "000000";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodeState {
    pub tree: String,
    pub out_of_scope: Vec<String>,
}

pub fn scope_file(run_id: &str) -> String {
    run_path(run_id, SCOPE_FILE)
}

pub fn objects_directory(run_directory: &Path) -> PathBuf {
    run_directory.join(OBJECTS)
}

pub(crate) fn run_path(run_id: &str, name: &str) -> String {
    let state = store::run_file(run_id);
    let path = Path::new(&state).with_file_name(name);
    path.to_string_lossy().into_owned()
}

pub fn capture(scope: &Scope, objects: &Path) -> Result<CodeState, Error> {
    store::create_directory(objects)?;
    let mut state = build(scope, objects)?;
    for _ in 0..MOST_REBUILDS {
        let next = build(scope, objects)?;
        if next == state {
            return Ok(state);
        }
        state = next;
    }
    Err(Error::source(
        "CODE_STATE_UNSTABLE",
        "files keep changing while the code state is built",
    ))
}

fn build(scope: &Scope, objects: &Path) -> Result<CodeState, Error> {
    let mut out_of_scope = Vec::new();
    let mut present = Vec::new();
    let mut absent = Vec::new();
    for (path, is_submodule) in changes(&scope.root, &scope.base, scope.leaves_out_config)? {
        if !scope.contains(&path) {
            out_of_scope.push(path);
            continue;
        }
        if is_submodule {
            return Err(Error::source(
                "UNSUPPORTED_CHANGE",
                format!("{path} is a submodule or a nested repository"),
            ));
        }
        match is_in_worktree(&scope.root, &path) {
            true => present.push(path),
            false => absent.push(path),
        }
    }

    let git = Git::writing(&scope.root, objects)?;
    git.run(&["read-tree", &scope.base], None)?;
    for (option, paths) in [("--force-remove", absent), ("--replace", present)] {
        let mut input = Vec::new();
        for path in paths {
            input.extend_from_slice(path.as_bytes());
            input.push(0);
        }
        git.run(
            &["update-index", "--add", option, "-z", "--stdin"],
            Some(&input),
        )?;
    }
    Ok(CodeState {
        tree: git.write_tree()?,
        out_of_scope,
    })
}

fn is_in_worktree(root: &Path, path: &str) -> bool {
    let full = root.join(path);
    let is_below_symlink = full
        .ancestors()
        .skip(1)
        .take_while(|parent| *parent != root)
        .any(Path::is_symlink);
    !is_below_symlink && fs::symlink_metadata(&full).is_ok_and(|metadata| !metadata.is_dir())
}

fn changes(
    root: &Path,
    base: &str,
    leaves_out_config: bool,
) -> Result<BTreeMap<String, bool>, Error> {
    let git = Git::reading(root);
    let tracked = git.run(
        &[
            "diff",
            "--raw",
            "-z",
            "--no-renames",
            "--no-relative",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=none",
            base,
            "--",
        ],
        None,
    )?;
    let untracked = git.run(&["ls-files", "--others", "--exclude-standard", "-z"], None)?;
    let mut changes = BTreeMap::new();
    for change in raw_changes(&tracked)? {
        let is_submodule = change.old_mode == SUBMODULE || change.new_mode == SUBMODULE;
        changes.insert(change.path, is_submodule);
    }
    for path in fields(&untracked)? {
        match path.strip_suffix('/') {
            Some(nested) => changes.insert(nested.to_owned(), true),
            None => changes.insert(path.to_owned(), false),
        };
    }
    if leaves_out_config {
        changes.remove(config::PATH);
    }
    Ok(changes)
}

struct Change {
    old_mode: String,
    new_mode: String,
    new_object: String,
    path: String,
}

fn raw_changes(output: &[u8]) -> Result<Vec<Change>, Error> {
    let fields = fields(output)?;
    let mut changes = Vec::new();
    for pair in fields.chunks(2) {
        let [head, path] = pair else {
            return Err(failed("diff"));
        };
        let head: Vec<_> = head.trim_start_matches(':').split(' ').collect();
        let [old_mode, new_mode, _, new_object, _] = head[..] else {
            return Err(failed("diff"));
        };
        changes.push(Change {
            old_mode: old_mode.to_owned(),
            new_mode: new_mode.to_owned(),
            new_object: new_object.to_owned(),
            path: (*path).to_owned(),
        });
    }
    Ok(changes)
}

fn fields(output: &[u8]) -> Result<Vec<&str>, Error> {
    let text = std::str::from_utf8(output).map_err(|_| {
        Error::source(
            "UNSUPPORTED_CHANGE",
            "the name of a changed file is not valid UTF-8",
        )
    })?;
    Ok(text.split_terminator('\0').collect())
}

pub(crate) fn nothing_to_review() -> Error {
    Error::selection("NOTHING_TO_REVIEW", "the scope holds no change")
}
