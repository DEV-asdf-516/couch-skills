use serde::{Deserialize, Serialize};

use super::{rotations_directory, unix_time};
use crate::protocol::RotationReason;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotationRequest {
    pub run_id: String,
    pub reason: RotationReason,
    pub source_session: String,
    pub tokens: Option<u64>,
    pub overshoot_tokens: Option<u64>,
    pub requested_at: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rotations {
    pub entries: Vec<Rotation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rotation {
    pub rotation_id: String,
    pub run_id: String,
    pub request: RotationRequest,
    pub source_generation: u64,
    pub model: String,
    pub starts: u32,
    pub successor: Option<String>,
    pub code_state: Option<String>,
    pub manifest_sha256: Option<String>,
    pub tokens_after: Option<u64>,
    pub states: Vec<RotationStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotationStep {
    pub state: RotationState,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attempts: Vec<StartAttempt>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartAttempt {
    pub session: String,
    pub at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RotationState {
    RotationRequested,
    Quiescing,
    Checkpointed,
    HandoverReady,
    SuccessorStarting,
    SuccessorReady,
    OwnershipTransferred,
    Resumed,
    RotationBlocked,
    RecoveryRequired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ready {
    pub session: String,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    pub repository_id: String,
    pub workflow_id: String,
    pub provider: String,
    pub project_url: String,
    pub project_name: String,
    pub account_label: String,
    pub chat_url: String,
    pub created_at: u64,
}

impl Rotation {
    pub fn state(&self) -> Option<RotationState> {
        self.states.last().map(|step| step.state)
    }

    pub fn enter(&mut self, state: RotationState) {
        if self.states.iter().any(|step| step.state == state) {
            return;
        }
        self.states.push(RotationStep {
            state,
            at: unix_time(),
            attempts: Vec::new(),
        });
    }

    pub fn start(&mut self, session: &str) {
        self.successor = Some(session.to_owned());
        self.starts += 1;
        self.enter(RotationState::SuccessorStarting);
        let mut steps = self.states.iter_mut();
        let step = steps.find(|step| step.state == RotationState::SuccessorStarting);
        if let Some(step) = step {
            step.attempts.push(StartAttempt {
                session: session.to_owned(),
                at: unix_time(),
            });
        }
    }

    pub fn is_transferred(&self) -> bool {
        let mut states = self.states.iter();
        states.any(|step| step.state == RotationState::OwnershipTransferred)
    }

    pub fn is_over(&self) -> bool {
        let has_failed = matches!(
            self.state(),
            Some(RotationState::RotationBlocked | RotationState::RecoveryRequired)
        );
        has_failed || self.is_transferred()
    }

    pub fn file(&self, name: &str) -> String {
        format!(
            "{}/{}/{name}",
            rotations_directory(&self.run_id),
            self.rotation_id
        )
    }

    pub fn ready_file(&self, session: &str) -> String {
        self.file(&format!("ready-{session}.json"))
    }
}
