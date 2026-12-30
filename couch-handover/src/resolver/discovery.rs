use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::Found;
use super::metadata::head;
use crate::adapters::antigravity::StorageRoot;
use crate::adapters::claude;
use crate::cli::Provider;
use crate::model::SessionHead;
use crate::snapshot;

pub(super) fn claude_root() -> Option<PathBuf> {
    let configured = env::var_os("CLAUDE_CONFIG_DIR").filter(|path| !path.is_empty());
    let directory = configured
        .map(PathBuf::from)
        .or_else(|| Some(env::home_dir()?.join(".claude")))?;
    Some(directory.join("projects"))
}

pub(super) fn codex_roots() -> Vec<PathBuf> {
    let configured = env::var_os("CODEX_HOME").filter(|path| !path.is_empty());
    let directory = configured
        .map(PathBuf::from)
        .or_else(|| Some(env::home_dir()?.join(".codex")));
    let directories = directory.into_iter();
    directories
        .flat_map(|directory| ["sessions", "archived_sessions"].map(|name| directory.join(name)))
        .collect()
}

pub(super) fn root_directory(root: StorageRoot) -> Option<PathBuf> {
    let directory = env::home_dir()?.join(root.directory());
    directory.is_dir().then_some(directory)
}

pub(super) fn claude_sessions() -> Vec<Found> {
    let mut found = Vec::new();
    for project in claude_root().iter().flat_map(|root| children(root)) {
        for path in children(&project) {
            if is_transcript(&path, &[".jsonl"]) {
                found.push(session_in(Provider::Claude, path));
                continue;
            }
            for path in children(&path.join("subagents")) {
                if is_transcript(&path, &[".jsonl"]) {
                    let mut session = session_in(Provider::Claude, path);
                    session.head.is_child = true;
                    found.push(session);
                }
            }
        }
    }
    found
}

pub(super) fn codex_sessions() -> Vec<Found> {
    let mut directories = codex_roots();
    let mut by_id: BTreeMap<String, Vec<Found>> = BTreeMap::new();
    while let Some(directory) = directories.pop() {
        for path in children(&directory) {
            if is_transcript(&path, &[".jsonl", ".jsonl.zst"]) {
                let session = session_in(Provider::Codex, path);
                let same = by_id.entry(session.head.session_id.clone());
                same.or_default().push(session);
            } else if path.is_dir() && !path.is_symlink() {
                directories.push(path);
            }
        }
    }

    let mut found = Vec::new();
    for mut sessions in by_id.into_values() {
        sessions.sort_by_cached_key(|session| (session.head.is_rewind, session.files.clone()));
        let is_linked = sessions
            .iter()
            .skip(1)
            .all(|session| session.head.is_rewind);
        if !is_linked || sessions.iter().any(|session| !session.is_readable) {
            found.extend(sessions);
            continue;
        }
        let mut segments = sessions.into_iter();
        if let Some(mut first) = segments.next() {
            first
                .files
                .extend(segments.flat_map(|segment| segment.files));
            found.push(first);
        }
    }
    found
}

fn session_in(provider: Provider, path: PathBuf) -> Found {
    let mut head = head(provider, &path);
    // A copied prefix can be larger than the discovery window. The file name
    // is only a hint to look further, never evidence of the child's identity.
    if provider == Provider::Claude
        && let Some(first) = &mut head
        && !first.is_child
        && path
            .file_stem()
            .is_some_and(|name| name != first.session_id.as_str())
        && let Ok(source) = snapshot::read_source(&path, true)
        && let Some(id) = claude::session_id(&source)
        && id != first.session_id
    {
        first.cwd = source
            .rows
            .iter()
            .filter(|row| row.value.get("sessionId").and_then(|v| v.as_str()) == Some(&id))
            .find_map(|row| claude::recorded_cwd(&row.value))
            .map(str::to_owned);
        first.session_id = id;
    }
    let is_readable = head.is_some();
    let named = || SessionHead {
        session_id: named_id(&path),
        ..SessionHead::default()
    };
    Found {
        provider,
        root: None,
        head: head.unwrap_or_else(named),
        files: vec![path],
        is_readable,
    }
}

fn named_id(path: &Path) -> String {
    static STEM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:agent-|rollout-[0-9-]{10}T[0-9-]{8}-)?(.*?)\.jsonl(?:\.zst)?$")
            .expect("the file name pattern compiles")
    });
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let id = STEM.captures(&name).and_then(|captures| captures.get(1));
    id.map_or_else(String::new, |id| id.as_str().to_owned())
}

pub(super) fn children(directory: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(directory).into_iter().flatten().flatten();
    let mut paths: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
    paths.sort();
    paths
}

fn is_transcript(path: &Path, endings: &[&str]) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    endings.iter().any(|ending| name.ends_with(ending)) && path.is_file()
}
