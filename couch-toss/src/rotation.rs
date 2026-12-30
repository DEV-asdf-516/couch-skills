use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use couch_handover::model::Error;
use uuid::Uuid;

use crate::continuation::{self, Handover, continuation_path};
use crate::occupancy::Observation;
use crate::run::{Due, Parts, turn_header};
use crate::session::{Turn, WorkSession, end_session, prompt, still_running};
use crate::snapshot::{Scope, capture, find_base, objects_directory, scope_file};
use crate::store::{
    self, Effect, EffectOutcome, JOURNAL_FILE, JournalEntry, ROTATION_FILE, ROTATIONS_FILE, Ready,
    Rotation, RotationRequest, RotationState, Rotations, Run, RunRotation, SessionRecord, Store,
    WORKFLOW_FILE, WorkflowRecord,
};

const MOST_STARTS: u32 = 2;
const POLL_INTERVAL: Duration = Duration::from_millis(100);

struct Transaction<'a, 'b> {
    run: &'a mut Run,
    parts: &'a mut Parts<'b>,
    store: &'a Store,
    source: &'a WorkSession,
    rotation: Rotation,
}

type Started = (WorkSession, Option<(Turn, Due)>);

pub(crate) fn rotate(
    run: &mut Run,
    parts: &mut Parts,
    store: &Store,
    source: &WorkSession,
    has_ended: bool,
) -> Result<Started, Error> {
    let request = parts
        .workflow
        .pending_rotation()?
        .ok_or_else(|| blocked("no rotation was requested"))?;
    let rotation = parts.workflow.rotations()?.pop();
    let unfinished = rotation.filter(|rotation| {
        !rotation.is_over() && rotation.request == request && rotation.run_id == run.run_id
    });
    let rotation = unfinished.unwrap_or_else(|| Rotation {
        rotation_id: format!("rot-{}", Uuid::new_v4()),
        run_id: run.run_id.clone(),
        request,
        source_generation: parts.generation,
        model: source.model.clone(),
        starts: 0,
        successor: None,
        code_state: None,
        manifest_sha256: None,
        tokens_after: None,
        states: Vec::new(),
    });
    let mut transaction = Transaction {
        run,
        parts,
        store,
        source,
        rotation,
    };
    let result = transaction.perform(has_ended);
    let has_moved = transaction.parts.generation != transaction.rotation.source_generation;
    if let Err(error) = &result
        && !transaction.rotation.is_transferred()
        && !has_moved
    {
        let _ = transaction.enter(match error.code {
            "RECOVERY_REQUIRED" => RotationState::RecoveryRequired,
            _ => RotationState::RotationBlocked,
        });
    }
    result
}

pub(crate) fn recover(run: &mut Run, parts: &Parts) -> Result<(), Error> {
    let owner = parts.workflow.owner()?.active_session;
    let Some(mut rotation) = parts.workflow.rotations()?.pop() else {
        return Ok(());
    };
    if rotation.successor.as_ref() != Some(&owner) {
        if let Some(successor) = &rotation.successor
            && !rotation.is_transferred()
        {
            end_session(successor)?;
        }
        return Ok(());
    }
    if rotation.state() == Some(RotationState::Resumed) {
        return Ok(());
    }
    finish(run, parts, &mut rotation)?;
    enter(parts, &mut rotation, RotationState::Resumed)
}

pub(crate) fn record_reply(
    run: &mut Run,
    parts: &Parts,
    observation: &Observation,
) -> Result<(), Error> {
    let Some(mut rotation) = parts.workflow.rotations()?.pop() else {
        return Ok(());
    };
    let is_first = rotation.successor.as_deref() == Some(&observation.session)
        && rotation.tokens_after.is_none();
    if !is_first {
        return Ok(());
    }
    rotation.tokens_after = observation.tokens;
    if rotation.state() == Some(RotationState::OwnershipTransferred) {
        rotation.enter(RotationState::Resumed);
    }
    save(parts, &rotation)?;
    record_rotations(run, parts)
}

impl Transaction<'_, '_> {
    fn perform(&mut self, has_ended: bool) -> Result<Started, Error> {
        if self.rotation.states.is_empty() {
            self.enter(RotationState::RotationRequested)?;
        }
        let material = store::rotations_directory(&self.run.run_id);
        if !self.run.material.contains(&material) {
            self.run.material.push(material);
            self.parts.save(self.run)?;
        }
        self.enter(RotationState::Quiescing)?;
        self.wait_until_quiet(has_ended)?;
        while self.rotation.starts < MOST_STARTS {
            if let Some(started) = self.start()? {
                return Ok(started);
            }
        }
        Err(blocked(
            "no new session took over the work; the current session keeps it",
        ))
    }

    fn wait_until_quiet(&self, has_ended: bool) -> Result<(), Error> {
        let started = Instant::now();
        let time_to_stop = Duration::from_secs(self.parts.config.rotation.quiet_wait_seconds);
        loop {
            let record = self.store.session(self.source.id())?;
            let stopped = record.and_then(|record| record.stopped);
            let has_tasks = stopped
                .as_ref()
                .is_some_and(|stopped| stopped.has_background_tasks);
            let has_stopped = stopped.is_some() || has_ended;
            if has_stopped && !has_tasks {
                return Ok(());
            }
            if started.elapsed() >= time_to_stop {
                return Err(blocked(match has_tasks {
                    true => {
                        "the last turn of the current session left a background task; end it and let the session finish another turn"
                    }
                    false => "the turn of the current session has not ended",
                }));
            }
            sleep(POLL_INTERVAL);
        }
    }

    fn start(&mut self) -> Result<Option<Started>, Error> {
        let code_state = self.code_state()?;
        let due = self.parts.due(self.run)?;
        let attachment = continuation_path(self.parts.workflow, &self.rotation);
        let prompt = prompt(due.action.as_ref(), Some(&attachment))?;
        if !self.has_handover(&code_state) {
            self.rotation.code_state = Some(code_state.clone());
            self.enter(RotationState::Checkpointed)?;
            let manifest = continuation::prepare(&Handover {
                workflow: self.parts.workflow,
                config: self.parts.config,
                run: self.run,
                rotation: &self.rotation,
                source: &self.source.record,
                worktree: self.store.root(),
                action: due.action.as_ref(),
                checks_to_repeat: &due.missing_checks,
                prompt: &prompt,
            })?;
            self.rotation.manifest_sha256 = Some(manifest);
            self.enter(RotationState::HandoverReady)?;
        }

        let session = self.register()?;
        self.rotation.start(session.id());
        save(self.parts, &self.rotation)?;
        self.record_start(session.id(), None)?;
        let waits = &self.parts.config.rotation;
        let time_to_exit = Duration::from_secs(waits.previous_exit_wait_seconds);
        let header = turn_header(self.run, &due);
        let started = session.start(
            self.store,
            self.parts.workflow,
            &prompt,
            &header,
            time_to_exit,
        );
        let mut turn = match started {
            Ok(turn) => turn,
            Err(error) => {
                self.record_start(session.id(), Some(EffectOutcome::NotDone))?;
                return match error.code {
                    "SESSION_NOT_STARTED" => Ok(None),
                    _ => Err(error),
                };
            }
        };
        let is_ready = self.wait_until_ready(&mut turn, session.id())?
            && continuation::verify(self.parts.workflow, &self.rotation, self.store.root()).is_ok()
            && self.code_state()? == code_state
            && !turn.has_exited();
        if !is_ready {
            if !turn.stop() {
                return Err(still_running(session.id()));
            }
            self.record_start(session.id(), Some(EffectOutcome::NotDone))?;
            return Ok(None);
        }
        self.record_start(session.id(), Some(EffectOutcome::Done))?;
        self.enter(RotationState::SuccessorReady)?;
        self.parts.check_open(self.run)?;
        let has_work = due.action.is_some();

        let workflow = self.parts.workflow;
        let owner = workflow.transfer(self.parts.generation, session.id())?;
        self.parts.generation = owner.generation;
        if !has_work && !turn.stop() {
            return Err(still_running(session.id()));
        }
        finish(self.run, self.parts, &mut self.rotation)?;
        if !has_work {
            self.enter(RotationState::Resumed)?;
        }
        Ok(Some((session, has_work.then_some((turn, due)))))
    }

    fn has_handover(&self, code_state: &str) -> bool {
        let Self {
            parts,
            store,
            rotation,
            ..
        } = self;
        rotation.code_state.as_deref() == Some(code_state)
            && rotation.manifest_sha256.is_some()
            && continuation::verify(parts.workflow, rotation, store.root()).is_ok()
    }

    fn register(&self) -> Result<WorkSession, Error> {
        let id = Uuid::new_v4().to_string();
        let record = SessionRecord {
            session: id.clone(),
            transcript: String::new(),
            generation: Some(self.parts.generation + 1),
            call: None,
            stopped: None,
            ..self.source.record.clone()
        };
        self.store
            .change_session_of(self.parts.workflow, &id, |_| Some(record.clone()))?;
        let workflow = self.parts.workflow;
        let known = workflow.read::<WorkflowRecord>(WORKFLOW_FILE)?;
        let mut known = known
            .ok_or_else(|| store::unreadable(&workflow.directory().join(WORKFLOW_FILE)))?
            .value;
        known.sessions.push(id);
        self.parts.replace(WORKFLOW_FILE, known)?;
        Ok(WorkSession {
            record,
            model: self.source.model.clone(),
        })
    }

    fn wait_until_ready(&self, turn: &mut Turn, session: &str) -> Result<bool, Error> {
        let file = self.rotation.ready_file(session);
        let started = Instant::now();
        let time_to_be_ready = Duration::from_secs(self.parts.config.rotation.ready_wait_seconds);
        while started.elapsed() < time_to_be_ready {
            if let Some(ready) = self.parts.workflow.read::<Ready>(&file)? {
                return Ok(ready.value.session == session && ready.value.problem.is_none());
            }
            if turn.has_exited() {
                return Ok(false);
            }
            sleep(POLL_INTERVAL);
        }
        Ok(false)
    }

    fn code_state(&self) -> Result<String, Error> {
        let scope = scope_file(&self.run.run_id);
        let scope = match self.parts.workflow.read::<Scope>(&scope)? {
            Some(scope) => scope.value,
            None => whole_worktree(self.store.root())?,
        };
        let objects = objects_directory(&self.parts.run_directory(self.run));
        Ok(capture(&scope, &objects)?.tree)
    }

    fn record_start(&self, session: &str, outcome: Option<EffectOutcome>) -> Result<(), Error> {
        let mut journal = self.parts.workflow.journal()?.value;
        let mut entries = journal.entries.iter_mut();
        let known =
            entries.find(|entry| entry.effect == Effect::SessionStart && entry.id == session);
        match known {
            Some(entry) => entry.outcome = outcome,
            None => journal.entries.push(JournalEntry {
                run_id: self.run.run_id.clone(),
                effect: Effect::SessionStart,
                id: session.to_owned(),
                intended_at: store::unix_time(),
                outcome,
            }),
        }
        self.parts.replace(JOURNAL_FILE, journal)
    }

    fn enter(&mut self, state: RotationState) -> Result<(), Error> {
        enter(self.parts, &mut self.rotation, state)
    }
}

fn finish(run: &mut Run, parts: &Parts, rotation: &mut Rotation) -> Result<(), Error> {
    if !rotation.is_transferred() {
        enter(parts, rotation, RotationState::OwnershipTransferred)?;
    }
    run.context_tokens = rotation.tokens_after;
    record_rotations(run, parts)?;
    parts.replace(ROTATION_FILE, None::<RotationRequest>)
}

fn record_rotations(run: &mut Run, parts: &Parts) -> Result<(), Error> {
    let rotations = parts.workflow.rotations()?.into_iter();
    let moved = rotations.filter(|one| one.run_id == run.run_id && one.is_transferred());
    run.rotations = moved
        .map(|rotation| RunRotation {
            reason: rotation.request.reason,
            tokens_before: rotation.request.tokens,
            tokens_after: rotation.tokens_after,
        })
        .collect();
    parts.save(run)
}

fn enter(parts: &Parts, rotation: &mut Rotation, state: RotationState) -> Result<(), Error> {
    rotation.enter(state);
    save(parts, rotation)
}

fn save(parts: &Parts, rotation: &Rotation) -> Result<(), Error> {
    let mut entries = parts.workflow.rotations()?;
    match entries.last_mut() {
        Some(last) if last.rotation_id == rotation.rotation_id => last.clone_from(rotation),
        _ => entries.push(rotation.clone()),
    }
    parts.replace(ROTATIONS_FILE, Rotations { entries })
}

fn whole_worktree(root: &Path) -> Result<Scope, Error> {
    let base = find_base(root, Some("HEAD"))?;
    Ok(Scope {
        root: root.to_owned(),
        base,
        goal: String::new(),
        criteria: Vec::new(),
        paths: vec![".".to_owned()],
        checks: Vec::new(),
        leaves_out_config: false,
    })
}

fn blocked(message: &str) -> Error {
    Error::source("ROTATION_BLOCKED", message)
}
