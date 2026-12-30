use std::collections::HashSet;
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::discovery::{claude_root, codex_roots};
use super::{Found, Record, Resolved, Scope, find_one, mismatch, normalized, read};
use crate::adapters::antigravity::{self, Location};
use crate::adapters::{claude, codex};
use crate::cli::{Options, Provider};
use crate::model::Error;

const POINTERS: [(Provider, &str); 3] = [
    (Provider::Claude, "CLAUDE_CODE_SESSION_ID"),
    (Provider::Codex, "CODEX_THREAD_ID"),
    (Provider::Antigravity, "ANTIGRAVITY_CONVERSATION_ID"),
];

pub(super) fn resolve_current(options: &Options, scope: &Scope) -> Result<Resolved, Error> {
    if options.hook_stdin {
        let input = io::read_to_string(io::stdin()).map_err(|_| invalid_hook())?;
        let hook = Hook::parse(&input).ok_or_else(invalid_hook)?;
        return hook.resolve(scope, options.allow_partial);
    }

    let recorded = POINTERS.iter().filter_map(|(provider, name)| {
        let id = env::var(name).ok().filter(|id| !id.is_empty())?;
        scope
            .providers
            .contains(provider)
            .then_some((*provider, id))
    });
    let pointers: Vec<(Provider, String)> = recorded.collect();
    let [(provider, id)] = &pointers[..] else {
        return Err(if pointers.is_empty() {
            Error::selection(
                "NO_CURRENT_SESSION",
                "no current session is recorded; use --session, --input or --latest",
            )
        } else {
            Error::selection(
                "AMBIGUOUS_POINTER",
                "several current sessions are recorded; name one with --provider",
            )
        });
    };
    if *provider == Provider::Antigravity {
        return Err(Error::selection(
            "POINTER_UNVERIFIED",
            "an Antigravity id alone does not prove the current session; use --session, --input or --hook-stdin",
        ));
    }

    let scope = Scope::of(Some(*provider), None, None)?;
    let session = find_one(&scope, id).map_err(|error| match error.code {
        "SESSION_NOT_FOUND" => mismatch("no transcript holds the session id"),
        _ => error,
    })?;
    let resolved = read(session, options.allow_partial)?;
    let current = env::current_dir().map_err(|_| mismatch("the working directory is not known"))?;
    let current = normalized(&current);
    if !resolved
        .recorded_cwds(id)
        .any(|cwd| current.starts_with(cwd))
    {
        return Err(mismatch(
            "the session did not record this working directory",
        ));
    }
    Ok(resolved)
}

impl Resolved {
    fn recorded_cwds(&self, session: &str) -> impl Iterator<Item = PathBuf> {
        let recorded_cwd = match self.provider {
            Provider::Codex => codex::recorded_cwd,
            _ => claude::recorded_cwd,
        };
        let rows = self.snapshots.iter().flat_map(|snapshot| &snapshot.rows);
        // A directory in a copied fork prefix belongs to the parent. It
        // cannot validate a pointer or hook for the child on its own.
        let cwds: HashSet<&str> = rows
            .filter(|row| {
                self.provider != Provider::Claude
                    || ["sessionId", "agentId"]
                        .iter()
                        .any(|key| row.value.get(*key).and_then(Value::as_str) == Some(session))
            })
            .filter_map(|row| recorded_cwd(&row.value))
            .collect();
        cwds.into_iter().map(|cwd| normalized(Path::new(cwd)))
    }
}

struct Hook {
    session_id: String,
    transcript: PathBuf,
    cwd: PathBuf,
    workspaces: Option<Vec<PathBuf>>,
}

impl Hook {
    fn parse(input: &str) -> Option<Self> {
        let hook: Record = serde_json::from_str(input).ok()?;
        let text = |key: &str| hook.get(key).and_then(Value::as_str);
        let cwd = PathBuf::from(text("cwd")?);
        if let Some(session_id) = text("session_id") {
            return Some(Self {
                session_id: session_id.to_owned(),
                transcript: PathBuf::from(text("transcript_path")?),
                cwd,
                workspaces: None,
            });
        }
        let workspaces = hook.get("workspacePaths")?.as_array()?.iter();
        let workspaces = workspaces.map(|path| path.as_str().map(PathBuf::from));
        Some(Self {
            session_id: text("conversationId")?.to_owned(),
            transcript: PathBuf::from(text("transcriptPath")?),
            cwd,
            workspaces: Some(workspaces.collect::<Option<_>>()?),
        })
    }

    fn resolve(&self, scope: &Scope, allow_partial: bool) -> Result<Resolved, Error> {
        let outside = || mismatch("the hook names no transcript in a provider directory");
        let transcript = fs::canonicalize(&self.transcript).map_err(|_| outside())?;
        let provider = self.provider(&transcript).ok_or_else(outside)?;
        if !scope.providers.contains(&provider) {
            return Err(mismatch("the hook names a transcript of another provider"));
        }

        let transcript = match provider {
            Provider::Antigravity => preferred_transcript(&transcript).ok_or_else(outside)?,
            _ => transcript,
        };
        let scope = Scope::of(Some(provider), None, None)?;
        let is_named = |session: &Found| {
            session.head.session_id == self.session_id
                && session
                    .files
                    .iter()
                    .any(|file| fs::canonicalize(file).is_ok_and(|file| file == transcript))
        };
        let session = scope.find().into_iter().find(is_named);
        let session = session
            .ok_or_else(|| mismatch("the transcript that the hook names holds another session"))?;

        let cwd = normalized(&self.cwd);
        let foreign_cwd = || mismatch("the working directory of the hook is not in the session");
        if let Some(workspaces) = &self.workspaces {
            let mut workspaces = workspaces.iter();
            if !workspaces.any(|workspace| cwd.starts_with(normalized(workspace))) {
                return Err(foreign_cwd());
            }
            return read(session, allow_partial);
        }
        let resolved = read(session, allow_partial)?;
        if !resolved
            .recorded_cwds(&self.session_id)
            .any(|recorded| recorded == cwd)
        {
            return Err(foreign_cwd());
        }
        Ok(resolved)
    }

    fn provider(&self, transcript: &Path) -> Option<Provider> {
        if self.workspaces.is_some() {
            let location = Location::of(transcript);
            return location.root.map(|_| Provider::Antigravity);
        }
        let is_below = |directory: &PathBuf| {
            let directory = fs::canonicalize(directory);
            directory.is_ok_and(|directory| transcript.starts_with(directory))
        };
        if claude_root().iter().any(is_below) {
            return Some(Provider::Claude);
        }
        codex_roots()
            .iter()
            .any(is_below)
            .then_some(Provider::Codex)
    }
}

fn preferred_transcript(transcript: &Path) -> Option<PathBuf> {
    let transcripts = antigravity::transcripts_of(transcript.ancestors().nth(3)?);
    let is_named = transcripts.iter().any(|file| file == transcript);
    transcripts.into_iter().next().filter(|_| is_named)
}

fn invalid_hook() -> Error {
    Error::selection(
        "INVALID_HOOK_INPUT",
        "stdin holds no hook object with a session id, transcript path and cwd",
    )
}
