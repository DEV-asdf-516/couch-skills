use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::{Seek, Write};
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use couch_handover::model::Error;
use serde::{Deserialize, Serialize};

use crate::config;
use crate::protocol::is_repository_path;
use crate::store;

const SCOPE_FILE: &str = "scope.json";
const OBJECTS: &str = "objects";
const WHOLE_REPOSITORY: &str = ".";
const MOST_REBUILDS: usize = 3;

const SYMLINK: &str = "120000";
const SUBMODULE: &str = "160000";
const PLAIN_FILE: &str = "100644";
const ABSENT: &str = "000000";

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodeState {
    pub tree: String,
    pub out_of_scope: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct Trees<'a> {
    pub root: &'a Path,
    pub objects: &'a Path,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub mode: String,
    pub object: String,
}

impl Entry {
    pub fn is_file(&self) -> bool {
        self.mode.starts_with("100")
    }

    pub fn is_symlink(&self) -> bool {
        self.mode == SYMLINK
    }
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

    fn contains(&self, path: &str) -> bool {
        self.paths.iter().any(|included| {
            let included = included.as_str();
            included == WHOLE_REPOSITORY
                || path
                    .strip_prefix(included)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    }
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

impl Trees<'_> {
    pub fn patch(&self, from: &str, to: &str) -> Result<Vec<u8>, Error> {
        let git = Git::writing(self.root, self.objects)?;
        let patch = git.run(
            &[
                "diff-tree",
                "-r",
                "-p",
                "-M",
                "-U3",
                "--binary",
                "--full-index",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                from,
                to,
            ],
            None,
        )?;
        git.run(&["read-tree", from], None)?;
        if !patch.is_empty() {
            git.run(
                &[
                    "apply",
                    "--cached",
                    "--whitespace=nowarn",
                    "--no-ignore-whitespace",
                    "-",
                ],
                Some(&patch),
            )?;
        }
        if git.write_tree()? != git.tree(to)? {
            return Err(Error::source(
                "PATCH_NOT_VERIFIED",
                "the patch does not reproduce the code state",
            ));
        }
        Ok(patch)
    }

    pub fn holds(&self, tree: &str) -> Result<bool, Error> {
        if !self.objects.is_dir() {
            return Ok(false);
        }
        Ok(Git::writing(self.root, self.objects)?.tree(tree).is_ok())
    }

    pub fn changed_files(&self, from: &str, to: &str) -> Result<Vec<(String, Entry)>, Error> {
        let git = Git::writing(self.root, self.objects)?;
        let changes = git.run(
            &["diff-tree", "-r", "-z", "--raw", "--no-renames", from, to],
            None,
        )?;
        let changes = raw_changes(&changes)?.into_iter();
        let files = changes.filter(|change| change.new_mode != ABSENT);
        Ok(files
            .map(|change| {
                let entry = Entry {
                    mode: change.new_mode,
                    object: change.new_object,
                };
                (change.path, entry)
            })
            .collect())
    }

    pub fn tree_without(&self, from: &str, to: &str, paths: &[String]) -> Result<String, Error> {
        let git = Git::writing(self.root, self.objects)?;
        git.run(&["read-tree", to], None)?;
        let mut input = Vec::new();
        for path in paths {
            let (mode, object) = match (self.entry(from, path)?, self.entry(to, path)?) {
                (Some(old), Some(new))
                    if old.is_file() && new.is_file() && old.mode != new.mode =>
                {
                    (new.mode, old.object)
                }
                (Some(old), Some(new)) if new.is_file() && !old.is_file() => {
                    let empty = git.run(&["hash-object", "-w", "--stdin"], Some(&[]))?;
                    (new.mode, String::from_utf8_lossy(&empty).trim().to_owned())
                }
                (Some(old), _) => (old.mode, old.object),
                (None, Some(new)) if new.is_file() && new.mode != PLAIN_FILE => {
                    let empty = git.run(&["hash-object", "-w", "--stdin"], Some(&[]))?;
                    (new.mode, String::from_utf8_lossy(&empty).trim().to_owned())
                }
                (None, _) => ("0".to_owned(), "0".repeat(to.len())),
            };
            write!(input, "{mode} {object}\t{path}\0").map_err(|_| failed("update-index"))?;
        }
        git.run(
            &["update-index", "--add", "--replace", "-z", "--index-info"],
            Some(&input),
        )?;
        git.write_tree()
    }

    pub fn entry(&self, tree: &str, path: &str) -> Result<Option<Entry>, Error> {
        let git = Git::writing(self.root, self.objects)?;
        let listed = git.run(&["ls-tree", "-z", "--full-tree", tree, "--", path], None)?;
        for line in fields(&listed)? {
            let Some((head, name)) = line.split_once('\t') else {
                return Err(failed("ls-tree"));
            };
            let mut head = head.split(' ');
            if let (true, Some(mode), Some(object)) = (name == path, head.next(), head.nth(1)) {
                return Ok(Some(Entry {
                    mode: mode.to_owned(),
                    object: object.to_owned(),
                }));
            }
        }
        Ok(None)
    }

    pub fn blob(&self, entry: &Entry) -> Result<Vec<u8>, Error> {
        Git::writing(self.root, self.objects)?.run(&["cat-file", "blob", &entry.object], None)
    }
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

struct Git<'a> {
    root: &'a Path,
    private: Option<Private<'a>>,
}

struct Private<'a> {
    objects: &'a Path,
    alternates: OsString,
    directory: tempfile::TempDir,
}

impl<'a> Git<'a> {
    fn reading(root: &'a Path) -> Self {
        Self {
            root,
            private: None,
        }
    }

    fn writing(root: &'a Path, objects: &'a Path) -> Result<Self, Error> {
        let mut shared = Self::reading(root).run(
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "objects",
            ],
            None,
        )?;
        shared.pop();
        let mut alternates = vec![b'"'];
        for byte in shared {
            if matches!(byte, b'"' | b'\\') {
                alternates.push(b'\\');
            }
            alternates.push(byte);
        }
        alternates.push(b'"');
        let directory = tempfile::tempdir_in(objects)
            .map_err(|_| Error::output("OUTPUT_FAILED", "the run directory is not writable"))?;
        Ok(Self {
            root,
            private: Some(Private {
                objects,
                alternates: OsString::from_vec(alternates),
                directory,
            }),
        })
    }

    fn run(&self, arguments: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>, Error> {
        let failed = || failed(arguments[0]);
        let mut command = Command::new("git");
        command
            .args(["--literal-pathspecs", "-c", "core.hooksPath=/dev/null"])
            .args(["-c", "core.fsmonitor=false", "-c", "core.safecrlf=false"])
            .args(["-c", "core.quotepath=false"])
            .args(arguments)
            .current_dir(self.root)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        if let Some(private) = &self.private {
            command
                .env("GIT_INDEX_FILE", private.directory.path().join("index"))
                .env("GIT_OBJECT_DIRECTORY", private.objects)
                .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &private.alternates);
            if let Some(input) = input {
                let mut file =
                    tempfile::tempfile_in(private.directory.path()).map_err(|_| failed())?;
                file.write_all(input)
                    .and_then(|()| file.rewind())
                    .map_err(|_| failed())?;
                command.stdin(file);
            }
        }
        let output = command
            .output()
            .map_err(|_| Error::source("GIT_NOT_FOUND", "the git program did not start"))?;
        if !output.status.success() {
            return Err(failed());
        }
        Ok(output.stdout)
    }

    fn lines(&self, arguments: &[&str]) -> Result<Vec<String>, Error> {
        let output = self.run(arguments, None)?;
        let text = String::from_utf8_lossy(&output);
        Ok(text.lines().map(str::to_owned).collect())
    }

    fn commit(&self, name: &str) -> Option<String> {
        let name = format!("{name}^{{commit}}");
        let arguments = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &name,
        ];
        self.lines(&arguments).ok()?.into_iter().next()
    }

    fn tree(&self, name: &str) -> Result<String, Error> {
        let name = format!("{name}^{{tree}}");
        let lines = self.lines(&["rev-parse", "--verify", "--quiet", &name])?;
        lines.into_iter().next().ok_or_else(|| failed("rev-parse"))
    }

    fn write_tree(&self) -> Result<String, Error> {
        let lines = self.lines(&["write-tree"])?;
        lines.into_iter().next().ok_or_else(|| failed("write-tree"))
    }
}

fn is_check_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub(crate) fn nothing_to_review() -> Error {
    Error::selection("NOTHING_TO_REVIEW", "the scope holds no change")
}

fn invalid_scope(problem: &str) -> Error {
    Error::usage("INVALID_SCOPE", problem)
}

fn failed(command: &str) -> Error {
    Error::source("GIT_FAILED", format!("git {command} failed"))
}
