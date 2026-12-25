use couch_handover::model::Error;

use super::persistence::{change_ledger, find_send, stored_run};
use crate::exchange::{chat_not_recorded, record_outcome};
use crate::ledger::LedgerFinding;
use crate::protocol::{Resolution, WorkStatus};
use crate::store::{self, EffectOutcome, Mapping, Phase, Run, SendRecord, Stored, Workflow};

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

pub(super) fn resolution(finding: &LedgerFinding) -> Option<Resolution> {
    Some(Resolution {
        id: finding.id.clone(),
        status: finding.work_status?,
        evidence: finding.evidence.clone()?,
    })
}
