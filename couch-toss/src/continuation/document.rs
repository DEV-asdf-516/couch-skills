use couch_handover::model::Error;
use couch_handover::tokens::Tokenizer;
use serde_json::{Value, json};

use super::{HANDOVER_FILE, Handover, blocked, events, text_of, turn_of};
use crate::protocol::{Budget, Continuation, FileReference, Message, RotationReason, UserMessage};
use crate::run::{LEDGER_FILE, load_ledger, read_round};
use crate::snapshot::{Scope, run_path, scope_file};
use crate::store::{self, Effect, EffectOutcome, Mapping, WORKFLOW_FILE, WorkflowRecord};

const TOKENS_BESIDE_TEXT: usize = 8;

impl Handover<'_> {
    pub(super) fn document(&self, handover_file: FileReference) -> Result<Continuation, Error> {
        let Self {
            workflow,
            config,
            run,
            rotation,
            ..
        } = self;
        let record = workflow.read::<WorkflowRecord>(WORKFLOW_FILE)?;
        let record = record
            .ok_or_else(|| store::unreadable(&workflow.directory().join(WORKFLOW_FILE)))?
            .value;
        let scope = workflow.read::<Scope>(&scope_file(&run.run_id))?;
        let scope = scope.map(|scope| scope.value);
        let mapping = workflow.read::<Mapping>(&store::mapping_file(&run.provider))?;
        let ledger = load_ledger(workflow, &run.run_id)?;

        let mut references = vec![handover_file];
        let ledger_file = run_path(&run.run_id, LEDGER_FILE);
        if let Some(text) = workflow.read_text(&ledger_file)? {
            references.push(self.reference(LEDGER_FILE, &ledger_file, &text));
        }
        let entry = workflow.rotations()?.into_iter().find(|entry| {
            entry.is_transferred() && entry.request.reason == RotationReason::EntryContext
        });
        if let Some(entry) = entry {
            let file = entry.file(HANDOVER_FILE);
            if let Some(text) = workflow.read_text(&file)? {
                references.push(self.reference(&entry.rotation_id, &file, &text));
            }
        }

        Ok(Continuation {
            workflow_id: record.workflow_id,
            rotation_id: rotation.rotation_id.clone(),
            root_session_id: record.root_session,
            source_session_id: rotation.request.source_session.clone(),
            source_generation: rotation.source_generation,
            reason: rotation.request.reason,
            observed_context_tokens: rotation.request.tokens,
            worktree: self.worktree.to_string_lossy().into_owned(),
            code_state: rotation.code_state.clone(),
            run_id: Some(run.run_id.clone()),
            provider: run.provider.clone(),
            project_url: Some(config.project_url.clone()),
            chat_url: mapping.map(|mapping| mapping.value.chat_url),
            round: (run.round > 0).then_some(run.round),
            phase: text_of(&json!(run.phase)),
            snapshot_id: self.snapshot_id()?,
            request_id: run.request_id.clone(),
            request_state: self.request_state()?,
            next_action: match self.action {
                Some(action) => text_of(&json!(action)["action"]),
                None => "NONE".to_owned(),
            },
            goal: scope.as_ref().map(|scope| scope.goal.clone()),
            scope: scope
                .as_ref()
                .map_or_else(Vec::new, |one| one.paths.clone()),
            constraints: scope.map_or_else(Vec::new, |scope| scope.criteria),
            findings: ledger.open().cloned().collect(),
            checks_to_repeat: self.checks_to_repeat.to_vec(),
            budgets: self.budgets(),
            messages: Vec::new(),
            omitted_turns: Vec::new(),
            references,
        })
    }

    fn snapshot_id(&self) -> Result<Option<String>, Error> {
        let run = self.run;
        if run.round == 0 {
            return Ok(None);
        }
        let round = read_round(self.workflow, &run.run_id, run.round)?;
        let mut messages = round.messages.iter();
        let message = messages.find(|message| Some(&message.request_id) == run.request_id.as_ref());
        Ok(message.map(|message| round.manifests[message.manifest].snapshot_id.clone()))
    }

    fn request_state(&self) -> Result<Option<String>, Error> {
        let Some(request_id) = &self.run.request_id else {
            return Ok(None);
        };
        let journal = self.workflow.journal()?.value;
        let mut sends = journal.entries.iter();
        let send = sends.find(|entry| entry.effect == Effect::Send && entry.id == *request_id);
        let outcome = send.map_or(EffectOutcome::NotDone, |send| {
            send.outcome.unwrap_or(EffectOutcome::Unknown)
        });
        Ok(Some(text_of(&json!(outcome))))
    }

    fn budgets(&self) -> Vec<Budget> {
        let Self { config, run, .. } = self;
        let limits = &config.limits;
        [
            (
                "max_context_requests",
                run.context_requests,
                limits.max_context_requests,
            ),
            (
                "max_no_progress_rounds",
                run.no_progress_rounds,
                limits.max_no_progress_rounds,
            ),
            (
                "max_format_corrections",
                run.format_corrections,
                limits.max_format_corrections,
            ),
            (
                "max_rotations",
                run.rotations.len() as u32,
                limits.max_rotations,
            ),
        ]
        .map(|(name, used, limit)| Budget {
            name: name.to_owned(),
            used: u64::from(used),
            limit: u64::from(limit),
        })
        .to_vec()
    }

    pub(super) fn fit(
        &self,
        mut document: Continuation,
        messages: Vec<UserMessage>,
    ) -> Result<(String, usize), Error> {
        let budget = self.config.rotation.bootstrap_budget_tokens;
        let budget = usize::try_from(budget).unwrap_or(usize::MAX);
        let tokenizer = Tokenizer::default();
        let prompt_tokens = tokenizer.count(self.prompt);
        let encode = |document: &Continuation| -> Result<(String, usize), Error> {
            let text = Message::Continuation(Box::new(document.clone())).encode()?;
            let tokens = tokenizer.count(&text) + prompt_tokens;
            Ok((text, tokens))
        };

        let turns = |messages: &[UserMessage]| -> Vec<u64> {
            let mut turns: Vec<_> = messages.iter().map(|message| message.turn).collect();
            turns.dedup();
            turns
        };
        document.omitted_turns = turns(&messages);
        let (_, mandatory) = encode(&document)?;
        let mut free = budget.saturating_sub(mandatory);
        let mut omitted = Vec::new();
        for message in messages.into_iter().rev() {
            let text = json!(message.text).to_string();
            let tokens = tokenizer.count(&text) + TOKENS_BESIDE_TEXT;
            if tokens <= free {
                free -= tokens;
                document.messages.insert(0, message);
            } else {
                omitted.insert(0, message);
            }
        }
        loop {
            document.omitted_turns = turns(&omitted);
            let (text, tokens) = encode(&document)?;
            if tokens <= budget {
                return Ok((text, tokens));
            }
            if document.messages.is_empty() {
                return Err(blocked(format!(
                    "the fields that a new session needs take about {tokens} tokens, more than bootstrap_budget_tokens {budget}"
                )));
            }
            omitted.push(document.messages.remove(0));
            omitted.sort_by_key(|message| message.turn);
        }
    }
}

pub(super) fn user_messages(document: &Value) -> Vec<UserMessage> {
    let events = events(document).iter();
    let events = events.filter(|event| event["kind"] == "message" && event["role"] == "user");
    events
        .filter_map(|event| {
            Some(UserMessage {
                turn: turn_of(event)?,
                text: message_text(&event["content"]),
            })
        })
        .collect()
}

fn message_text(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    let blocks = content.as_array().into_iter().flatten();
    let texts: Vec<_> = blocks
        .map(|block| match block["text"].as_str() {
            Some(text) => text.to_owned(),
            None => format!("[{}]", text_of(&block["type"])),
        })
        .collect();
    texts.join("\n")
}
