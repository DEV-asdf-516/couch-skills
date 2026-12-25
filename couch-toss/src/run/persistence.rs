use std::collections::BTreeSet;
use std::path::PathBuf;

use couch_handover::model::Error;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::rounds::Round;
use super::{LEDGER_FILE, Parts, ROUNDS, RUN_STOPPED};
use crate::evidence::{CheckResult, check_file};
use crate::ledger::Ledger;
use crate::outbound::{APPROVALS_FILE, Approvals};
use crate::snapshot::{Scope, Trees, objects_directory, run_path, scope_file};
use crate::store::{self, Effect, EffectOutcome, JournalEntry, Run, SendRecord, Stored, Workflow};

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
    pub(crate) fn save(&self, run: &Run) -> Result<(), Error> {
        save(self.workflow, self.generation, run)
    }

    pub(super) fn store_round(&self, round: Round) -> Result<(), Error> {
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
}

impl Parts<'_> {
    pub(super) fn scope(&self, run: &Run) -> Result<Scope, Error> {
        let file = scope_file(&run.run_id);
        let scope = self.workflow.read::<Scope>(&file)?;
        scope
            .map(|scope| scope.value)
            .ok_or_else(|| self.unreadable(&file))
    }

    pub(super) fn round(&self, run: &Run, number: u32) -> Result<Round, Error> {
        read_round(self.workflow, &run.run_id, number)
    }

    pub(super) fn has_material(&self, run: &Run, round: &Round) -> Result<bool, Error> {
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

    pub(super) fn position(&self, run: &Run, round: &Round) -> Result<usize, Error> {
        let mut messages = round.messages.iter();
        messages
            .position(|message| Some(&message.request_id) == run.request_id.as_ref())
            .ok_or_else(|| self.unreadable(&round_file(&run.run_id, run.round)))
    }

    pub(super) fn check_results(
        &self,
        run: &Run,
        scope: &Scope,
    ) -> Result<Vec<CheckResult>, Error> {
        let mut results = Vec::new();
        for check in &scope.checks {
            let file = check_file(&run.run_id, &check.name);
            let result = self.workflow.read::<CheckResult>(&file)?;
            results.extend(result.map(|result| result.value));
        }
        Ok(results)
    }

    pub(super) fn approvals(&self) -> Result<Approvals, Error> {
        let approvals = self.workflow.read::<Approvals>(APPROVALS_FILE)?;
        Ok(approvals.map_or_else(Approvals::default, |approvals| approvals.value))
    }

    pub(super) fn delivered(&self, run: &Run, round: &Round) -> Result<BTreeSet<String>, Error> {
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

    pub(super) fn last_send(&self, run: &Run) -> Result<Option<JournalEntry>, Error> {
        let entries = self.workflow.journal()?.value.entries;
        Ok(entries
            .into_iter()
            .rfind(|entry| entry.effect == Effect::Send && entry.run_id == run.run_id))
    }

    pub(super) fn was_sent(&self, request_id: &str) -> Result<bool, Error> {
        let journal = self.workflow.journal()?.value;
        let entry = find_send(&journal.entries, request_id);
        Ok(entry.is_some_and(|entry| entry.outcome != Some(EffectOutcome::NotDone)))
    }

    pub(super) fn has_invalid_reply(&self, request_id: &str) -> Result<bool, Error> {
        let file = store::send_file(request_id);
        let send = self.workflow.read::<SendRecord>(&file)?;
        Ok(send.is_some_and(|send| send.value.reply.is_some() && !send.value.is_accepted))
    }

    pub(crate) fn run_directory(&self, run: &Run) -> PathBuf {
        self.workflow.directory().join(run_path(&run.run_id, ""))
    }

    pub(super) fn round_directory(&self, run: &Run, number: u32) -> PathBuf {
        self.run_directory(run)
            .join(ROUNDS)
            .join(number.to_string())
    }

    pub(super) fn unreadable(&self, file: &str) -> Error {
        store::unreadable(&self.workflow.directory().join(file))
    }
}

pub(crate) fn read_round(workflow: &Workflow, run_id: &str, number: u32) -> Result<Round, Error> {
    let file = round_file(run_id, number);
    let round = workflow.read::<Round>(&file)?;
    round
        .map(|round| round.value)
        .ok_or_else(|| store::unreadable(&workflow.directory().join(file)))
}

pub(super) fn find_send<'a>(
    entries: &'a [JournalEntry],
    request_id: &str,
) -> Option<&'a JournalEntry> {
    entries
        .iter()
        .find(|entry| entry.effect == Effect::Send && entry.id == request_id)
}

pub(super) fn stored_run(workflow: &Workflow, run_id: &str) -> Result<Stored<Run>, Error> {
    let file = store::run_file(run_id);
    let run = workflow.read::<Run>(&file)?;
    run.ok_or_else(|| store::unreadable(&workflow.directory().join(file)))
}

pub(super) fn save(workflow: &Workflow, generation: u64, run: &Run) -> Result<(), Error> {
    let stored = stored_run(workflow, &run.run_id)?;
    if stored.value.outcome.is_some() {
        return Err(Error::selection(RUN_STOPPED, "the run has already ended"));
    }
    let file = store::run_file(&run.run_id);
    workflow.write(&file, generation, stored.version, run.clone())?;
    Ok(())
}

pub(super) fn change_ledger(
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
