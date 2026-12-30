use std::env;
use std::path::{Path, PathBuf};

use couch_handover::model::Error;
use couch_toss::store::{self, Run, Store, Stored, WORKFLOW_FILE, Workflow, WorkflowRecord};
use serde::Serialize;
use serde::de::DeserializeOwned;

pub(super) struct Work {
    pub(super) store: Store,
    pub(super) workflow: Workflow,
    pub(super) generation: u64,
}

impl Work {
    pub(super) fn open() -> Result<Self, Error> {
        let session = current_session()?;
        let store = Store::open(Path::new("."))?;
        let workflow = known_workflow(&store, &session)?;
        Self::of(store, workflow, &session)
    }

    pub(super) fn of(store: Store, workflow: Workflow, session: &str) -> Result<Self, Error> {
        let owner = workflow.owner()?;
        if owner.active_session != session {
            return Err(Error::selection(
                "SESSION_RETIRED",
                format!("the work belongs to session {}", owner.active_session),
            ));
        }
        Ok(Self {
            store,
            workflow,
            generation: owner.generation,
        })
    }

    pub(super) fn supervise(run_id: &str) -> Result<Self, Error> {
        let session = current_session()?;
        let store = Store::open(Path::new("."))?;
        let workflow = known_workflow(&store, &session)?;
        let record = workflow.read::<WorkflowRecord>(WORKFLOW_FILE)?;
        let is_root = record.is_some_and(|stored| stored.value.root_session == session);
        let is_stopped = stored_run(&workflow, run_id)?.is_some_and(|run| run.can_continue());
        if !(is_root && is_stopped) {
            return Self::of(store, workflow, &session);
        }
        let generation = workflow.owner()?.generation;
        Ok(Self {
            store,
            workflow,
            generation,
        })
    }

    pub(super) fn open_run(&self, run_id: &str) -> Result<Run, Error> {
        let run = stored_run(&self.workflow, run_id)?.ok_or_else(run_not_found)?;
        if run.can_continue() {
            return Err(Error::selection(
                "RUN_STOPPED",
                "this review is stopped. Check couch-toss status, address the blocker and resume from the original session with /couch-toss chatgpt. Wait for the next action before recording work",
            ));
        }
        if run.outcome.is_some() {
            return Err(run_not_found());
        }
        Ok(run)
    }

    pub(super) fn scoped_run_directory(&self, run_id: &str) -> Result<PathBuf, Error> {
        stored_run(&self.workflow, run_id)?
            .filter(|run| run.outcome.is_none() || run.can_continue())
            .ok_or_else(run_not_found)?;
        let path = self.workflow.directory().join(store::run_file(run_id));
        Ok(path.with_file_name(""))
    }

    pub(super) fn run_directory(&self, run_id: &str) -> Result<PathBuf, Error> {
        self.open_run(run_id)?;
        let path = self.workflow.directory().join(store::run_file(run_id));
        Ok(path.with_file_name(""))
    }

    pub(super) fn replace<T: Serialize + DeserializeOwned>(
        &self,
        file: &str,
        value: T,
    ) -> Result<(), Error> {
        let current = self.workflow.read::<T>(file)?;
        let version = current.map_or(0, |current| current.version);
        self.workflow.write(file, self.generation, version, value)?;
        Ok(())
    }
}

pub(super) fn current_session() -> Result<String, Error> {
    env::var("CLAUDE_CODE_SESSION_ID").map_err(|_| {
        Error::selection(
            "NO_CURRENT_SESSION",
            "CLAUDE_CODE_SESSION_ID does not name a session",
        )
    })
}

fn run_not_found() -> Error {
    Error::selection("RUN_NOT_FOUND", "the workflow has no such open run")
}

fn stored_run(workflow: &Workflow, run_id: &str) -> Result<Option<Run>, Error> {
    if run_id.contains(['/', '.']) {
        return Err(run_not_found());
    }
    let run = workflow.read::<Run>(&store::run_file(run_id))?;
    Ok(run.map(|run| run.value))
}

pub(super) fn known_workflow(store: &Store, session: &str) -> Result<Workflow, Error> {
    store.find(session)?.ok_or_else(|| {
        Error::selection(
            "WORKFLOW_NOT_FOUND",
            "this session has no workflow in this worktree",
        )
    })
}

pub(super) fn latest_run() -> Result<(Workflow, Run), Error> {
    let store = Store::open(Path::new("."))?;
    let workflow = known_workflow(&store, &current_session()?)?;
    let run = workflow.latest_run()?;
    let Some(Stored { value: run, .. }) = run else {
        return Err(Error::selection(
            "RUN_NOT_FOUND",
            "the workflow has no run yet",
        ));
    };
    Ok((workflow, run))
}
