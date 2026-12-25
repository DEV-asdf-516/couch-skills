mod approval;
mod persistence;
mod requests;
mod rounds;
mod state;
mod turns;

use std::path::{Path, PathBuf};
use std::time::Duration;

use couch_handover::model::Error;
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::continuation::{continuation_path, verify};
use crate::evidence::{CheckResult, check_file};
use crate::ledger::DueFinding;
use crate::occupancy;
use crate::provider::Provider;
use crate::report;
use crate::rotation::{self, rotate};
use crate::session::{self, WorkSession};
use crate::snapshot::{CodeState, Scope, capture, objects_directory, run_path, scope_file};
use crate::store::{
    self, Effect, Phase, Run, RunOutcome, SendRecord, SessionRecord, StopReason, Store, Stored,
    Workflow,
};

pub(crate) use approval::Coverage;
pub(crate) use persistence::read_round;
pub use persistence::{load_ledger, round_file};
use persistence::{save, stored_run};
pub use rounds::{Round, RoundMessage};
pub use state::{resolve, state_delivery, state_sent_chat};
pub(crate) use turns::{Due, turn_header};

pub(crate) const LEDGER_FILE: &str = "findings.toon";
const REPORT_FILE: &str = "report.txt";
const ROUNDS: &str = "rounds";
const RUN_STOPPED: &str = "RUN_STOPPED";

#[derive(Clone, Copy)]
pub struct Parts<'a> {
    pub workflow: &'a Workflow,
    pub generation: u64,
    pub provider: &'a dyn Provider,
    pub config: &'a Config,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Continue,
    Act(Action),
    Ended,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Action {
    DefineScope {
        run: String,
    },
    VerifyFindings {
        run: String,
        round: u32,
        findings: Vec<String>,
        ledger: PathBuf,
        #[serde(default)]
        due: Vec<DueFinding>,
    },
    RunChecks {
        run: String,
        checks: Vec<String>,
    },
}

pub fn drive(
    run: &mut Run,
    parts: &Parts,
    store: &Store,
    caller: &SessionRecord,
) -> Result<Step, Error> {
    let mut parts = *parts;
    let step = parts.drive(run, store, caller);
    parts.settle(run, step)
}

pub fn advance(run: &mut Run, parts: &Parts) -> Result<Step, Error> {
    let step = parts.step(run);
    parts.settle(run, step)
}

pub fn end(
    workflow: &Workflow,
    generation: u64,
    run: &mut Run,
    outcome: RunOutcome,
    stop: Option<StopReason>,
) -> Result<(), Error> {
    run.outcome = Some(outcome);
    run.stop = stop;
    run.ended_at = Some(store::unix_time());
    save(workflow, generation, run)?;
    write_report(workflow, generation, run)
}

pub fn discard(workflow: &Workflow, generation: u64, run_id: &str) -> Result<Run, Error> {
    let Stored {
        version,
        value: mut run,
    } = stored_run(workflow, run_id)?;
    if run.outcome.is_some() && !run.can_continue() {
        return Err(Error::selection(
            "RUN_NOT_FOUND",
            "the workflow has no open or resumable run",
        ));
    }
    let journal = workflow.journal()?.value;
    let sends = journal.entries.iter();
    for entry in sends.filter(|entry| entry.effect == Effect::Send && entry.run_id == run_id) {
        let record = workflow.read::<SendRecord>(&store::send_file(&entry.id))?;
        if let Some(process) = record.and_then(|record| record.value.running_process) {
            return Err(Error::source(
                "SEND_UNKNOWN",
                format!(
                    "the browser session of {id} did not end; its process {process} may still run; once it has ended, run again with --sent {id} or --not-sent {id}, then discard the run",
                    id = entry.id
                ),
            ));
        }
    }
    run.outcome = Some(RunOutcome::Discarded);
    run.stop = Some(StopReason {
        code: "DISCARDED_BY_USER".to_owned(),
        message: "the run was discarded on request; the next run command starts a new run"
            .to_owned(),
    });
    run.ended_at = Some(store::unix_time());
    workflow.write(&store::run_file(run_id), generation, version, run.clone())?;
    write_report(workflow, generation, &run)?;
    Ok(run)
}

fn write_report(workflow: &Workflow, generation: u64, run: &Run) -> Result<(), Error> {
    let report = report::render(workflow, run)?;
    let file = run_path(&run.run_id, REPORT_FILE);
    let previous = workflow.read_text(&file)?;
    workflow.write_text(&file, generation, previous.as_deref(), &report)
}

impl Parts<'_> {
    fn settle(&self, run: &mut Run, step: Result<Step, Error>) -> Result<Step, Error> {
        let step = match step {
            Err(error) => self.stop(run, error),
            step => step,
        };
        match step {
            Err(error) if error.code == RUN_STOPPED => {
                *run = stored_run(self.workflow, &run.run_id)?.value;
                Ok(Step::Ended)
            }
            step => step,
        }
    }

    fn drive(
        &mut self,
        run: &mut Run,
        store: &Store,
        caller: &SessionRecord,
    ) -> Result<Step, Error> {
        rotation::recover(run, self)?;
        let time_to_exit = self.config.rotation.previous_exit_wait_seconds;
        let time_to_exit = Duration::from_secs(time_to_exit);
        let owner = self.workflow.owner()?.active_session;
        let mut successor = None;
        if owner == caller.session {
            self.check_session(run, store.root(), caller)?;
        } else {
            let session = WorkSession::of(store, self.workflow, &owner)?;
            let rotation = &self.config.rotation;
            occupancy::check_window(Some(&session.model), store.root(), rotation)?;
            let settled =
                session.wait_until_ended(self.workflow, time_to_exit, |events, header| {
                    self.settle_left_turn(run, &session, events, header)
                })?;
            if settled == Step::Ended {
                return Ok(Step::Ended);
            }
            successor = Some(session);
        }
        loop {
            if successor.is_none() {
                self.check_occupancy(run, caller)?;
            }
            if self.workflow.pending_rotation()?.is_some() {
                let most = self.config.limits.max_rotations;
                if run.rotations.len() >= most as usize {
                    return self.reach_limit(run, "max_rotations", most);
                }
                let has_ended = successor.is_some();
                let source = successor.as_ref().map_or(&*caller.session, WorkSession::id);
                let source = WorkSession::of(store, self.workflow, source)?;
                let (session, turn) = rotate(run, self, store, &source, has_ended)?;
                if let Some((turn, due)) = turn
                    && self.supervise(run, &session, turn, &due)? == Step::Ended
                {
                    return Ok(Step::Ended);
                }
                successor = Some(session);
                continue;
            }
            match (advance(run, self)?, &successor) {
                (Step::Continue, _) => {}
                (Step::Act(action), Some(session)) => {
                    let due = Due {
                        action: Some(action),
                        ..self.due(run)?
                    };
                    let rotation = self.workflow.rotation_to(session.id())?;
                    let unread = rotation.filter(|rotation| rotation.tokens_after.is_none());
                    let attachment = unread
                        .map(|rotation| {
                            verify(self.workflow, &rotation, store.root())?;
                            Ok(continuation_path(self.workflow, &rotation))
                        })
                        .transpose()?;
                    let prompt = session::prompt(due.action.as_ref(), attachment.as_deref())?;
                    let header = turn_header(run, &due);
                    let turn =
                        session.start(store, self.workflow, &prompt, &header, time_to_exit)?;
                    if self.supervise(run, session, turn, &due)? == Step::Ended {
                        return Ok(Step::Ended);
                    }
                }
                (step, _) => return Ok(step),
            }
        }
    }

    fn check_state(
        &self,
        run: &Run,
        scope: &Scope,
    ) -> Result<(CodeState, Vec<CheckResult>, Vec<String>), Error> {
        let state = capture(scope, &objects_directory(&self.run_directory(run)))?;
        let results = self.check_results(run, scope)?;
        let is_current = |name: &str, command: &[String]| {
            results.iter().any(|result| {
                result.name == name && result.command == command && result.after == state.tree
            })
        };
        let missing = scope.checks.iter();
        let missing = missing
            .filter(|check| !is_current(&check.name, &check.command))
            .map(|check| check.name.clone())
            .collect();
        Ok((state, results, missing))
    }

    pub(crate) fn check_open(&self, run: &Run) -> Result<(), Error> {
        match stored_run(self.workflow, &run.run_id)?.value.outcome {
            None => Ok(()),
            Some(_) => Err(Error::selection(RUN_STOPPED, "the run has already ended")),
        }
    }

    fn step(&self, run: &mut Run) -> Result<Step, Error> {
        if run.outcome.is_some() {
            return Ok(Step::Ended);
        }
        match run.phase {
            Phase::Init => {
                let checks = check_file(&run.run_id, "");
                let objects = run_path(&run.run_id, "");
                let objects = objects_directory(Path::new(&objects));
                let paths = [Path::new(&checks).parent(), Some(&objects)];
                let paths = paths.into_iter().flatten();
                run.material = paths
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect();
                self.enter(run, Phase::EntryReady)
            }
            Phase::EntryReady => {
                let scope = self.workflow.read::<Scope>(&scope_file(&run.run_id))?;
                if scope.is_none() {
                    return Ok(Step::Act(Action::DefineScope {
                        run: run.run_id.clone(),
                    }));
                }
                self.enter(run, Phase::Testing)
            }
            Phase::Testing => self.prepare_round(run),
            Phase::RequestPending | Phase::WaitingReview => self.ask(run),
            Phase::ReviewValidated => self.follow_verdict(run),
            Phase::VerifyFindings => {
                let ledger = load_ledger(self.workflow, &run.run_id)?;
                let due = ledger.open().filter(|finding| finding.needs_work());
                match self.verify_findings(run, due) {
                    Some(action) => Ok(Step::Act(action)),
                    None => self.enter(run, Phase::Testing),
                }
            }
            Phase::FinalGate => self.pass_gate(run),
        }
    }

    fn stop(&self, run: &mut Run, error: Error) -> Result<Step, Error> {
        if matches!(
            error.code,
            RUN_STOPPED | "STALE_VERSION" | "STALE_GENERATION"
        ) {
            return Err(error);
        }
        *run = stored_run(self.workflow, &run.run_id)?.value;
        let outcome = match error.code {
            "MODEL_NOT_VERIFIED" | "STATE_UNREADABLE" => RunOutcome::Failed,
            _ => RunOutcome::Blocked,
        };
        self.end(run, outcome, error.code, error.message)
    }

    fn stop_waiting(&self, run: &mut Run, error: Error) -> Result<Step, Error> {
        let most = self.config.limits.max_reply_minutes;
        let last = self.last_send(run)?;
        let Some(last) = last.filter(|_| error.code == "REPLY_NOT_COLLECTED") else {
            return Err(error);
        };
        let waited = store::unix_time().saturating_sub(last.intended_at);
        if waited < u64::from(most) * 60 {
            return Err(error);
        }
        let message = format!(
            "the limit {most} of max_reply_minutes is reached; {id} was sent but its reply was not collected; once the reply is complete in the chat, run again with --sent {id}",
            id = last.id
        );
        self.end(run, RunOutcome::LimitReached, "max_reply_minutes", message)
    }

    fn reach_limit(&self, run: &mut Run, counter: &str, limit: u32) -> Result<Step, Error> {
        let message = format!("the limit {limit} of {counter} is reached");
        self.end(run, RunOutcome::LimitReached, counter, message)
    }

    fn end(
        &self,
        run: &mut Run,
        outcome: RunOutcome,
        code: &str,
        message: String,
    ) -> Result<Step, Error> {
        let stop = StopReason {
            code: code.to_owned(),
            message,
        };
        end(self.workflow, self.generation, run, outcome, Some(stop))?;
        Ok(Step::Ended)
    }

    fn enter(&self, run: &mut Run, phase: Phase) -> Result<Step, Error> {
        run.phase = phase;
        self.save(run)?;
        Ok(Step::Continue)
    }

    fn request(&self, run: &mut Run, request_id: String) -> Result<Step, Error> {
        run.request_id = Some(request_id);
        self.enter(run, Phase::RequestPending)
    }
}
