use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::discovery::{children, claude_root, codex_roots};
use super::{Found, Record, Resolved, Scope, ambiguous, escape, not_found, read};
use crate::adapters::{claude, is_identifier};
use crate::cli::Provider;
use crate::model::Error;
use crate::output::FileIdentity;
use crate::snapshot;

#[derive(Debug)]
pub struct LinkedSessions {
    provider: Provider,
    allow_partial: bool,
    found: Option<Vec<Found>>,
    agent_directories: Vec<AgentDirectory>,
    started_by: BTreeMap<String, Vec<String>>,
}

#[derive(Debug)]
struct AgentDirectory {
    session: PathBuf,
    agents: PathBuf,
}

impl LinkedSessions {
    pub fn new(provider: Provider, allow_partial: bool) -> Self {
        Self {
            provider,
            allow_partial,
            found: None,
            agent_directories: Vec::new(),
            started_by: BTreeMap::new(),
        }
    }

    pub fn find(&mut self, id: &str) -> Result<Option<Resolved>, Error> {
        if !is_identifier(id) {
            return Err(escape());
        }
        let found = match self.found.take() {
            Some(found) => found,
            None => Scope::of(Some(self.provider), None, None)?.find(),
        };
        let is_linked = |session: &Found| {
            let is_agent_file = self.provider == Provider::Claude && session.head.is_child;
            session.head.session_id == id && !is_agent_file
        };
        let (mut matches, others): (Vec<_>, Vec<_>) = found.into_iter().partition(is_linked);
        self.found = Some(others);
        if matches.len() > 1 {
            return Err(ambiguous(&matches));
        }
        let Some(mut session) = matches.pop() else {
            return Ok(None);
        };

        let roots = match self.provider {
            Provider::Codex => codex_roots(),
            _ => claude_root().into_iter().collect(),
        };
        let roots: Vec<PathBuf> = roots
            .iter()
            .filter_map(|r| fs::canonicalize(r).ok())
            .collect();
        for file in &mut session.files {
            *file = fs::canonicalize(&file).map_err(|_| not_found())?;
            if !roots.iter().any(|root| file.starts_with(root)) {
                return Err(escape());
            }
        }
        read(session, self.allow_partial).map(Some)
    }

    pub fn add_agents_of(&mut self, transcript: &Path, session_id: &str) -> Result<(), Error> {
        let transcript = fs::canonicalize(transcript).map_err(|_| not_found())?;
        let mut parents = transcript.ancestors().skip(1).map(Path::to_owned);
        let (Some(directory), outer) = (parents.next(), parents.next()) else {
            return Ok(());
        };
        let session = outer
            .filter(|_| directory.ends_with("subagents"))
            .unwrap_or_else(|| directory.join(session_id));
        let agents = session.join("subagents");
        for path in children(&agents) {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let agent_id = name
                .strip_prefix("agent-")
                .and_then(|name| name.strip_suffix(".meta.json"));
            let Some(agent_id) = agent_id.filter(|id| is_identifier(id)) else {
                continue;
            };
            let file = contained(&path, &session)?;
            let bytes = file
                .and_then(|file| fs::read(file).ok())
                .unwrap_or_default();
            let metadata: Record = serde_json::from_slice(&bytes).unwrap_or_default();
            if let Some(call_id) = claude::start_call(&metadata) {
                let agents = self.started_by.entry(call_id.to_owned()).or_default();
                agents.push(agent_id.to_owned());
            }
        }
        self.agent_directories
            .push(AgentDirectory { session, agents });
        Ok(())
    }

    pub fn agents_started_by(&self, call_id: &str, recorded: Option<&String>) -> Vec<String> {
        let mut agents = self.started_by.get(call_id).cloned().unwrap_or_default();
        agents.dedup();
        let has_start_call = |agent: &&String| {
            let mut started = self.started_by.values();
            started.any(|agents| agents.contains(agent))
        };
        agents.extend(recorded.filter(|agent| !has_start_call(agent)).cloned());
        agents
    }

    pub fn find_agent(&self, id: &str) -> Result<Option<Resolved>, Error> {
        if !is_identifier(id) {
            return Err(escape());
        }
        for directory in self.agent_directories.iter().rev() {
            let path = directory.agents.join(format!("agent-{id}.jsonl"));
            let Some(file) = contained(&path, &directory.session)? else {
                continue;
            };
            return Ok(Some(Resolved {
                provider: self.provider,
                snapshots: vec![snapshot::read_source(&file, self.allow_partial)?],
                sources: vec![FileIdentity::of_source(&file)?],
                files: vec![file],
                warnings: Vec::new(),
            }));
        }
        Ok(None)
    }
}

fn contained(path: &Path, directory: &Path) -> Result<Option<PathBuf>, Error> {
    match fs::canonicalize(path) {
        Err(_) => Ok(None),
        Ok(file) if file.starts_with(directory) => Ok(Some(file)),
        Ok(_) => Err(escape()),
    }
}
