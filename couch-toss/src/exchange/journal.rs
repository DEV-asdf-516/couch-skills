use std::path::Path;

use couch_handover::model::Error;

use super::{Channel, SEND_UNKNOWN, chat_not_recorded, send_unknown};
use crate::provider::{Chat, Delivery, Labels, Mode};
use crate::store::{
    self, Effect, EffectOutcome, JOURNAL_FILE, JournalEntry, Run, RunOutcome, SendRecord, Workflow,
};

pub fn is_session_ready(workflow: &Workflow) -> Result<bool, Error> {
    let sends = sends(workflow)?;
    Ok(sends
        .iter()
        .any(|send| send.is_session_init && send.is_accepted))
}

pub fn record_outcome(
    workflow: &Workflow,
    generation: u64,
    request_id: &str,
    outcome: EffectOutcome,
) -> Result<(), Error> {
    let mut journal = workflow.journal()?;
    let entry = journal
        .value
        .entries
        .iter_mut()
        .find(|entry| entry.effect == Effect::Send && entry.id == request_id)
        .ok_or_else(|| {
            Error::selection("REQUEST_NOT_FOUND", "the journal holds no such request")
        })?;
    entry.outcome = Some(outcome);
    workflow.write(JOURNAL_FILE, generation, journal.version, journal.value)?;
    Ok(())
}

impl Channel<'_> {
    pub(super) fn check_running_process(&self, run_id: &str) -> Result<(), Error> {
        let sends = sends(self.workflow)?;
        let running = sends
            .iter()
            .filter(|send| send.run_id == run_id)
            .find_map(|send| Some((&send.request_id, send.running_process?)));
        let Some((request_id, process)) = running else {
            return Ok(());
        };
        Err(Error::source(
            SEND_UNKNOWN,
            format!(
                "the browser session of {request_id} did not end; its process {process} may still run"
            ),
        ))
    }

    pub(super) fn check_earlier_sends(
        &self,
        entries: &[JournalEntry],
        chat: Option<&Chat>,
        is_session_init: bool,
    ) -> Result<(), Error> {
        let is_open = |entry: &JournalEntry| match entry.outcome {
            None | Some(EffectOutcome::Unknown) => true,
            Some(EffectOutcome::Done) => chat.is_none(),
            Some(EffectOutcome::NotDone) => false,
        };
        let mut open = None;
        for entry in entries.iter().filter(|entry| entry.effect == Effect::Send) {
            if is_open(entry) && !is_discarded(self.workflow, &entry.run_id)? {
                open = Some(entry);
                break;
            }
        }
        if let Some(open) = open {
            return Err(match open.outcome {
                Some(EffectOutcome::Done) => chat_not_recorded(&open.id),
                _ => send_unknown(&open.id),
            });
        }
        if !is_session_init && !is_session_ready(self.workflow)? {
            return Err(Error::selection(
                "SESSION_NOT_READY",
                "no SESSION_INIT passed every check in this chat",
            ));
        }
        Ok(())
    }
}

impl Channel<'_> {
    pub(super) fn session_inits(&self, run_id: &str) -> Result<Vec<SendRecord>, Error> {
        let mut sends = sends(self.workflow)?;
        sends.retain(|send| send.is_session_init && send.run_id == run_id);
        Ok(sends)
    }

    pub(super) fn record_intent(&self, run_id: &str, request_id: &str) -> Result<(), Error> {
        let mut journal = self.workflow.journal()?;
        let entries = &mut journal.value.entries;
        entries.retain(|entry| entry.effect != Effect::Send || entry.id != request_id);
        entries.push(JournalEntry {
            run_id: run_id.to_owned(),
            effect: Effect::Send,
            id: request_id.to_owned(),
            intended_at: store::unix_time(),
            outcome: None,
        });
        self.workflow.write(
            JOURNAL_FILE,
            self.generation,
            journal.version,
            journal.value,
        )?;
        Ok(())
    }

    pub(super) fn record_delivery(
        &self,
        delivery: &Delivery,
        record: &mut SendRecord,
        mode: Mode,
    ) -> Result<(), Error> {
        let labels = std::mem::take(&mut record.labels);
        record.labels = match mode {
            Mode::Send => delivery.labels.clone(),
            Mode::Collect => labels.or(Labels {
                after_reply: delivery.labels.after_reply.clone(),
                ..Labels::default()
            }),
        };
        record.running_process = delivery.running_process;
        self.write_record(record)
    }

    pub(super) fn record_reply(
        &self,
        request_id: &str,
        path: &Path,
        is_valid: bool,
    ) -> Result<(), Error> {
        let file = store::send_file(request_id);
        let record = self.workflow.read::<SendRecord>(&file)?;
        let Some(mut record) = record.map(|stored| stored.value) else {
            return Err(Error::source(
                "STATE_UNREADABLE",
                "the send record is missing",
            ));
        };
        let relative = path.strip_prefix(self.workflow.directory()).unwrap_or(path);
        record.reply = Some(relative.to_string_lossy().into_owned());
        record.is_accepted = is_valid;
        self.write_record(&record)
    }

    pub(super) fn write_record(&self, record: &SendRecord) -> Result<(), Error> {
        let file = store::send_file(&record.request_id);
        let current = self.workflow.read::<SendRecord>(&file)?;
        let version = current.map_or(0, |current| current.version);
        self.workflow
            .write(&file, self.generation, version, record.clone())?;
        Ok(())
    }
}

pub fn is_discarded(workflow: &Workflow, run_id: &str) -> Result<bool, Error> {
    let run = workflow.read::<Run>(&store::run_file(run_id))?;
    Ok(run.is_some_and(|run| run.value.outcome == Some(RunOutcome::Discarded)))
}

fn sends(workflow: &Workflow) -> Result<Vec<SendRecord>, Error> {
    let mut sends = Vec::new();
    for entry in workflow.journal()?.value.entries {
        if entry.effect == Effect::Send
            && let Some(record) = workflow.read::<SendRecord>(&store::send_file(&entry.id))?
        {
            sends.push(record.value);
        }
    }
    Ok(sends)
}
