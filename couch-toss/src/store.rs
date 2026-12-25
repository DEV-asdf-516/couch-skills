mod files;
mod records;
mod rotations;
mod workflow;

use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use couch_handover::model::Error;
use couch_handover::output::write_output;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub use files::{create_directory, read_json, write_json};
use files::{json, names, try_lock, write_session};
pub use records::{
    Effect, EffectOutcome, Entry, Journal, JournalEntry, Owner, Phase, Run, RunOutcome,
    RunRotation, SendRecord, SessionRecord, StopReason, StoppedTurn, Stored, WorkflowRecord,
};
pub use rotations::{
    Mapping, Ready, Rotation, RotationRequest, RotationState, RotationStep, Rotations, StartAttempt,
};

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
