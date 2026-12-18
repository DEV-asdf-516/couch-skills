use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use couch_handover::model::Error;
use couch_handover::snapshot::read_source;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::Config;
use crate::context::{self, Reviewed};
use crate::continuation::{continuation_path, verify};
use crate::entry::{classify, rows_until_call};
use crate::evidence::{CheckResult, Manifest, Package, Submission, check_file};
use crate::exchange::{
    Channel, Outgoing, Reply, chat_not_recorded, exchange, is_discarded, is_session_ready,
    record_outcome,
};
use crate::ledger::{DueFinding, Ledger, LedgerFinding};
use crate::occupancy::{self, Level, Observation, Source, Validity, observe};
use crate::outbound::{APPROVALS_FILE, Approvals, sha256};
use crate::protocol::{
    Artifact, ArtifactKind, CheckStatus, ContextRequest, ContextResponse, Control, Expected,
    Message as Document, Resolution, ReviewRequest, ReviewResponse, RotationReason, Split, Verdict,
    VerificationStatus, WorkStatus, new_request_id,
};
use crate::provider::Provider;
use crate::report;
use crate::rotation::{self, rotate};
use crate::session::{self, Turn, WorkSession};
use crate::snapshot::{CodeState, Scope, Trees, capture, objects_directory, run_path, scope_file};
use crate::store::{
    self, Effect, EffectOutcome, Entry, JournalEntry, Mapping, OCCUPANCY_FILE, Phase,
    ROTATION_FILE, RotationRequest, Run, RunOutcome, SendRecord, SessionRecord, StopReason, Store,
    Stored, WORKFLOW_FILE, Workflow, WorkflowRecord,
};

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Round {
    pub run_id: String,
    pub number: u32,
    pub state: CodeState,
    pub submission: String,
    pub manifests: Vec<Manifest>,
    pub messages: Vec<RoundMessage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoundMessage {
    pub request_id: String,
    pub manifest: usize,
    pub artifacts: Vec<String>,
    pub is_whole: bool,
    pub text: String,
    pub response: Option<ReviewResponse>,
}

#[derive(Debug, Default)]
pub(crate) struct Coverage {
    sent: BTreeSet<String>,
    required: BTreeMap<String, ArtifactKind>,
    inspected: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unmet {
    Approval,
    CodeState,
    Checks,
    OpenFindings,
    Artifacts,
    ChatAndLabels,
    Ownership,
    OpenRotation,
    UnknownRequest,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Due {
    pub action: Option<Action>,
    pub missing_checks: Vec<String>,
    code_state: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct TurnStart {
    due: Due,
    turns_without_progress: u32,
}

pub(crate) fn turn_header(run: &Run, due: &Due) -> serde_json::Value {
    json!({"due": due, "turns_without_progress": run.turns_without_progress})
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

pub fn resolve(
    workflow: &Workflow,
    generation: u64,
    run: &Run,
    finding: &str,
    status: WorkStatus,
    evidence: &str,
) -> Result<(), Error> {
    if !matches!(run.phase, Phase::VerifyFindings | Phase::Testing) {
        return Err(Error::selection(
            "NO_FINDING_DUE",
            "the run does not wait for work on its findings",
        ));
    }
    change_ledger(workflow, generation, &run.run_id, |ledger| {
        ledger.resolve(finding, status, evidence, run.round)
    })?;
    Ok(())
}

pub fn state_delivery(
    workflow: &Workflow,
    generation: u64,
    request_id: &str,
    was_sent: bool,
) -> Result<(), Error> {
    state(workflow, generation, request_id, was_sent, None)
}

pub fn state_sent_chat(
    workflow: &Workflow,
    generation: u64,
    request_id: &str,
    chat_url: &str,
) -> Result<(), Error> {
    state(workflow, generation, request_id, true, Some(chat_url))
}

fn state(
    workflow: &Workflow,
    generation: u64,
    request_id: &str,
    was_sent: bool,
    chat_url: Option<&str>,
) -> Result<(), Error> {
    let journal = workflow.journal()?.value;
    let entry = find_send(&journal.entries, request_id).ok_or_else(|| {
        Error::selection("REQUEST_NOT_FOUND", "the journal holds no such request")
    })?;
    let file = store::send_file(request_id);
    let record = workflow.read::<SendRecord>(&file)?;
    let is_chat_recorded = || -> Result<bool, Error> {
        let run = stored_run(workflow, &entry.run_id)?.value;
        let mapping = store::mapping_file(&run.provider);
        Ok(workflow.read::<Mapping>(&mapping)?.is_some())
    };
    if chat_url.is_some() && is_chat_recorded()? {
        return Err(Error::selection(
            "CHAT_RECORDED",
            "the chat of this workflow is already recorded; run again without --chat",
        ));
    }
    let claimed_chat =
        |value: &SendRecord| chat_url.map(str::to_owned).or(value.claimed_chat.clone());
    if was_sent
        && entry.outcome == Some(EffectOutcome::Done)
        && let Some(Stored { version, value }) = &record
        && value.reply.is_none()
        && value.collected == Some(EffectOutcome::Done)
    {
        let rearmed = SendRecord {
            running_process: None,
            collected: None,
            claimed_chat: claimed_chat(value),
            ..value.clone()
        };
        workflow.write(&file, generation, *version, rearmed)?;
        return Ok(());
    }
    let is_open = match entry.outcome {
        None | Some(EffectOutcome::Unknown) => true,
        Some(EffectOutcome::Done) => !is_chat_recorded()?,
        Some(EffectOutcome::NotDone) => false,
    };
    if !is_open {
        return Err(Error::selection(
            "DELIVERY_KNOWN",
            "it is already known whether this request was sent",
        ));
    }
    if was_sent && chat_url.is_none() && !is_chat_recorded()? {
        return Err(chat_not_recorded(request_id));
    }
    if let Some(Stored { version, value }) = record {
        let ended = SendRecord {
            running_process: None,
            claimed_chat: claimed_chat(&value),
            ..value
        };
        workflow.write(&file, generation, version, ended)?;
    } else if chat_url.is_some() {
        return Err(Error::source(
            "STATE_UNREADABLE",
            "the send record is missing",
        ));
    }
    let outcome = match was_sent {
        true => EffectOutcome::Done,
        false => EffectOutcome::NotDone,
    };
    record_outcome(workflow, generation, request_id, outcome)
}

pub fn load_ledger(workflow: &Workflow, run_id: &str) -> Result<Ledger, Error> {
    let text = workflow.read_text(&run_path(run_id, LEDGER_FILE))?;
    text.map_or_else(
        || Ok(Ledger::default()),
        |text| decode_ledger(workflow, run_id, &text),
    )
}

pub fn round_file(run_id: &str, number: u32) -> String {
    run_path(run_id, &format!("{ROUNDS}/{number}.json"))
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

    fn supervise(
        &self,
        run: &mut Run,
        session: &WorkSession,
        mut turn: Turn,
        due: &Due,
    ) -> Result<Step, Error> {
        let turns_without_progress = run.turns_without_progress;
        session::turn(&mut turn, session, |events| {
            self.check_open(run)?;
            let Some(events) = events else {
                return Ok(());
            };
            self.observe_turn(run, session, events)
        })?;
        self.count_turn(run, due, turns_without_progress)
    }

    fn settle_left_turn(
        &self,
        run: &mut Run,
        session: &WorkSession,
        events: &[serde_json::Map<String, serde_json::Value>],
        header: Option<serde_json::Value>,
    ) -> Result<Step, Error> {
        self.observe_turn(run, session, events)?;
        let started = header.and_then(|header| serde_json::from_value::<TurnStart>(header).ok());
        match started {
            Some(started) => self.count_turn(run, &started.due, started.turns_without_progress),
            None => Ok(Step::Continue),
        }
    }

    fn observe_turn(
        &self,
        run: &mut Run,
        session: &WorkSession,
        events: &[serde_json::Map<String, serde_json::Value>],
    ) -> Result<(), Error> {
        let observation = observe(session.id(), Source::EventStream, events);
        if observation.validity == Validity::Unobserved {
            return Ok(());
        }
        self.record_occupancy(run, &observation)?;
        rotation::record_reply(run, self, &observation)
    }

    fn count_turn(&self, run: &mut Run, due: &Due, before: u32) -> Result<Step, Error> {
        if self.workflow.pending_rotation()?.is_some() {
            return Ok(Step::Continue);
        }
        if self.due(run)? != *due {
            if run.turns_without_progress > 0 {
                run.turns_without_progress = 0;
                self.save(run)?;
            }
            return Ok(Step::Continue);
        }
        run.turns_without_progress = before + 1;
        let most = self.config.limits.max_no_progress_rounds;
        if run.turns_without_progress >= most {
            return self.reach_limit(run, "max_no_progress_rounds", most);
        }
        self.save(run)?;
        Ok(Step::Continue)
    }

    pub(crate) fn due(&self, run: &Run) -> Result<Due, Error> {
        let scope = self.workflow.read::<Scope>(&scope_file(&run.run_id))?;
        let Some(Stored { value: scope, .. }) = scope else {
            return Ok(Due {
                action: Some(Action::DefineScope {
                    run: run.run_id.clone(),
                }),
                missing_checks: Vec::new(),
                code_state: None,
            });
        };
        let (state, _, missing) = self.check_state(run, &scope)?;
        let finding_action = match run.phase {
            Phase::VerifyFindings => {
                let ledger = load_ledger(self.workflow, &run.run_id)?;
                self.verify_findings(run, ledger.open().filter(|finding| finding.needs_work()))
            }
            _ => None,
        };
        let prepares_round = matches!(
            run.phase,
            Phase::Init | Phase::EntryReady | Phase::Testing | Phase::VerifyFindings
        );
        let needs_checks = prepares_round && !missing.is_empty();
        let check_action = needs_checks.then(|| Action::RunChecks {
            run: run.run_id.clone(),
            checks: missing.clone(),
        });
        Ok(Due {
            action: finding_action.or(check_action),
            missing_checks: missing,
            code_state: Some(state.tree),
        })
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

    fn check_session(
        &self,
        run: &Run,
        repository: &Path,
        session: &SessionRecord,
    ) -> Result<(), Error> {
        let rows = rows_until_call(session);
        let records = rows.iter().map(|row| &row.value);
        let observation = observe(&session.session, Source::Transcript, records);
        let rotation = &self.config.rotation;
        observation.level(rotation)?;
        let record = self.workflow.read::<WorkflowRecord>(WORKFLOW_FILE)?;
        let record = record.ok_or_else(|| self.unreadable(WORKFLOW_FILE))?.value;
        let is_first_session = record.root_session == session.session;
        let mut entry = record.entry;
        if is_first_session && entry.is_none() {
            entry = Some(classify(&rows));
            self.replace(WORKFLOW_FILE, WorkflowRecord { entry, ..record })?;
        }
        if rows.is_empty() || (is_first_session && entry == Some(Entry::Unknown)) {
            return Err(occupancy::blocked(
                "the transcript of this session could not be read up to the current command",
            ));
        }

        occupancy::check_window(observation.model.as_deref(), repository, rotation)?;
        if is_first_session
            && entry == Some(Entry::Existing)
            && self.workflow.pending_rotation()?.is_none()
        {
            self.request_rotation(run, RotationReason::EntryContext, &observation, None)?;
        }
        Ok(())
    }

    fn check_occupancy(&self, run: &mut Run, session: &SessionRecord) -> Result<(), Error> {
        let transcript = read_source(Path::new(&session.transcript), true);
        let transcript = transcript
            .map_err(|_| occupancy::blocked("the transcript of this session could not be read"))?;
        let records = transcript.rows.iter().map(|row| &row.value);
        let observation = observe(&session.session, Source::Transcript, records);
        self.record_occupancy(run, &observation)
    }

    fn record_occupancy(&self, run: &mut Run, observation: &Observation) -> Result<(), Error> {
        self.replace(OCCUPANCY_FILE, observation.clone())?;
        if run.context_tokens != observation.tokens {
            run.context_tokens = observation.tokens;
            self.save(run)?;
        }
        let level = observation.level(&self.config.rotation)?;
        let Level::Rotate { overshoot } = level else {
            return Ok(());
        };
        if self.workflow.pending_rotation()?.is_some() {
            return Ok(());
        }
        let reason = RotationReason::ContextLimit;
        self.request_rotation(run, reason, observation, Some(overshoot))
    }

    fn request_rotation(
        &self,
        run: &Run,
        reason: RotationReason,
        observation: &Observation,
        overshoot_tokens: Option<u64>,
    ) -> Result<(), Error> {
        let request = RotationRequest {
            run_id: run.run_id.clone(),
            reason,
            source_session: observation.session.clone(),
            tokens: observation.tokens,
            overshoot_tokens,
            requested_at: store::unix_time(),
        };
        self.replace(ROTATION_FILE, Some(request))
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

    fn prepare_round(&self, run: &mut Run) -> Result<Step, Error> {
        let limits = &self.config.limits;
        let scope = self.scope(run)?;
        let run_directory = self.run_directory(run);
        let previous = match run.round {
            0 => None,
            number => Some(self.round(run, number)?),
        };
        let reviewed = match &previous {
            Some(round) => self.has_material(run, round)?.then_some(round),
            None => None,
        };
        let (state, results, missing) = self.check_state(run, &scope)?;
        if !missing.is_empty() {
            return Ok(Step::Act(Action::RunChecks {
                run: run.run_id.clone(),
                checks: missing,
            }));
        }

        let number = run.round + 1;
        let request_id = new_request_id();
        let approvals = self.approvals()?;
        let submission = Submission {
            scope: &scope,
            state: &state,
            reviewed_tree: reviewed.map(|round| round.state.tree.as_str()),
            checks: &results,
            run_directory: &run_directory,
        };
        let package = Package {
            request_id: &request_id,
            directory: &self.round_directory(run, number),
            max_message_bytes: limits.max_message_bytes,
            approvals: &approvals,
        };
        let manifest = Manifest::build(&submission, &package)?;
        let ledger = load_ledger(self.workflow, &run.run_id)?;
        let fingerprint = fingerprint(&manifest, &ledger);
        if reviewed.is_some_and(|round| round.submission == fingerprint) {
            run.no_progress_rounds += 1;
            run.phase = Phase::VerifyFindings;
            let most = limits.max_no_progress_rounds;
            if run.no_progress_rounds >= most {
                return self.reach_limit(run, "max_no_progress_rounds", most);
            }
            self.save(run)?;
            let action = self.verify_findings(run, ledger.open());
            return Ok(action.map_or(Step::Continue, Step::Act));
        }

        let is_whole = reviewed.is_none();
        let request = ReviewRequest {
            run_id: run.run_id.clone(),
            round: number,
            request_id: request_id.clone(),
            snapshot_id: manifest.snapshot_id.clone(),
            control: None,
            previous_snapshot_id: reviewed.map(|round| round.manifests[0].snapshot_id.clone()),
            base: manifest.base.clone(),
            code_state: manifest.code_state.clone(),
            goal: is_whole.then_some(scope.goal),
            criteria: scope.criteria.into_iter().filter(|_| is_whole).collect(),
            scope: scope.paths.into_iter().filter(|_| is_whole).collect(),
            out_of_scope: manifest
                .out_of_scope
                .iter()
                .filter(|_| is_whole)
                .cloned()
                .collect(),
            resolutions: ledger.open().filter_map(resolution).collect(),
            checks: manifest.checks.clone(),
            artifacts: Vec::new(),
            splits: Vec::new(),
        };
        let mut round = Round {
            run_id: run.run_id.clone(),
            number,
            state,
            submission: fingerprint,
            manifests: Vec::new(),
            messages: Vec::new(),
        };
        let first = |artifacts, splits| {
            Document::ReviewRequest(ReviewRequest {
                artifacts,
                splits,
                ..request
            })
        };
        round.add(manifest, is_whole, limits.max_message_bytes, first)?;
        self.store_round(round)?;

        let material = run_path(&run.run_id, &format!("{ROUNDS}/{number}"));
        if !run.material.contains(&material) {
            run.material.push(material);
        }
        run.round = number;
        run.no_progress_rounds = 0;
        run.context_requests = 0;
        run.format_corrections = 0;
        run.request_id = Some(request_id);
        self.enter(run, Phase::RequestPending)
    }

    fn ask(&self, run: &mut Run) -> Result<Step, Error> {
        let mut round = self.round(run, run.round)?;
        let position = self.position(run, &round)?;
        let message = &round.messages[position];
        let manifest = &round.manifests[message.manifest];
        let request_id = message.request_id.clone();
        let approvals = self.approvals()?;
        let ledger = load_ledger(self.workflow, &run.run_id)?;
        let coverage = Coverage::read(self.workflow, run)?;
        let unpassed = round.manifests[0].checks.iter();
        let unpassed = unpassed.filter(|check| check.status != CheckStatus::Pass);
        let channel = Channel {
            workflow: self.workflow,
            generation: self.generation,
            provider: self.provider,
            provider_name: &run.provider.clone(),
            project_url: &self.config.project_url,
            project_name: &self.config.project_name,
            approvals: &approvals,
            directory: &self.round_directory(run, run.round),
            max_reply_bytes: self.config.limits.max_reply_bytes,
        };
        let run_id = run.run_id.clone();
        let expected = Expected {
            run_id: &run_id,
            round: run.round,
            request_id: &request_id,
            snapshot_id: &manifest.snapshot_id,
            ledger: &ledger,
            uninspected_artifacts: coverage.uninspected().map(str::to_owned).collect(),
            artifacts: coverage.sent,
            unpassed_checks: unpassed.map(|check| check.name.clone()).collect(),
        };

        if !is_session_ready(self.workflow)? {
            self.enter(run, Phase::WaitingReview)?;
            let first = Expected {
                request_id: &new_request_id(),
                ..expected
            };
            let Err(error) = exchange(&channel, &Outgoing::SessionInit, &first) else {
                return Ok(Step::Continue);
            };
            let last = self.last_send(run)?;
            return match last {
                Some(last) if self.has_invalid_reply(&last.id)? => {
                    self.end(run, RunOutcome::Failed, error.code, error.message)
                }
                _ => self.stop_waiting(run, error),
            };
        }
        let was_sent = self.was_sent(&request_id)?;
        if position > 0 && !was_sent && !self.has_material(run, &round)? {
            return self.enter(run, Phase::Testing);
        }
        if position == 0 && !was_sent {
            let objects = objects_directory(&self.run_directory(run));
            let has_material = self.has_material(run, &round)?;
            let tree = capture(&self.scope(run)?, &objects)?.tree;
            if !has_material || tree != round.state.tree {
                run.round -= 1;
                run.request_id = None;
                return self.enter(run, Phase::Testing);
            }
        }

        self.enter(run, Phase::WaitingReview)?;
        let artifacts = manifest.artifacts.iter();
        let artifacts: Vec<_> = artifacts
            .filter(|artifact| message.artifacts.contains(&artifact.id))
            .collect();
        let outgoing = Outgoing::Review {
            text: &message.text,
            manifest,
            artifacts: &artifacts,
        };
        match exchange(&channel, &outgoing, &expected) {
            Ok(Reply::Review(response)) => {
                round.messages[position].response = Some(response);
                self.store_round(round)?;
                self.enter(run, Phase::ReviewValidated)
            }
            Ok(Reply::Ready(_)) => Err(self.unreadable(&round_file(&run.run_id, run.round))),
            Err(error) if !self.has_invalid_reply(&request_id)? => self.stop_waiting(run, error),
            Err(error) => match round.messages.get(position + 1) {
                Some(next) => self.request(run, next.request_id.clone()),
                None => self.correct_format(run, round, position, &error),
            },
        }
    }

    fn correct_format(
        &self,
        run: &mut Run,
        mut round: Round,
        position: usize,
        error: &Error,
    ) -> Result<Step, Error> {
        let most = self.config.limits.max_format_corrections;
        if run.format_corrections >= most {
            return self.reach_limit(run, "max_format_corrections", most);
        }
        let rejected = &round.messages[position];
        let manifest = rejected.manifest;
        let request_id = new_request_id();
        let document = Document::ContextResponse(ContextResponse {
            run_id: run.run_id.clone(),
            round: run.round,
            request_id: request_id.clone(),
            previous_request_id: rejected.request_id.clone(),
            snapshot_id: round.manifests[manifest].snapshot_id.clone(),
            control: Some(Control::FormatCorrection {
                error: error.code.to_owned(),
            }),
            items: Vec::new(),
            artifacts: Vec::new(),
            splits: Vec::new(),
            base: None,
            findings: Vec::new(),
        });
        let text = document.encode()?;
        round.messages.push(RoundMessage {
            request_id: request_id.clone(),
            manifest,
            artifacts: Vec::new(),
            is_whole: false,
            text,
            response: None,
        });
        self.store_round(round)?;
        run.format_corrections += 1;
        self.request(run, request_id)
    }

    fn follow_verdict(&self, run: &mut Run) -> Result<Step, Error> {
        let round = self.round(run, run.round)?;
        let position = self.position(run, &round)?;
        let Some(response) = &round.messages[position].response else {
            return Err(self.unreadable(&round_file(&run.run_id, run.round)));
        };
        change_ledger(self.workflow, self.generation, &run.run_id, |ledger| {
            ledger.apply(response);
            Ok(())
        })?;
        if let Some(next) = round.messages.get(position + 1) {
            return self.request(run, next.request_id.clone());
        }
        let limits = &self.config.limits;
        match response.verdict {
            Verdict::Approve => self.enter(run, Phase::FinalGate),
            Verdict::ChangesRequested => self.enter(run, Phase::VerifyFindings),
            Verdict::NeedContext if run.context_requests >= limits.max_context_requests => {
                self.reach_limit(run, "max_context_requests", limits.max_context_requests)
            }
            Verdict::NeedContext => {
                let requests = response.requests.clone();
                self.answer_context(run, round, position, &requests)
            }
        }
    }

    fn answer_context(
        &self,
        run: &mut Run,
        mut round: Round,
        position: usize,
        requests: &[ContextRequest],
    ) -> Result<Step, Error> {
        if !self.has_material(run, &round)? {
            return self.enter(run, Phase::Testing);
        }
        let scope = self.scope(run)?;
        let results = self.check_results(run, &scope)?;
        let approvals = self.approvals()?;
        let ledger = load_ledger(self.workflow, &run.run_id)?;
        let run_directory = self.run_directory(run);
        let directory = self.round_directory(run, run.round);
        let delivered = self.delivered(run, &round)?;
        let request_id = new_request_id();
        let max_message_bytes = self.config.limits.max_message_bytes;
        let reviewed = Reviewed {
            run_id: &run.run_id,
            round: run.round,
            request_id: &round.messages[position].request_id,
            submission: Submission {
                scope: &scope,
                state: &round.state,
                reviewed_tree: None,
                checks: &results,
                run_directory: &run_directory,
            },
            manifest: &round.manifests[0],
            manifest_directory: &directory,
            delivered: &delivered,
            ledger: &ledger,
        };
        let package = Package {
            request_id: &request_id,
            directory: &directory,
            max_message_bytes,
            approvals: &approvals,
        };
        let answer = context::resolve(requests, &reviewed, &package)?;
        let is_whole = answer.response.base.is_some();
        let first = |artifacts, splits| {
            Document::ContextResponse(ContextResponse {
                artifacts,
                splits,
                ..answer.response
            })
        };
        round.add(answer.manifest, is_whole, max_message_bytes, first)?;
        self.store_round(round)?;
        run.context_requests += 1;
        self.request(run, request_id)
    }

    fn pass_gate(&self, run: &mut Run) -> Result<Step, Error> {
        let unmet = self.unmet_conditions(run)?;
        if unmet.is_empty() {
            end(
                self.workflow,
                self.generation,
                run,
                RunOutcome::Completed,
                None,
            )?;
            return Ok(Step::Ended);
        }
        let is_outdated =
            |unmet: &Unmet| matches!(unmet, Unmet::Approval | Unmet::CodeState | Unmet::Checks);
        if unmet.iter().all(is_outdated) {
            return self.enter(run, Phase::Testing);
        }
        Err(Error::source(
            "FINAL_GATE_NOT_PASSED",
            format!("the approval does not complete the run; unmet: {unmet:?}"),
        ))
    }

    fn unmet_conditions(&self, run: &Run) -> Result<Vec<Unmet>, Error> {
        let round = self.round(run, run.round)?;
        let message = &round.messages[self.position(run, &round)?];
        let scope = self.scope(run)?;
        let run_directory = self.run_directory(run);
        let state = capture(&scope, &objects_directory(&run_directory))?;
        let submission = Submission {
            scope: &scope,
            state: &state,
            reviewed_tree: None,
            checks: &self.check_results(run, &scope)?,
            run_directory: &run_directory,
        };
        let package = Package {
            request_id: &message.request_id,
            directory: &self.round_directory(run, run.round),
            max_message_bytes: self.config.limits.max_message_bytes,
            approvals: &self.approvals()?,
        };
        let current = Manifest::of(&submission, &package)?;
        let is_approved = message.response.as_ref().is_some_and(|response| {
            response.verdict == Verdict::Approve && response.snapshot_id == current.snapshot_id
        });
        let has_passed = current
            .checks
            .iter()
            .all(|check| check.status == CheckStatus::Pass);
        let ledger = load_ledger(self.workflow, &run.run_id)?;
        let coverage = Coverage::read(self.workflow, run)?;
        let send = store::send_file(&message.request_id);
        let send = self.workflow.read::<SendRecord>(&send)?;
        let mapping = store::mapping_file(&run.provider);
        let mapping = self.workflow.read::<Mapping>(&mapping)?;
        let is_verified = send
            .is_some_and(|send| send.value.is_accepted && send.value.labels.are_verified())
            && mapping.is_some_and(|mapping| {
                mapping.value.project_url == self.config.project_url
                    && mapping.value.project_name == self.config.project_name
            });
        let journal = self.workflow.journal()?.value;
        let mut has_unknown = false;
        for entry in journal.entries.iter().filter(|entry| {
            entry.effect == Effect::Send
                && matches!(entry.outcome, None | Some(EffectOutcome::Unknown))
        }) {
            has_unknown |= !is_discarded(self.workflow, &entry.run_id)?;
        }

        let conditions = [
            (Unmet::Approval, is_approved),
            (Unmet::CodeState, state.tree == round.state.tree),
            (Unmet::Checks, has_passed),
            (Unmet::OpenFindings, ledger.open().next().is_none()),
            (Unmet::Artifacts, coverage.uninspected().next().is_none()),
            (Unmet::ChatAndLabels, is_verified),
            (
                Unmet::Ownership,
                self.workflow.owner()?.generation == self.generation,
            ),
            (
                Unmet::OpenRotation,
                self.workflow.pending_rotation()?.is_none(),
            ),
            (Unmet::UnknownRequest, !has_unknown),
        ];
        let unmet = conditions.into_iter().filter(|(_, is_met)| !is_met);
        Ok(unmet.map(|(condition, _)| condition).collect())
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

    pub(crate) fn save(&self, run: &Run) -> Result<(), Error> {
        save(self.workflow, self.generation, run)
    }

    fn store_round(&self, round: Round) -> Result<(), Error> {
        self.replace(&round_file(&round.run_id, round.number), round)
    }

    pub(crate) fn replace<T: Serialize + DeserializeOwned>(
        &self,
        file: &str,
        value: T,
    ) -> Result<(), Error> {
        let current = self.workflow.read::<T>(file)?;
        let version = current.map_or(0, |current| current.version);
        self.workflow.write(file, self.generation, version, value)?;
        Ok(())
    }

    fn verify_findings<'a>(
        &self,
        run: &Run,
        findings: impl Iterator<Item = &'a LedgerFinding>,
    ) -> Option<Action> {
        let due: Vec<DueFinding> = findings.map(LedgerFinding::due).collect();
        let findings: Vec<_> = due.iter().map(|finding| finding.id.clone()).collect();
        let ledger = run_path(&run.run_id, LEDGER_FILE);
        (!findings.is_empty()).then(|| Action::VerifyFindings {
            run: run.run_id.clone(),
            round: run.round,
            findings,
            ledger: self.workflow.directory().join(ledger),
            due,
        })
    }

    fn scope(&self, run: &Run) -> Result<Scope, Error> {
        let file = scope_file(&run.run_id);
        let scope = self.workflow.read::<Scope>(&file)?;
        scope
            .map(|scope| scope.value)
            .ok_or_else(|| self.unreadable(&file))
    }

    fn round(&self, run: &Run, number: u32) -> Result<Round, Error> {
        read_round(self.workflow, &run.run_id, number)
    }

    fn has_material(&self, run: &Run, round: &Round) -> Result<bool, Error> {
        let directory = self.round_directory(run, round.number);
        let mut artifacts = round.manifests.iter().flat_map(|one| &one.artifacts);
        if !artifacts.all(|artifact| directory.join(&artifact.file).exists()) {
            return Ok(false);
        }
        let trees = Trees {
            root: &self.scope(run)?.root,
            objects: &objects_directory(&self.run_directory(run)),
        };
        trees.holds(&round.state.tree)
    }

    fn position(&self, run: &Run, round: &Round) -> Result<usize, Error> {
        let mut messages = round.messages.iter();
        messages
            .position(|message| Some(&message.request_id) == run.request_id.as_ref())
            .ok_or_else(|| self.unreadable(&round_file(&run.run_id, run.round)))
    }

    fn check_results(&self, run: &Run, scope: &Scope) -> Result<Vec<CheckResult>, Error> {
        let mut results = Vec::new();
        for check in &scope.checks {
            let file = check_file(&run.run_id, &check.name);
            let result = self.workflow.read::<CheckResult>(&file)?;
            results.extend(result.map(|result| result.value));
        }
        Ok(results)
    }

    fn approvals(&self) -> Result<Approvals, Error> {
        let approvals = self.workflow.read::<Approvals>(APPROVALS_FILE)?;
        Ok(approvals.map_or_else(Approvals::default, |approvals| approvals.value))
    }

    fn delivered(&self, run: &Run, round: &Round) -> Result<BTreeSet<String>, Error> {
        let snapshot_id = &round.manifests[0].snapshot_id;
        let mut delivered = BTreeSet::new();
        for number in 1..=run.round {
            let round = self.round(run, number)?;
            for message in &round.messages {
                let manifest = &round.manifests[message.manifest];
                if manifest.snapshot_id == *snapshot_id {
                    delivered.extend(manifest.content_hashes());
                }
            }
        }
        Ok(delivered)
    }

    fn last_send(&self, run: &Run) -> Result<Option<JournalEntry>, Error> {
        let entries = self.workflow.journal()?.value.entries;
        Ok(entries
            .into_iter()
            .rfind(|entry| entry.effect == Effect::Send && entry.run_id == run.run_id))
    }

    fn was_sent(&self, request_id: &str) -> Result<bool, Error> {
        let journal = self.workflow.journal()?.value;
        let entry = find_send(&journal.entries, request_id);
        Ok(entry.is_some_and(|entry| entry.outcome != Some(EffectOutcome::NotDone)))
    }

    fn has_invalid_reply(&self, request_id: &str) -> Result<bool, Error> {
        let file = store::send_file(request_id);
        let send = self.workflow.read::<SendRecord>(&file)?;
        Ok(send.is_some_and(|send| send.value.reply.is_some() && !send.value.is_accepted))
    }

    pub(crate) fn run_directory(&self, run: &Run) -> PathBuf {
        self.workflow.directory().join(run_path(&run.run_id, ""))
    }

    fn round_directory(&self, run: &Run, number: u32) -> PathBuf {
        self.run_directory(run)
            .join(ROUNDS)
            .join(number.to_string())
    }

    fn unreadable(&self, file: &str) -> Error {
        store::unreadable(&self.workflow.directory().join(file))
    }
}

impl Round {
    fn add(
        &mut self,
        manifest: Manifest,
        is_whole: bool,
        max_message_bytes: u64,
        first: impl FnOnce(Vec<Artifact>, Vec<Split>) -> Document,
    ) -> Result<(), Error> {
        let mut groups = manifest.messages(max_message_bytes);
        if groups.is_empty() {
            groups.push(Vec::new());
        }
        let count = groups.len();
        let mut first = Some(first);
        let mut request_id = manifest.request_id.clone();
        for (index, group) in groups.into_iter().enumerate() {
            let is_in_group = |split: &&Split| group.iter().any(|one| one.id == split.artifact_id);
            let splits = manifest
                .splits
                .iter()
                .filter(is_in_group)
                .cloned()
                .collect();
            let ids = group.iter().map(|artifact| artifact.id.clone()).collect();
            let artifacts = group.into_iter().cloned().collect();
            let mut document = match first.take() {
                Some(first) => first(artifacts, splits),
                None => {
                    let previous_request_id = std::mem::replace(&mut request_id, new_request_id());
                    Document::ContextResponse(ContextResponse {
                        run_id: self.run_id.clone(),
                        round: self.number,
                        request_id: request_id.clone(),
                        previous_request_id,
                        snapshot_id: manifest.snapshot_id.clone(),
                        control: None,
                        items: Vec::new(),
                        artifacts,
                        splits,
                        base: None,
                        findings: Vec::new(),
                    })
                }
            };
            if count > 1
                && let Document::ReviewRequest(ReviewRequest { control, .. })
                | Document::ContextResponse(ContextResponse { control, .. }) = &mut document
            {
                *control = Some(Control::MoreParts {
                    part: index as u32 + 1,
                    parts: count as u32,
                });
            }
            let text = document.encode()?;
            self.messages.push(RoundMessage {
                request_id: request_id.clone(),
                manifest: self.manifests.len(),
                artifacts: ids,
                is_whole: is_whole && index == 0,
                text,
                response: None,
            });
        }
        self.manifests.push(manifest);
        Ok(())
    }
}

impl Coverage {
    pub(crate) fn read(workflow: &Workflow, run: &Run) -> Result<Self, Error> {
        let mut coverage = Self::default();
        for number in 1..=run.round {
            let round = read_round(workflow, &run.run_id, number)?;
            coverage
                .required
                .retain(|_, kind| *kind != ArtifactKind::TestLog);
            for message in &round.messages {
                if message.is_whole {
                    coverage.required.clear();
                }
                let artifacts = round.manifests[message.manifest].artifacts.iter();
                let required = artifacts.filter(|artifact| artifact.required);
                let required = required.map(|artifact| (artifact.id.clone(), artifact.kind));
                coverage.required.extend(required);
                coverage.sent.extend(message.artifacts.iter().cloned());
                let rows = message.response.iter().flat_map(|one| &one.verification);
                let inspected = rows.filter(|row| row.status == VerificationStatus::Inspected);
                let inspected = inspected.map(|row| row.artifact_id.clone());
                coverage.inspected.extend(inspected);
                let is_current = Some(&message.request_id) == run.request_id.as_ref();
                if number == run.round && is_current {
                    break;
                }
            }
        }
        Ok(coverage)
    }

    pub(crate) fn uninspected(&self) -> impl Iterator<Item = &str> {
        let required = self.required.keys();
        required
            .filter(|id| !self.inspected.contains(*id))
            .map(String::as_str)
    }
}

pub(crate) fn read_round(workflow: &Workflow, run_id: &str, number: u32) -> Result<Round, Error> {
    let file = round_file(run_id, number);
    let round = workflow.read::<Round>(&file)?;
    round
        .map(|round| round.value)
        .ok_or_else(|| store::unreadable(&workflow.directory().join(file)))
}

fn stored_run(workflow: &Workflow, run_id: &str) -> Result<Stored<Run>, Error> {
    let file = store::run_file(run_id);
    let run = workflow.read::<Run>(&file)?;
    run.ok_or_else(|| store::unreadable(&workflow.directory().join(file)))
}

fn save(workflow: &Workflow, generation: u64, run: &Run) -> Result<(), Error> {
    let stored = stored_run(workflow, &run.run_id)?;
    if stored.value.outcome.is_some() {
        return Err(Error::selection(RUN_STOPPED, "the run has already ended"));
    }
    let file = store::run_file(&run.run_id);
    workflow.write(&file, generation, stored.version, run.clone())?;
    Ok(())
}

fn change_ledger(
    workflow: &Workflow,
    generation: u64,
    run_id: &str,
    change: impl FnOnce(&mut Ledger) -> Result<(), Error>,
) -> Result<(), Error> {
    let file = run_path(run_id, LEDGER_FILE);
    let previous = workflow.read_text(&file)?;
    let mut ledger = match &previous {
        Some(text) => decode_ledger(workflow, run_id, text)?,
        None => Ledger::default(),
    };
    change(&mut ledger)?;
    workflow.write_text(&file, generation, previous.as_deref(), &ledger.encode()?)
}

fn decode_ledger(workflow: &Workflow, run_id: &str, text: &str) -> Result<Ledger, Error> {
    Ledger::decode(text).map_err(|_| {
        let file = run_path(run_id, LEDGER_FILE);
        store::unreadable(&workflow.directory().join(file))
    })
}

fn find_send<'a>(entries: &'a [JournalEntry], request_id: &str) -> Option<&'a JournalEntry> {
    entries
        .iter()
        .find(|entry| entry.effect == Effect::Send && entry.id == request_id)
}

fn resolution(finding: &LedgerFinding) -> Option<Resolution> {
    Some(Resolution {
        id: finding.id.clone(),
        status: finding.work_status?,
        evidence: finding.evidence.clone()?,
    })
}

fn fingerprint(manifest: &Manifest, ledger: &Ledger) -> String {
    let findings: Vec<_> = ledger
        .open()
        .map(|finding| {
            json!([
                finding.id,
                finding.severity,
                finding.path,
                finding.line,
                finding.issue,
                finding.fix,
                finding.work_status,
                finding.evidence,
            ])
        })
        .collect();
    sha256(
        json!([manifest.snapshot_id, findings])
            .to_string()
            .as_bytes(),
    )
}
