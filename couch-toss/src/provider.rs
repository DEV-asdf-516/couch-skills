use std::path::{Path, PathBuf};

use couch_handover::model::Error;
use serde::{Deserialize, Serialize};

use crate::store::EffectOutcome;

pub trait Provider {
    fn deliver(&self, message: &Message) -> Delivery;
}

#[derive(Debug, Clone, Copy)]
pub struct Message<'a> {
    pub request_id: &'a str,
    pub text: &'a str,
    pub files: &'a [PathBuf],
    pub chat: Option<&'a Chat>,
    pub mode: Mode,
    pub directory: &'a Path,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Send,
    Collect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chat {
    pub url: String,
    pub project_name: String,
    pub account_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub sent: EffectOutcome,
    pub chat: Option<Chat>,
    pub labels: Labels,
    pub reply: Option<PathBuf>,
    pub problem: Option<Error>,
    pub running_process: Option<u32>,
}

impl Delivery {
    pub fn failed(sent: EffectOutcome, problem: Error) -> Self {
        Self {
            sent,
            chat: None,
            labels: Labels::default(),
            reply: None,
            problem: Some(problem),
            running_process: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Labels {
    pub model: Label,
    pub before_send: Label,
    pub after_send: Label,
    pub after_reply: Label,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Label {
    pub text: Option<String>,
    pub is_required: bool,
}

impl Label {
    pub fn compare(text: Option<String>, required: &str) -> Self {
        Self {
            is_required: text.as_deref() == Some(required),
            text,
        }
    }

    fn is_wrong(&self) -> bool {
        self.text.is_some() && !self.is_required
    }
}

impl Labels {
    pub fn are_verified(&self) -> bool {
        self.are_verified_before_send()
            && self.after_send.is_required
            && self.after_reply.is_required
    }

    pub fn are_verified_before_send(&self) -> bool {
        self.model.is_required && self.before_send.is_required
    }

    pub fn has_wrong(&self) -> bool {
        [
            &self.model,
            &self.before_send,
            &self.after_send,
            &self.after_reply,
        ]
        .into_iter()
        .any(Label::is_wrong)
    }

    pub fn or(self, later: Self) -> Self {
        let first = |earlier: Label, later| match earlier.text {
            Some(_) => earlier,
            None => later,
        };
        Self {
            model: first(self.model, later.model),
            before_send: first(self.before_send, later.before_send),
            after_send: first(self.after_send, later.after_send),
            after_reply: first(self.after_reply, later.after_reply),
        }
    }
}
