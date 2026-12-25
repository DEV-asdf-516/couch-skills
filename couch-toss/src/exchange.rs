mod journal;

use std::fs;
use std::path::{Path, PathBuf};

use couch_handover::model::Error;

use crate::evidence::Manifest;
use crate::outbound::{self, Approvals};
use crate::protocol::{
    self, Artifact, Expected, ReviewResponse, SessionInit, SessionReady, check_reply_size,
    new_request_id, parse_ready, parse_response,
};
use crate::provider::{Chat, Delivery, Labels, Message, Mode, Provider};
use crate::store::{self, Effect, EffectOutcome, Mapping, SendRecord, Workflow};

pub use journal::{is_discarded, is_session_ready, record_outcome};

const MODEL_NOT_VERIFIED: &str = "MODEL_NOT_VERIFIED";
const SEND_UNKNOWN: &str = "SEND_UNKNOWN";
const CHAT_NOT_RECORDED: &str = "CHAT_NOT_RECORDED";

const REVIEW_RULES: &str = include_str!("../agents/reviewer.txt");

#[derive(Clone, Copy)]
pub struct Channel<'a> {
    pub workflow: &'a Workflow,
    pub generation: u64,
    pub provider: &'a dyn Provider,
    pub provider_name: &'a str,
    pub project_url: &'a str,
    pub project_name: &'a str,
    pub approvals: &'a Approvals,
    pub directory: &'a Path,
    pub max_reply_bytes: u64,
}

#[derive(Debug, Clone, Copy)]
pub enum Outgoing<'a> {
    SessionInit,
    Review {
        text: &'a str,
        manifest: &'a Manifest,
        artifacts: &'a [&'a Artifact],
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Ready(SessionReady),
    Review(ReviewResponse),
}

enum Stop {
    LabelLost,
    Problem(Error),
}

impl From<Error> for Stop {
    fn from(error: Error) -> Self {
        Self::Problem(error)
    }
}

pub fn exchange(
    channel: &Channel,
    outgoing: &Outgoing,
    expected: &Expected,
) -> Result<Reply, Error> {
    let mut request_id = expected.request_id.to_owned();
    let mut can_repeat = false;
    if let Outgoing::SessionInit = outgoing {
        let earlier = channel.session_inits(expected.run_id)?;
        can_repeat = earlier.iter().rev().skip(1).all(|send| !send.is_rejected);
        if let Some(last) = earlier.last() {
            request_id.clone_from(&last.request_id);
        }
    }
    let reply = match channel.deliver(outgoing, expected, &request_id) {
        Err(Stop::LabelLost) if can_repeat => {
            request_id = new_request_id();
            channel.deliver(outgoing, expected, &request_id)
        }
        reply => reply,
    };
    let reply = reply.map_err(|stop| match stop {
        Stop::LabelLost => model_not_verified(),
        Stop::Problem(error) => error,
    })?;

    let expected = Expected {
        request_id: &request_id,
        ..expected.clone()
    };
    let is_in_limit = check_reply_size(&reply.text, channel.max_reply_bytes);
    let parsed = is_in_limit.and_then(|()| match outgoing {
        Outgoing::SessionInit => parse_ready(&reply.text, &expected).map(Reply::Ready),
        Outgoing::Review { .. } => parse_response(&reply.text, &expected).map(Reply::Review),
    });
    channel.record_reply(&request_id, &reply.path, parsed.is_ok())?;
    parsed
}

struct Received {
    path: PathBuf,
    text: String,
}

impl Channel<'_> {
    fn deliver(
        &self,
        outgoing: &Outgoing,
        expected: &Expected,
        request_id: &str,
    ) -> Result<Received, Stop> {
        let is_session_init = matches!(outgoing, Outgoing::SessionInit);
        let record = self
            .workflow
            .read::<SendRecord>(&store::send_file(request_id))?;
        let mut record = record.map_or_else(
            || SendRecord {
                run_id: expected.run_id.to_owned(),
                request_id: request_id.to_owned(),
                is_session_init,
                labels: Labels::default(),
                is_rejected: false,
                running_process: None,
                collected: None,
                reply: None,
                is_accepted: false,
                claimed_chat: None,
            },
            |stored| stored.value,
        );
        if let Some(reply) = &record.reply {
            return Ok(receive(&self.workflow.directory().join(reply))?);
        }
        self.check_running_process(expected.run_id)?;

        let journal = self.workflow.journal()?.value;
        let entry = journal
            .entries
            .iter()
            .find(|entry| entry.effect == Effect::Send && entry.id == request_id);
        let outcome = entry.map(|entry| entry.outcome.unwrap_or(EffectOutcome::Unknown));
        let mut chat = self.bound_chat()?;
        let mut sent = match outcome {
            Some(EffectOutcome::Done) if record.is_rejected => {
                return Err(self.reject(&mut record)?);
            }
            Some(outcome @ (EffectOutcome::Done | EffectOutcome::Unknown)) => outcome,
            None | Some(EffectOutcome::NotDone) => {
                self.check_earlier_sends(&journal.entries, chat.as_ref(), is_session_init)?;
                let delivery =
                    self.send(outgoing, expected, request_id, chat.as_ref(), &mut record)?;
                chat = self.bound_chat()?;
                let sent = delivery.sent;
                let is_transport_lost = delivery
                    .problem
                    .as_ref()
                    .is_some_and(|problem| problem.code == "BLOCKED_TRANSPORT");
                let is_unknown = sent == EffectOutcome::Unknown;
                if sent == EffectOutcome::NotDone || is_unknown && is_transport_lost {
                    return Err(delivery
                        .problem
                        .unwrap_or_else(|| not_collected(request_id))
                        .into());
                }
                if sent == EffectOutcome::Done
                    && let Some(reply) = self.accept(delivery, &mut record)?
                {
                    return Ok(reply);
                }
                sent
            }
        };

        if record.collected == Some(sent) {
            return Err(if sent == EffectOutcome::Unknown {
                send_unknown(request_id)
            } else {
                not_collected(request_id)
            }
            .into());
        }
        let claimed = record.claimed_chat.as_ref().map(|url| Chat {
            url: url.clone(),
            project_name: self.project_name.to_owned(),
            account_label: None,
        });
        let is_claimed = chat.is_none() && claimed.is_some();
        let Some(chat) = chat.or(claimed) else {
            return Err(match sent {
                EffectOutcome::Done => chat_not_recorded(request_id),
                _ => send_unknown(request_id),
            }
            .into());
        };
        record.collected = Some(sent);
        self.write_record(&record)?;
        store::create_directory(self.directory)?;
        let delivery = self.provider.deliver(&Message {
            request_id,
            text: "",
            files: &[],
            chat: Some(&chat),
            mode: Mode::Collect,
            directory: self.directory,
        });
        if delivery.reply.is_some() {
            sent = EffectOutcome::Done;
        }
        record_outcome(self.workflow, self.generation, request_id, sent)?;
        if is_claimed
            && delivery.problem.is_none()
            && let Some(observed) = &delivery.chat
        {
            self.bind(observed)?;
        }
        self.record_delivery(&delivery, &mut record, Mode::Collect)?;
        self.check_running_process(expected.run_id)?;
        if sent == EffectOutcome::Unknown {
            return Err(send_unknown(request_id).into());
        }
        match self.accept(delivery, &mut record) {
            Ok(Some(reply)) => Ok(reply),
            Err(Stop::Problem(error)) if error.code != SEND_UNKNOWN => Err(error.into()),
            Err(Stop::LabelLost) => Err(Stop::LabelLost),
            _ => Err(not_collected(request_id).into()),
        }
    }

    fn send(
        &self,
        outgoing: &Outgoing,
        expected: &Expected,
        request_id: &str,
        chat: Option<&Chat>,
        record: &mut SendRecord,
    ) -> Result<Delivery, Stop> {
        let init;
        let (text, files) = match outgoing {
            Outgoing::SessionInit => {
                let document = protocol::Message::SessionInit(SessionInit {
                    run_id: expected.run_id.to_owned(),
                    round: expected.round,
                    request_id: request_id.to_owned(),
                    snapshot_id: expected.snapshot_id.to_owned(),
                });
                init = format!("{REVIEW_RULES}\nDocument:\n{}", document.encode()?);
                (init.as_str(), Vec::new())
            }
            Outgoing::Review {
                text,
                manifest,
                artifacts,
            } => {
                manifest.verify(self.directory, self.approvals)?;
                if !artifacts.iter().all(|one| manifest.artifacts.contains(one)) {
                    return Err(Error::source(
                        "BLOCKED_EVIDENCE",
                        "an artifact of the message is not in its manifest",
                    )
                    .into());
                }
                let files = artifacts.iter().map(|one| self.directory.join(&one.file));
                (*text, files.collect())
            }
        };
        outbound::scan("request.txt", text.as_bytes(), self.approvals)?;
        store::create_directory(self.directory)?;

        record.collected = None;
        self.write_record(record)?;
        self.record_intent(expected.run_id, request_id)?;
        let delivery = self.provider.deliver(&Message {
            request_id,
            text,
            files: &files,
            chat,
            mode: Mode::Send,
            directory: self.directory,
        });
        record_outcome(self.workflow, self.generation, request_id, delivery.sent)?;
        if let (None, Some(observed), EffectOutcome::Done) = (chat, &delivery.chat, delivery.sent) {
            self.bind(observed)?;
        }
        self.record_delivery(&delivery, record, Mode::Send)?;
        self.check_running_process(expected.run_id)?;
        Ok(delivery)
    }

    fn accept(
        &self,
        delivery: Delivery,
        record: &mut SendRecord,
    ) -> Result<Option<Received>, Stop> {
        let is_label_problem = |error: &Error| error.code == MODEL_NOT_VERIFIED;
        if let Some(problem) = delivery.problem {
            return Err(match is_label_problem(&problem) {
                true => self.reject(record)?,
                false => problem.into(),
            });
        }
        let is_complete = delivery.reply.is_some();
        if record.labels.has_wrong() || (is_complete && !record.labels.are_verified()) {
            return Err(self.reject(record)?);
        }
        Ok(delivery.reply.as_deref().map(receive).transpose()?)
    }

    fn reject(&self, record: &mut SendRecord) -> Result<Stop, Error> {
        record.is_rejected = true;
        self.write_record(record)?;
        let is_lost = record.is_session_init && record.labels.are_verified_before_send();
        Ok(match is_lost {
            true => Stop::LabelLost,
            false => Stop::Problem(model_not_verified()),
        })
    }

    fn bound_chat(&self) -> Result<Option<Chat>, Error> {
        let file = store::mapping_file(self.provider_name);
        let Some(mapping) = self.workflow.read::<Mapping>(&file)? else {
            return Ok(None);
        };
        let mapping = mapping.value;
        if mapping.project_url != self.project_url || mapping.project_name != self.project_name {
            return Err(Error::source(
                "PROJECT_MISMATCH",
                "the configured project is not the project of the recorded chat",
            ));
        }
        Ok(Some(Chat {
            url: mapping.chat_url,
            project_name: mapping.project_name,
            account_label: Some(mapping.account_label),
        }))
    }

    fn bind(&self, chat: &Chat) -> Result<(), Error> {
        let account_label = chat.account_label.clone().ok_or_else(|| {
            Error::source(
                "PROJECT_MISMATCH",
                "the account of the chat could not be read",
            )
        })?;
        let record = self
            .workflow
            .read::<store::WorkflowRecord>(store::WORKFLOW_FILE)?;
        let record = record
            .ok_or_else(|| Error::source("STATE_UNREADABLE", "the workflow record is missing"))?;
        let mapping = Mapping {
            repository_id: record.value.repository_id,
            workflow_id: record.value.workflow_id,
            provider: self.provider_name.to_owned(),
            project_url: self.project_url.to_owned(),
            project_name: chat.project_name.clone(),
            account_label,
            chat_url: chat.url.clone(),
            created_at: store::unix_time(),
        };
        let file = store::mapping_file(self.provider_name);
        self.workflow.write(&file, self.generation, 0, mapping)?;
        Ok(())
    }
}

fn receive(path: &Path) -> Result<Received, Error> {
    let bytes = fs::read(path)
        .map_err(|_| Error::source("STATE_UNREADABLE", "the stored reply could not be read"))?;
    Ok(Received {
        path: path.to_owned(),
        text: String::from_utf8_lossy(&bytes).into_owned(),
    })
}

fn model_not_verified() -> Error {
    Error::document(
        MODEL_NOT_VERIFIED,
        "the required model and effort were not shown before the send, after it and after the reply",
    )
}

fn send_unknown(request_id: &str) -> Error {
    Error::source(
        SEND_UNKNOWN,
        format!("it is not known whether {request_id} was sent, or its chat is not known"),
    )
}

pub fn chat_not_recorded(request_id: &str) -> Error {
    Error::source(
        CHAT_NOT_RECORDED,
        format!(
            "{request_id} was sent, but its chat was not recorded, so its reply cannot be collected; once its browser session has ended, run again with --sent {request_id} --chat <address of that chat> to collect it there, or with --not-sent {request_id} to send it again in a new chat"
        ),
    )
}

fn not_collected(request_id: &str) -> Error {
    Error::source(
        "REPLY_NOT_COLLECTED",
        format!("{request_id} was sent but its reply could not be collected"),
    )
}
