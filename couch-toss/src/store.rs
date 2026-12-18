use std::env;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use couch_handover::model::Error;
use couch_handover::output::write_output;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::protocol::RotationReason;
use crate::provider::Labels;

pub const WORKFLOW_FILE: &str = "workflow.json";
pub const OWNER_FILE: &str = "owner.json";
pub const JOURNAL_FILE: &str = "journal.json";
pub const ROTATION_FILE: &str = "rotation.json";
pub const ROTATIONS_FILE: &str = "rotations.json";
pub const OCCUPANCY_FILE: &str = "occupancy.json";

const STATE_DIRECTORY: &str = "couch-toss";
const REPOSITORY_FILE: &str = "repository.json";
const WORKFLOWS: &str = "workflows";
const WORKTREES: &str = "worktrees";
const RUNS: &str = "runs";
const SESSIONS: &str = "sessions";
const SENDS: &str = "sends";
const ROTATIONS: &str = "rotations";
const RUN_LOCK: &str = "run.lock";
const WRITE_LOCK: &str = "write.lock";
const MATERIAL_SECONDS: u64 = 30 * 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stored<T> {
    pub version: u64,
    pub value: T,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowRecord {
    pub repository_id: String,
    pub workflow_id: String,
    pub worktree: String,
    pub root_session: String,
    pub sessions: Vec<String>,
    pub entry: Option<Entry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Entry {
    Existing,
    Empty,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    pub active_session: String,
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionRecord {
    pub session: String,
    pub transcript: String,
    pub permission_mode: String,
    pub effort: Option<String>,
    pub generation: Option<u64>,
    pub call: Option<String>,
    pub stopped: Option<StoppedTurn>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoppedTurn {
    pub at: u64,
    pub has_background_tasks: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotationRequest {
    pub run_id: String,
    pub reason: RotationReason,
    pub source_session: String,
    pub tokens: Option<u64>,
    pub overshoot_tokens: Option<u64>,
    pub requested_at: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rotations {
    pub entries: Vec<Rotation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rotation {
    pub rotation_id: String,
    pub run_id: String,
    pub request: RotationRequest,
    pub source_generation: u64,
    pub model: String,
    pub starts: u32,
    pub successor: Option<String>,
    pub code_state: Option<String>,
    pub manifest_sha256: Option<String>,
    pub tokens_after: Option<u64>,
    pub states: Vec<RotationStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotationStep {
    pub state: RotationState,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attempts: Vec<StartAttempt>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartAttempt {
    pub session: String,
    pub at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RotationState {
    RotationRequested,
    Quiescing,
    Checkpointed,
    HandoverReady,
    SuccessorStarting,
    SuccessorReady,
    OwnershipTransferred,
    Resumed,
    RotationBlocked,
    RecoveryRequired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ready {
    pub session: String,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    pub repository_id: String,
    pub workflow_id: String,
    pub provider: String,
    pub project_url: String,
    pub project_name: String,
    pub account_label: String,
    pub chat_url: String,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub run_id: String,
    pub number: u32,
    pub provider: String,
    pub phase: Phase,
    pub round: u32,
    pub request_id: Option<String>,
    pub context_requests: u32,
    pub no_progress_rounds: u32,
    pub turns_without_progress: u32,
    pub format_corrections: u32,
    pub rotations: Vec<RunRotation>,
    pub context_tokens: Option<u64>,
    pub material: Vec<String>,
    pub outcome: Option<RunOutcome>,
    pub stop: Option<StopReason>,
    pub ended_at: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Phase {
    Init,
    EntryReady,
    Testing,
    RequestPending,
    WaitingReview,
    ReviewValidated,
    VerifyFindings,
    FinalGate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRotation {
    pub reason: RotationReason,
    pub tokens_before: Option<u64>,
    pub tokens_after: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StopReason {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RunOutcome {
    Completed,
    Blocked,
    Paused,
    Failed,
    LimitReached,
    Discarded,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Journal {
    pub entries: Vec<JournalEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalEntry {
    pub run_id: String,
    pub effect: Effect,
    pub id: String,
    pub intended_at: u64,
    pub outcome: Option<EffectOutcome>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Effect {
    Send,
    SessionStart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EffectOutcome {
    Done,
    NotDone,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendRecord {
    pub run_id: String,
    pub request_id: String,
    pub is_session_init: bool,
    pub labels: Labels,
    pub is_rejected: bool,
    pub running_process: Option<u32>,
    pub collected: Option<EffectOutcome>,
    pub reply: Option<String>,
    pub is_accepted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_chat: Option<String>,
}

impl Rotation {
    pub fn state(&self) -> Option<RotationState> {
        self.states.last().map(|step| step.state)
    }

    pub fn enter(&mut self, state: RotationState) {
        if self.states.iter().any(|step| step.state == state) {
            return;
        }
        self.states.push(RotationStep {
            state,
            at: unix_time(),
            attempts: Vec::new(),
        });
    }

    pub fn start(&mut self, session: &str) {
        self.successor = Some(session.to_owned());
        self.starts += 1;
        self.enter(RotationState::SuccessorStarting);
        let mut steps = self.states.iter_mut();
        let step = steps.find(|step| step.state == RotationState::SuccessorStarting);
        if let Some(step) = step {
            step.attempts.push(StartAttempt {
                session: session.to_owned(),
                at: unix_time(),
            });
        }
    }

    pub fn is_transferred(&self) -> bool {
        let mut states = self.states.iter();
        states.any(|step| step.state == RotationState::OwnershipTransferred)
    }

    pub fn is_over(&self) -> bool {
        let has_failed = matches!(
            self.state(),
            Some(RotationState::RotationBlocked | RotationState::RecoveryRequired)
        );
        has_failed || self.is_transferred()
    }

    pub fn file(&self, name: &str) -> String {
        format!(
            "{}/{}/{name}",
            rotations_directory(&self.run_id),
            self.rotation_id
        )
    }

    pub fn ready_file(&self, session: &str) -> String {
        self.file(&format!("ready-{session}.json"))
    }
}

impl Run {
    fn new(number: u32, provider: &str) -> Self {
        Self {
            run_id: format!("run-{}", Uuid::new_v4()),
            number,
            provider: provider.to_owned(),
            phase: Phase::Init,
            round: 0,
            request_id: None,
            context_requests: 0,
            no_progress_rounds: 0,
            turns_without_progress: 0,
            format_corrections: 0,
            rotations: Vec::new(),
            context_tokens: None,
            material: Vec::new(),
            outcome: None,
            stop: None,
            ended_at: None,
        }
    }

    fn has_expired(&self) -> bool {
        let ended_at = self.ended_at.filter(|_| self.outcome.is_some());
        ended_at.is_some_and(|ended_at| unix_time().saturating_sub(ended_at) > MATERIAL_SECONDS)
    }

    pub fn can_continue(&self) -> bool {
        matches!(
            self.outcome,
            Some(RunOutcome::Blocked | RunOutcome::Paused | RunOutcome::LimitReached)
        )
    }

    fn reopened(self) -> Self {
        Self {
            outcome: None,
            stop: None,
            ended_at: None,
            ..self
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Repository {
    repository_id: String,
}

#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
    worktree: String,
    directory: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Workflow {
    id: String,
    directory: PathBuf,
}

#[derive(Debug)]
pub struct Admission {
    pub run: Stored<Run>,
    _workflow_lock: File,
    _worktree_lock: File,
}

impl Store {
    pub fn open(directory: &Path) -> Result<Self, Error> {
        let root = git_path(directory, "--show-toplevel")?;
        let common = git_path(directory, "--git-common-dir")?;
        let git_directory = git_path(directory, "--git-dir")?;
        let name = git_directory
            .strip_prefix(&common)
            .unwrap_or(&git_directory);
        Ok(Self {
            root,
            worktree: hash(&[name.as_os_str().as_bytes()]),
            directory: common.join(STATE_DIRECTORY),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn find(&self, session: &str) -> Result<Option<Workflow>, Error> {
        let mut damaged = None;
        for workflow in self.workflows()? {
            match workflow.read::<WorkflowRecord>(WORKFLOW_FILE) {
                Ok(Some(record)) => {
                    let is_known = record.value.sessions.iter().any(|known| known == session);
                    if is_known && record.value.worktree == self.worktree {
                        return Ok(Some(workflow));
                    }
                }
                Ok(None) => {}
                Err(error) => damaged = Some(error),
            }
        }
        damaged.map_or(Ok(None), Err)
    }

    pub fn is_listed(&self, session: &str) -> Result<bool, Error> {
        for workflow in self.workflows()? {
            let record = workflow.read::<WorkflowRecord>(WORKFLOW_FILE)?;
            if record.is_some_and(|record| record.value.sessions.iter().any(|one| one == session)) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn find_or_create(&self, session: &str) -> Result<Workflow, Error> {
        if let Some(workflow) = self.find(session)? {
            return Ok(workflow);
        }
        let id = hash(&[self.worktree.as_bytes(), session.as_bytes()]);
        let workflow = Workflow {
            directory: self.directory.join(WORKFLOWS).join(&id),
            id,
        };
        let repository_id = self.repository_id()?;
        create_directory(&workflow.directory)?;
        let _lock = workflow.lock_writes()?;
        if workflow.read::<WorkflowRecord>(WORKFLOW_FILE)?.is_some() {
            return Ok(workflow);
        }
        let owner = Owner {
            active_session: session.to_owned(),
            generation: 1,
        };
        let record = WorkflowRecord {
            repository_id,
            workflow_id: workflow.id.clone(),
            worktree: self.worktree.clone(),
            root_session: session.to_owned(),
            sessions: vec![session.to_owned()],
            entry: None,
        };
        workflow.replace(OWNER_FILE, 1, owner)?;
        workflow.replace(WORKFLOW_FILE, 1, record)?;
        Ok(workflow)
    }

    pub fn has_session(&self, session: &str) -> bool {
        let found = fs::symlink_metadata(self.session_file(session));
        !found.is_err_and(|error| error.kind() == ErrorKind::NotFound)
    }

    pub fn session(&self, session: &str) -> Result<Option<SessionRecord>, Error> {
        let stored = read_json::<Stored<SessionRecord>>(&self.session_file(session))?;
        Ok(stored.map(|stored| stored.value))
    }

    pub fn change_session(
        &self,
        session: &str,
        change: impl FnOnce(Option<SessionRecord>) -> Option<SessionRecord>,
    ) -> Result<Option<SessionRecord>, Error> {
        match self.find(session)? {
            Some(workflow) => self.change_session_of(&workflow, session, change),
            None => Ok(None),
        }
    }

    pub fn record_first_call(&self, record: SessionRecord) -> Result<(), Error> {
        for workflow in self.workflows()? {
            let known = workflow.read::<WorkflowRecord>(WORKFLOW_FILE)?;
            if known.is_some_and(|known| known.value.sessions.contains(&record.session)) {
                return Ok(());
            }
        }
        create_directory(&self.directory.join(SESSIONS))?;
        let path = self.session_file(&record.session);
        let record = SessionRecord {
            generation: None,
            ..record
        };
        write_session(&path, |_| Some(record))?;
        Ok(())
    }

    pub fn change_session_of(
        &self,
        workflow: &Workflow,
        session: &str,
        change: impl FnOnce(Option<SessionRecord>) -> Option<SessionRecord>,
    ) -> Result<Option<SessionRecord>, Error> {
        let generation = workflow.owner()?.generation;
        let directory = self.directory.join(SESSIONS);
        create_directory(&directory)?;
        let _lock = workflow.lock_writes()?;
        workflow.check_generation(generation)?;
        write_session(&self.session_file(session), change)
    }

    fn session_file(&self, session: &str) -> PathBuf {
        let name = format!("{}.json", hash(&[session.as_bytes()]));
        self.directory.join(SESSIONS).join(name)
    }

    pub fn admit(
        &self,
        workflow: &Workflow,
        provider: &str,
        generation: u64,
    ) -> Result<Admission, Error> {
        let workflow_lock = try_lock(&workflow.directory.join(RUN_LOCK))?.ok_or_else(|| {
            Error::selection(
                "WORKFLOW_BUSY",
                "another run process works on this workflow",
            )
        })?;
        let locks = self.directory.join(WORKTREES);
        create_directory(&locks)?;
        let worktree_lock = try_lock(&locks.join(format!("{}.lock", self.worktree)))?
            .ok_or_else(|| worktree_busy("another run process works in this worktree"))?;
        for other in self.workflows()? {
            if other.id == workflow.id {
                continue;
            }
            let Some(record) = other.read::<WorkflowRecord>(WORKFLOW_FILE)? else {
                continue;
            };
            if record.value.worktree == self.worktree && other.open_run()?.is_some() {
                return Err(worktree_busy(format!(
                    "workflow {} of session {} has an unfinished run in this worktree",
                    other.id, record.value.root_session
                )));
            }
        }

        let run = match workflow.latest_run()? {
            Some(run) if run.value.outcome.is_none() => run,
            Some(Stored { version, value }) if value.can_continue() => {
                let file = run_file(&value.run_id);
                workflow.write(&file, generation, version, value.reopened())?
            }
            latest => {
                let number = latest.map_or(0, |run| run.value.number) + 1;
                let run = Run::new(number, provider);
                workflow.write(&run_file(&run.run_id), generation, 0, run)?
            }
        };
        Ok(Admission {
            run,
            _workflow_lock: workflow_lock,
            _worktree_lock: worktree_lock,
        })
    }

    pub fn remove_old_material(&self) -> Result<(), Error> {
        for workflow in self.workflows()? {
            let record = workflow.read::<WorkflowRecord>(WORKFLOW_FILE);
            let Ok(Some(record)) = record else {
                continue;
            };
            if record.value.worktree != self.worktree {
                continue;
            }
            let _lock = workflow.lock_writes()?;
            for run_id in names(&workflow.directory.join(RUNS))? {
                let Ok(Some(run)) = workflow.read::<Run>(&run_file(&run_id)) else {
                    continue;
                };
                if !run.value.has_expired() {
                    continue;
                }
                for path in &run.value.material {
                    workflow.remove_material(&run_id, path)?;
                }
            }
        }
        Ok(())
    }

    fn workflows(&self) -> Result<Vec<Workflow>, Error> {
        let directory = self.directory.join(WORKFLOWS);
        let workflows = names(&directory)?.into_iter().map(|id| Workflow {
            directory: directory.join(&id),
            id,
        });
        Ok(workflows.collect())
    }

    fn repository_id(&self) -> Result<String, Error> {
        create_directory(&self.directory)?;
        let path = self.directory.join(REPOSITORY_FILE);
        if let Some(Repository { repository_id }) = read_json(&path)? {
            return Ok(repository_id);
        }
        let repository = Repository {
            repository_id: Uuid::new_v4().to_string(),
        };
        match write_output(&json(&repository)?, &path, false, &[]) {
            Ok(_) => Ok(repository.repository_id),
            Err(error) if error.code == "OUTPUT_EXISTS" => read_json(&path)?
                .map(|Repository { repository_id }| repository_id)
                .ok_or_else(|| unreadable(&path)),
            Err(error) => Err(error),
        }
    }
}

impl Workflow {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn read<T: DeserializeOwned>(&self, file: &str) -> Result<Option<Stored<T>>, Error> {
        read_json(&self.directory.join(file))
    }

    pub fn owner(&self) -> Result<Owner, Error> {
        let owner = self.read(OWNER_FILE)?;
        owner
            .map(|Stored { value, .. }| value)
            .ok_or_else(|| unreadable(&self.directory.join(OWNER_FILE)))
    }

    pub fn transfer(&self, generation: u64, successor: &str) -> Result<Owner, Error> {
        let _lock = self.lock_writes()?;
        self.check_generation(generation)?;
        let version = self.read::<Owner>(OWNER_FILE)?.map_or(0, |one| one.version);
        let owner = Owner {
            active_session: successor.to_owned(),
            generation: generation + 1,
        };
        Ok(self.replace(OWNER_FILE, version + 1, owner)?.value)
    }

    pub fn rotations(&self) -> Result<Vec<Rotation>, Error> {
        let rotations = self.read::<Rotations>(ROTATIONS_FILE)?;
        Ok(rotations.map_or_else(Vec::new, |rotations| rotations.value.entries))
    }

    pub fn rotation_to(&self, session: &str) -> Result<Option<Rotation>, Error> {
        let mut rotations = self.rotations()?.into_iter();
        Ok(rotations.rfind(|rotation| rotation.successor.as_deref() == Some(session)))
    }

    pub fn journal(&self) -> Result<Stored<Journal>, Error> {
        let journal = self.read(JOURNAL_FILE)?;
        Ok(journal.unwrap_or(Stored {
            version: 0,
            value: Journal::default(),
        }))
    }

    pub fn write<T: Serialize>(
        &self,
        file: &str,
        generation: u64,
        version: u64,
        value: T,
    ) -> Result<Stored<T>, Error> {
        let _lock = self.lock_writes()?;
        self.check_generation(generation)?;
        let current = self.read::<serde_json::Value>(file)?;
        if current.map_or(0, |current| current.version) != version {
            return Err(stale_version());
        }
        self.replace(file, version + 1, value)
    }

    pub fn read_text(&self, file: &str) -> Result<Option<String>, Error> {
        let path = self.directory.join(file);
        match fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(_) => Err(unreadable(&path)),
        }
    }

    pub fn write_text(
        &self,
        file: &str,
        generation: u64,
        previous: Option<&str>,
        text: &str,
    ) -> Result<(), Error> {
        let _lock = self.lock_writes()?;
        self.check_generation(generation)?;
        if self.read_text(file)?.as_deref() != previous {
            return Err(stale_version());
        }
        let path = self.directory.join(file);
        if let Some(parent) = path.parent() {
            create_directory(parent)?;
        }
        write_output(text.as_bytes(), &path, true, &[])?;
        Ok(())
    }

    pub fn pending_rotation(&self) -> Result<Option<RotationRequest>, Error> {
        let request = self.read::<Option<RotationRequest>>(ROTATION_FILE)?;
        Ok(request.and_then(|request| request.value))
    }

    pub fn latest_run(&self) -> Result<Option<Stored<Run>>, Error> {
        let mut latest: Option<Stored<Run>> = None;
        for run_id in names(&self.directory.join(RUNS))? {
            if let Some(run) = self.read::<Run>(&run_file(&run_id))?
                && latest
                    .as_ref()
                    .is_none_or(|latest| run.value.number > latest.value.number)
            {
                latest = Some(run);
            }
        }
        Ok(latest)
    }

    fn open_run(&self) -> Result<Option<Stored<Run>>, Error> {
        let latest = self.latest_run()?;
        Ok(latest.filter(|run| run.value.outcome.is_none()))
    }

    fn remove_material(&self, run_id: &str, path: &str) -> Result<(), Error> {
        let run = Path::new(RUNS).join(run_id);
        let inside = Path::new(path).strip_prefix(&run).ok();
        let is_inside = inside.is_some_and(|inside| {
            let mut names = inside.components().peekable();
            names.peek().is_some() && names.all(|name| matches!(name, Component::Normal(_)))
        });
        if !is_inside {
            return Err(unreadable(&self.directory.join(run_file(run_id))));
        }
        let path = self.directory.join(path);
        let removed = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(&path),
            Ok(_) => fs::remove_file(&path),
            Err(error) => Err(error),
        };
        match removed {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(Error::output(
                "OUTPUT_FAILED",
                format!("{} could not be removed", path.display()),
            )),
            _ => Ok(()),
        }
    }

    fn check_generation(&self, generation: u64) -> Result<(), Error> {
        if self.owner()?.generation == generation {
            return Ok(());
        }
        Err(Error::output(
            "STALE_GENERATION",
            "the work belongs to another session generation; nothing was written",
        ))
    }

    fn lock_writes(&self) -> Result<File, Error> {
        let path = self.directory.join(WRITE_LOCK);
        let file = open_lock(&path)?;
        file.lock().map_err(|_| lock_failed(&path))?;
        Ok(file)
    }

    fn replace<T: Serialize>(
        &self,
        file: &str,
        version: u64,
        value: T,
    ) -> Result<Stored<T>, Error> {
        let path = self.directory.join(file);
        if let Some(parent) = path.parent() {
            create_directory(parent)?;
        }
        let stored = Stored { version, value };
        write_json(&path, &stored)?;
        Ok(stored)
    }
}

pub fn run_file(run_id: &str) -> String {
    format!("{RUNS}/{run_id}/state.json")
}

pub fn rotations_directory(run_id: &str) -> String {
    format!("{RUNS}/{run_id}/{ROTATIONS}")
}

pub fn send_file(request_id: &str) -> String {
    format!("{SENDS}/{request_id}.json")
}

pub fn mapping_file(provider: &str) -> String {
    format!("{provider}/mapping.json")
}

pub fn machine_directory() -> Result<PathBuf, Error> {
    env::home_dir()
        .filter(|home| home.is_absolute())
        .map(|home| home.join(".claude").join(STATE_DIRECTORY))
        .ok_or_else(|| Error::source("HOME_NOT_FOUND", "the home directory is unknown"))
}

pub fn unix_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

pub fn create_directory(path: &Path) -> Result<(), Error> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|_| {
            Error::output(
                "OUTPUT_FAILED",
                format!("{} could not be created", path.display()),
            )
        })
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, Error> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(unreadable(path)),
    };
    let value = serde_json::from_slice(&bytes).map_err(|_| unreadable(path))?;
    Ok(Some(value))
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), Error> {
    write_output(&json(value)?, path, true, &[])?;
    Ok(())
}

fn json<T: Serialize>(value: &T) -> Result<Vec<u8>, Error> {
    let mut bytes = serde_json::to_vec(value)
        .map_err(|_| Error::document("ENCODE_FAILED", "the state could not be encoded"))?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn names(directory: &Path) -> Result<Vec<String>, Error> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(unreadable(directory)),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| unreadable(directory))?;
        let is_directory = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if let (true, Ok(name)) = (is_directory, entry.file_name().into_string()) {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

fn write_session(
    path: &Path,
    change: impl FnOnce(Option<SessionRecord>) -> Option<SessionRecord>,
) -> Result<Option<SessionRecord>, Error> {
    let current = read_json::<Stored<SessionRecord>>(path)?;
    let version = current.as_ref().map_or(0, |stored| stored.version);
    let record = change(current.map(|stored| stored.value));
    if let Some(value) = record.clone() {
        let stored = Stored {
            version: version + 1,
            value,
        };
        write_json(path, &stored)?;
    }
    Ok(record)
}

fn open_lock(path: &Path) -> Result<File, Error> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
        .map_err(|_| lock_failed(path))
}

fn try_lock(path: &Path) -> Result<Option<File>, Error> {
    let file = open_lock(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(_)) => Err(lock_failed(path)),
    }
}

fn git_path(directory: &Path, option: &str) -> Result<PathBuf, Error> {
    let output = Command::new("git")
        .args(["rev-parse", "--path-format=absolute", option])
        .current_dir(directory)
        .output()
        .map_err(|_| Error::source("GIT_NOT_FOUND", "the git program did not start"))?;
    let mut path = output.stdout;
    if !output.status.success() || path.pop() != Some(b'\n') {
        return Err(Error::selection(
            "NOT_A_WORKTREE",
            "the working directory is not inside a git worktree",
        ));
    }
    Ok(PathBuf::from(OsString::from_vec(path)))
}

fn hash(parts: &[&[u8]]) -> String {
    let mut digest = Sha256::new();
    for part in parts {
        digest.update(part);
        digest.update([0]);
    }
    let bytes = digest.finalize();
    bytes[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn worktree_busy(message: impl Into<String>) -> Error {
    Error::selection("WORKTREE_BUSY", message)
}

fn stale_version() -> Error {
    Error::output(
        "STALE_VERSION",
        "the state changed since it was read; nothing was written",
    )
}

pub(crate) fn unreadable(path: &Path) -> Error {
    Error::source(
        "STATE_UNREADABLE",
        format!("{} could not be read", path.display()),
    )
}

fn lock_failed(path: &Path) -> Error {
    Error::output(
        "LOCK_FAILED",
        format!("{} could not be locked", path.display()),
    )
}
