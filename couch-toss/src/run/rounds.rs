use couch_handover::model::Error;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::persistence::{change_ledger, load_ledger, round_file};
use super::state::resolution;
use super::{Action, Parts, ROUNDS, Step};
use crate::evidence::{Manifest, Package, Submission};
use crate::ledger::Ledger;
use crate::outbound::sha256;
use crate::protocol::{
    Message as Document, ReviewRequest, ReviewResponse, Verdict, new_request_id,
};
use crate::snapshot::{CodeState, run_path};
use crate::store::{Phase, Run};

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

impl Parts<'_> {
    pub(super) fn prepare_round(&self, run: &mut Run) -> Result<Step, Error> {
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
}

impl Parts<'_> {
    pub(super) fn follow_verdict(&self, run: &mut Run) -> Result<Step, Error> {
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
            ])
        })
        .collect();
    sha256(
        json!([manifest.snapshot_id, findings])
            .to_string()
            .as_bytes(),
    )
}
