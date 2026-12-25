use std::path::Path;

use couch_handover::model::Error;
use couch_handover::snapshot::read_source;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::persistence::load_ledger;
use super::{Action, LEDGER_FILE, Parts, Step};
use crate::entry::{classify, rows_until_call};
use crate::ledger::{DueFinding, LedgerFinding};
use crate::occupancy::{self, Level, Observation, Source, Validity, observe};
use crate::protocol::RotationReason;
use crate::rotation;
use crate::session::{self, Turn, WorkSession};
use crate::snapshot::{Scope, run_path, scope_file};
use crate::store::{
    self, Entry, OCCUPANCY_FILE, Phase, ROTATION_FILE, RotationRequest, Run, SessionRecord, Stored,
    WORKFLOW_FILE, WorkflowRecord,
};

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Due {
    pub action: Option<Action>,
    pub missing_checks: Vec<String>,
    pub(super) code_state: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct TurnStart {
    due: Due,
    turns_without_progress: u32,
}

pub(crate) fn turn_header(run: &Run, due: &Due) -> serde_json::Value {
    json!({"due": due, "turns_without_progress": run.turns_without_progress})
}

impl Parts<'_> {
    pub(super) fn supervise(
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

    pub(super) fn settle_left_turn(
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
}

impl Parts<'_> {
    pub(super) fn check_session(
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

    pub(super) fn check_occupancy(
        &self,
        run: &mut Run,
        session: &SessionRecord,
    ) -> Result<(), Error> {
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
}

impl Parts<'_> {
    pub(super) fn verify_findings<'a>(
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
}
