use couch_handover::model::Error;

use super::approval::Coverage;
use super::persistence::{load_ledger, round_file};
use super::rounds::{Round, RoundMessage};
use super::{Parts, Step};
use crate::context::{self, Reviewed};
use crate::evidence::{Manifest, Package, Submission};
use crate::exchange::{Channel, Outgoing, Reply, exchange, is_session_ready};
use crate::protocol::{
    Artifact, CheckStatus, ContextRequest, ContextResponse, Control, Expected, Message as Document,
    ReviewRequest, Split, new_request_id,
};
use crate::snapshot::{capture, objects_directory};
use crate::store::{Phase, Run, RunOutcome};

impl Parts<'_> {
    pub(super) fn ask(&self, run: &mut Run) -> Result<Step, Error> {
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
}

impl Parts<'_> {
    pub(super) fn answer_context(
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
}

impl Round {
    pub(super) fn add(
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
