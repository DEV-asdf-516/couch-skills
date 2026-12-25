use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{MATERIAL_SECONDS, unix_time};
use crate::protocol::RotationReason;
use crate::provider::Labels;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stored<T> {
    pub version: u64,
    pub value: T,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowRecord {
    pub repository_id: String,
    pub workflow_id: String,
    pub worktree: String,
    pub root_session: String,
    pub sessions: Vec<String>,
    pub entry: Option<Entry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Entry {
    Existing,
    Empty,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    pub active_session: String,
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionRecord {
    pub session: String,
    pub transcript: String,
    pub permission_mode: String,
    pub effort: Option<String>,
    pub generation: Option<u64>,
    pub call: Option<String>,
    pub stopped: Option<StoppedTurn>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoppedTurn {
    pub at: u64,
    pub has_background_tasks: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub run_id: String,
    pub number: u32,
    pub provider: String,
    pub phase: Phase,
    pub round: u32,
    pub request_id: Option<String>,
    pub context_requests: u32,
    pub no_progress_rounds: u32,
    pub turns_without_progress: u32,
    pub format_corrections: u32,
    pub rotations: Vec<RunRotation>,
    pub context_tokens: Option<u64>,
    pub material: Vec<String>,
    pub outcome: Option<RunOutcome>,
    pub stop: Option<StopReason>,
    pub ended_at: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Phase {
    Init,
    EntryReady,
    Testing,
    RequestPending,
    WaitingReview,
    ReviewValidated,
    VerifyFindings,
    FinalGate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRotation {
    pub reason: RotationReason,
    pub tokens_before: Option<u64>,
    pub tokens_after: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StopReason {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RunOutcome {
    Completed,
    Blocked,
    Paused,
    Failed,
    LimitReached,
    Discarded,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Journal {
    pub entries: Vec<JournalEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalEntry {
    pub run_id: String,
    pub effect: Effect,
    pub id: String,
    pub intended_at: u64,
    pub outcome: Option<EffectOutcome>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Effect {
    Send,
    SessionStart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EffectOutcome {
    Done,
    NotDone,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendRecord {
    pub run_id: String,
    pub request_id: String,
    pub is_session_init: bool,
    pub labels: Labels,
    pub is_rejected: bool,
    pub running_process: Option<u32>,
    pub collected: Option<EffectOutcome>,
    pub reply: Option<String>,
    pub is_accepted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_chat: Option<String>,
}

impl Run {
    pub(super) fn new(number: u32, provider: &str) -> Self {
        Self {
            run_id: format!("run-{}", Uuid::new_v4()),
            number,
            provider: provider.to_owned(),
            phase: Phase::Init,
            round: 0,
            request_id: None,
            context_requests: 0,
            no_progress_rounds: 0,
            turns_without_progress: 0,
            format_corrections: 0,
            rotations: Vec::new(),
            context_tokens: None,
            material: Vec::new(),
            outcome: None,
            stop: None,
            ended_at: None,
        }
    }

    pub(super) fn has_expired(&self) -> bool {
        let ended_at = self.ended_at.filter(|_| self.outcome.is_some());
        ended_at.is_some_and(|ended_at| unix_time().saturating_sub(ended_at) > MATERIAL_SECONDS)
    }

    pub fn can_continue(&self) -> bool {
        matches!(
            self.outcome,
            Some(RunOutcome::Blocked | RunOutcome::Paused | RunOutcome::LimitReached)
        )
    }

    pub(super) fn reopened(self) -> Self {
        Self {
            outcome: None,
            stop: None,
            ended_at: None,
            ..self
        }
    }
}
