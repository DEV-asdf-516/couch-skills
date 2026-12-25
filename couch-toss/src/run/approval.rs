use std::collections::{BTreeMap, BTreeSet};

use couch_handover::model::Error;

use super::persistence::{load_ledger, read_round};
use super::{Parts, Step, end};
use crate::evidence::{Manifest, Package, Submission};
use crate::exchange::is_discarded;
use crate::protocol::{ArtifactKind, CheckStatus, Verdict, VerificationStatus};
use crate::snapshot::{capture, objects_directory};
use crate::store::{
    self, Effect, EffectOutcome, Mapping, Phase, Run, RunOutcome, SendRecord, Workflow,
};

#[derive(Debug, Default)]
pub(crate) struct Coverage {
    pub(super) sent: BTreeSet<String>,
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

impl Parts<'_> {
    pub(super) fn pass_gate(&self, run: &mut Run) -> Result<Step, Error> {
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
