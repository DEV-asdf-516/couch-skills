mod current;
mod discovery;
mod linked;
mod metadata;

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::adapters::antigravity::{self, Location, StorageRoot};
use crate::adapters::{claude, codex};
use crate::cli::{ListOptions, Options, Provider};
use crate::model::{Error, SessionHead, Warning};
use crate::output::FileIdentity;
use crate::snapshot::{self, Snapshot};

use current::resolve_current;
use discovery::{children, claude_sessions, codex_sessions, root_directory};
pub use linked::LinkedSessions;
use metadata::{instant, last_time};

type Record = Map<String, Value>;

#[derive(Debug)]
pub struct Resolved {
    pub provider: Provider,
    pub files: Vec<PathBuf>,
    pub snapshots: Vec<Snapshot>,
    pub sources: Vec<FileIdentity>,
    pub warnings: Vec<Warning>,
}

#[derive(Debug, Serialize)]
pub struct ListedSession {
    pub provider: &'static str,
    pub host: Option<&'static str>,
    pub session_id: String,
    pub last_record_time: Option<String>,
    pub cwd: Option<String>,
    pub from_cache: bool,
}

#[derive(Debug)]
struct Found {
    provider: Provider,
    root: Option<StorageRoot>,
    head: SessionHead,
    files: Vec<PathBuf>,
    is_readable: bool,
}

impl Found {
    fn host(&self) -> Option<&'static str> {
        self.root.and_then(StorageRoot::source_host)
    }

    fn last_time(&self) -> Option<String> {
        let times = self.files.iter().map(|file| last_time(self.provider, file));
        let times = times.collect::<Option<Vec<_>>>()?;
        times.into_iter().max_by_key(|time| instant(time))
    }
}

struct Scope {
    providers: Vec<Provider>,
    roots: Vec<StorageRoot>,
    cwd: Option<PathBuf>,
    warnings: Vec<Warning>,
}

impl Scope {
    fn of(
        provider: Option<Provider>,
        host: Option<StorageRoot>,
        cwd: Option<&Path>,
    ) -> Result<Self, Error> {
        let mut scope = Self {
            providers: provider.map_or_else(|| Provider::ALL.to_vec(), |provider| vec![provider]),
            roots: host.map_or_else(|| StorageRoot::ALL.to_vec(), |root| vec![root]),
            cwd: cwd.map(normalized),
            warnings: Vec::new(),
        };
        if cwd.is_none() {
            return Ok(scope);
        }
        if provider == Some(Provider::Antigravity) {
            return Err(Error::selection(
                "CWD_UNSUPPORTED",
                "Antigravity transcripts record no working directory, so --cwd cannot select one",
            ));
        }
        scope
            .providers
            .retain(|provider| *provider != Provider::Antigravity);
        if provider.is_none()
            && scope
                .roots
                .iter()
                .any(|root| root_directory(*root).is_some())
        {
            scope.warnings.push(Warning {
                code: "CWD_UNSUPPORTED",
                file: None,
                line: None,
                block: None,
                subject: None,
                count: 1,
                text: "Antigravity sessions record no working directory and were not searched",
            });
        }
        Ok(scope)
    }

    fn find(&self) -> Vec<Found> {
        let mut found = Vec::new();
        for provider in &self.providers {
            match provider {
                Provider::Claude => found.extend(claude_sessions()),
                Provider::Codex => found.extend(codex_sessions()),
                Provider::Antigravity => found.extend(self.antigravity_sessions()),
            }
        }
        found.retain(|session| !session.is_readable || self.matches_cwd(&session.head));
        found
    }

    fn matches_cwd(&self, head: &SessionHead) -> bool {
        self.cwd.as_ref().is_none_or(|cwd| {
            let recorded = head.cwd.as_ref();
            recorded.is_some_and(|recorded| normalized(Path::new(recorded)) == *cwd)
        })
    }

    fn antigravity_sessions(&self) -> Vec<Found> {
        let mut found = Vec::new();
        for root in &self.roots {
            let Some(directory) = root_directory(*root) else {
                continue;
            };
            for conversation in children(&directory.join("brain")) {
                let mut transcripts = antigravity::transcripts_of(&conversation).into_iter();
                let Some(file) = transcripts.next() else {
                    continue;
                };
                let Some(session_id) = Location::of(&file).conversation_id else {
                    continue;
                };
                found.push(Found {
                    provider: Provider::Antigravity,
                    root: Some(*root),
                    head: SessionHead {
                        session_id,
                        ..SessionHead::default()
                    },
                    files: vec![file],
                    is_readable: true,
                });
            }
        }
        found
    }

    fn unsupported_conversations(&self) -> Vec<String> {
        if !self.providers.contains(&Provider::Antigravity) {
            return Vec::new();
        }
        let directories = self.roots.iter().filter_map(|root| root_directory(*root));
        directories
            .flat_map(|directory| antigravity::stored_conversations(&directory))
            .collect()
    }

    fn ordered(&mut self) -> Vec<(Found, String)> {
        let mut unsupported: HashSet<String> =
            self.unsupported_conversations().into_iter().collect();
        let mut skipped: BTreeMap<&'static str, u64> = BTreeMap::new();
        let mut sessions = Vec::new();
        for session in self.find() {
            unsupported.remove(&session.head.session_id);
            if session.head.is_child {
                continue;
            }
            match session.last_time().filter(|_| session.is_readable) {
                Some(time) => sessions.push((session, time)),
                None => *skipped.entry(session.provider.name()).or_default() += 1,
            }
        }
        self.warnings
            .extend(skipped.into_iter().map(|(provider, count)| Warning {
                code: "SESSION_SKIPPED",
                file: None,
                line: None,
                block: None,
                subject: Some(provider.to_owned()),
                count,
                text: "sessions without a readable id or record time were left out",
            }));
        if !unsupported.is_empty() {
            self.warnings.push(Warning {
                code: "UNSUPPORTED_STORAGE",
                file: None,
                line: None,
                block: None,
                subject: Some(Provider::Antigravity.name().to_owned()),
                count: unsupported.len() as u64,
                text: "conversations exist only in an unsupported store",
            });
        }
        sessions.sort_by_cached_key(|(session, time)| {
            (
                Reverse(instant(time)),
                session.provider.name(),
                session.host(),
                session.head.session_id.clone(),
                session.files.clone(),
            )
        });
        sessions
    }
}

pub fn resolve(options: &Options) -> Result<Resolved, Error> {
    let provider = options.provider();
    if let Some(input) = &options.input {
        return read_input(input, provider, options.allow_partial);
    }
    let mut scope = Scope::of(provider, options.host, options.cwd.as_deref())?;
    let session = if let Some(id) = &options.session {
        find_one(&scope, id)?
    } else if options.latest {
        find_latest(&mut scope)?
    } else {
        return resolve_current(options, &scope);
    };
    let mut resolved = read(session, options.allow_partial)?;
    resolved.warnings = scope.warnings;
    Ok(resolved)
}

pub fn list_sessions(options: &ListOptions) -> Result<(Vec<ListedSession>, Vec<Warning>), Error> {
    let provider = options.provider();
    if options.host == Some(StorageRoot::Cli)
        && let Some(cwd) = &options.cwd
    {
        return Ok((cached_sessions(&normalized(cwd)), Vec::new()));
    }
    let mut scope = Scope::of(provider, options.host, options.cwd.as_deref())?;
    let sessions = scope.ordered();
    let listed = sessions.into_iter().map(|(session, time)| ListedSession {
        provider: session.provider.name(),
        host: session.host(),
        session_id: session.head.session_id,
        last_record_time: Some(time),
        cwd: session.head.cwd.map(|cwd| below_home(&cwd)),
        from_cache: false,
    });
    Ok((listed.collect(), scope.warnings))
}

fn cached_sessions(cwd: &Path) -> Vec<ListedSession> {
    let directory = root_directory(StorageRoot::Cli);
    let cached = directory.map(|directory| antigravity::cached_conversations(&directory));
    let matching = cached
        .into_iter()
        .flatten()
        .filter(|(workspace, _)| normalized(Path::new(workspace)) == *cwd);
    matching
        .map(|(workspace, session_id)| ListedSession {
            provider: Provider::Antigravity.name(),
            host: StorageRoot::Cli.source_host(),
            session_id,
            last_record_time: None,
            cwd: Some(below_home(&workspace)),
            from_cache: true,
        })
        .collect()
}

fn read_input(
    input: &Path,
    provider: Option<Provider>,
    allow_partial: bool,
) -> Result<Resolved, Error> {
    let snapshot = snapshot::read_source(input, allow_partial)?;
    let sources = vec![FileIdentity::of_source(input)?];
    let has_record = |provider: &Provider| {
        let is_record = match provider {
            Provider::Claude => claude::is_record,
            Provider::Codex => codex::is_record,
            Provider::Antigravity => antigravity::is_record,
        };
        snapshot.rows.iter().any(|row| is_record(&row.value))
    };
    let detected: Vec<Provider> = Provider::ALL.into_iter().filter(has_record).collect();
    let provider = match (provider, &detected[..]) {
        (Some(provider), [only]) if provider != *only => {
            return Err(Error::selection(
                "PROVIDER_MISMATCH",
                format!(
                    "the records are from {}, not from {}",
                    only.name(),
                    provider.name()
                ),
            ));
        }
        (_, [only]) => *only,
        (_, _) => {
            return Err(Error::selection(
                "PROVIDER_UNDETERMINED",
                "the records do not show exactly one provider",
            ));
        }
    };
    Ok(Resolved {
        provider,
        files: vec![input.to_owned()],
        snapshots: vec![snapshot],
        sources,
        warnings: Vec::new(),
    })
}

fn find_one(scope: &Scope, id: &str) -> Result<Found, Error> {
    let found = scope.find().into_iter();
    let mut matches: Vec<Found> = found
        .filter(|session| session.head.session_id == id)
        .collect();
    if matches.len() > 1 {
        return Err(ambiguous(&matches));
    }
    if let Some(session) = matches.pop() {
        return Ok(session);
    }
    if scope
        .unsupported_conversations()
        .iter()
        .any(|stored| stored == id)
    {
        return Err(Error::source(
            "UNSUPPORTED_STORAGE",
            "the conversation exists only in an Antigravity store that is not supported",
        ));
    }
    Err(not_found())
}

fn find_latest(scope: &mut Scope) -> Result<Found, Error> {
    let mut sessions = scope.ordered().into_iter().map(|(session, _)| session);
    let latest = sessions.next().ok_or_else(not_found)?;
    let same = sessions.filter(|session| {
        session.root == latest.root && session.head.session_id == latest.head.session_id
    });
    let mut candidates: Vec<Found> = same.collect();
    if candidates.is_empty() {
        return Ok(latest);
    }
    candidates.insert(0, latest);
    Err(ambiguous(&candidates))
}

fn read(session: Found, allow_partial: bool) -> Result<Resolved, Error> {
    let mut snapshots = Vec::with_capacity(session.files.len());
    let mut sources = Vec::with_capacity(session.files.len());
    for file in &session.files {
        snapshots.push(snapshot::read_source(file, allow_partial)?);
        sources.push(FileIdentity::of_source(file)?);
    }
    if !session.is_readable {
        return Err(not_found());
    }
    Ok(Resolved {
        provider: session.provider,
        files: session.files,
        snapshots,
        sources,
        warnings: Vec::new(),
    })
}

fn normalized(path: &Path) -> PathBuf {
    if let Ok(path) = fs::canonicalize(path) {
        return path;
    }
    let mut normalized = PathBuf::new();
    for component in std::path::absolute(path)
        .iter()
        .flat_map(|path| path.components())
    {
        match component {
            Component::ParentDir => {
                normalized.pop();
            }
            component => normalized.push(component),
        }
    }
    normalized
}

fn below_home(path: &str) -> String {
    let home = env::home_dir().filter(|home| !home.as_os_str().is_empty());
    let rest = home.and_then(|home| Path::new(path).strip_prefix(home).ok().map(Path::to_owned));
    match rest {
        None => path.to_owned(),
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
    }
}

fn ambiguous(candidates: &[Found]) -> Error {
    let described: Vec<String> = candidates
        .iter()
        .map(|session| {
            let time = session.last_time();
            format!(
                "{} {} {} {}",
                session.provider.name(),
                session.host().unwrap_or("-"),
                session.head.session_id,
                time.as_deref().unwrap_or("-")
            )
        })
        .collect();
    Error::selection(
        "AMBIGUOUS_SESSION",
        format!(
            "{} sessions match, select one with --provider, --host or --input: {}",
            candidates.len(),
            described.join("; ")
        ),
    )
}

fn not_found() -> Error {
    Error::selection("SESSION_NOT_FOUND", "no transcript of such a session")
}

fn escape() -> Error {
    Error::source(
        "PATH_ESCAPE",
        "a recorded session link leads out of the session directory or the provider directory",
    )
}

fn mismatch(reason: &str) -> Error {
    Error::selection("POINTER_MISMATCH", reason)
}
