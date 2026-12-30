use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use super::super::{MAPPED, Rule, identifier};
use crate::model::Error;
use crate::snapshot::Row;

const OLDEST_VERIFIED: [u32; 3] = [2, 1, 227];
const NEWEST_VERIFIED: [u32; 3] = [2, 1, 358];

const TELEMETRY: Rule = Some("telemetry");
const ATTACHMENT: Rule = Some("attachment");
const TASK: Rule = Some("task_notification");
pub(super) const PEER: Rule = Some("peer_message");
const HOST: Rule = Some("host_injected");

pub(super) const KNOWN_TYPES: &[(&str, &str, Rule)] = &[
    ("record", "user", MAPPED),
    ("record", "assistant", MAPPED),
    ("record", "attachment", MAPPED),
    ("record", "system", MAPPED),
    ("record", "api-request", TELEMETRY),
    ("record", "api-request-blob", TELEMETRY),
    ("record", "api-request-shape", TELEMETRY),
    ("record", "api-request-route", TELEMETRY),
    ("record", "data-flow-records", TELEMETRY),
    ("record", "data-flow-incomplete", TELEMETRY),
    ("record", "atis-latch", TELEMETRY),
    ("record", "last-prompt", TELEMETRY),
    ("record", "ai-title", TELEMETRY),
    ("record", "session-owner", TELEMETRY),
    ("record", "queue-operation", TELEMETRY),
    ("record", "mode", TELEMETRY),
    ("record", "bridge-session", TELEMETRY),
    ("record", "file-history-snapshot", TELEMETRY),
    ("record", "file-history-delta", TELEMETRY),
    ("record", "frame-link", TELEMETRY),
    ("record", "tools-used", TELEMETRY),
    ("record", "custom-title", TELEMETRY),
    ("record", "agent-name", TELEMETRY),
    ("record", "agent-setting", TELEMETRY),
    ("record", "artifact-autoreact-ledger", TELEMETRY),
    ("record", "artifact-comment-monitor", TELEMETRY),
    ("record", "cost-state", TELEMETRY),
    ("record", "pr-link", TELEMETRY),
    ("record", "worktree-state", TELEMETRY),
    ("record", "derived-from", TELEMETRY),
    ("record", "relocated", TELEMETRY),
    ("record", "denial-counts", TELEMETRY),
    ("record", "permission-mode", TELEMETRY),
    ("record", "fork-context-ref", TELEMETRY),
    ("record", "call-started", TELEMETRY),
    ("system", "compact_boundary", MAPPED),
    ("system", "local_command", Some("local_command")),
    ("system", "stop_hook_summary", TELEMETRY),
    ("system", "api_error", TELEMETRY),
    ("system", "informational", TELEMETRY),
    ("system", "away_summary", TELEMETRY),
    ("system", "model_refusal_no_fallback", TELEMETRY),
    ("system", "model_refusal_fallback", TELEMETRY),
    ("system", "turn_duration", TELEMETRY),
    ("system", "subagent_file_changes", TELEMETRY),
    ("attachment", "queued_command", MAPPED),
    ("attachment", "deferred_tools_record", ATTACHMENT),
    ("attachment", "output_style", ATTACHMENT),
    ("attachment", "environment", ATTACHMENT),
    ("attachment", "prompt_snapshot", ATTACHMENT),
    ("attachment", "silent_turn_reminder", ATTACHMENT),
    ("attachment", "total_tokens_reminder", ATTACHMENT),
    ("attachment", "hook_success", ATTACHMENT),
    ("attachment", "deferred_tools_delta", ATTACHMENT),
    ("attachment", "mcp_instructions_delta", ATTACHMENT),
    ("attachment", "date", ATTACHMENT),
    ("attachment", "language", ATTACHMENT),
    ("attachment", "remote_session_change", ATTACHMENT),
    ("attachment", "model", ATTACHMENT),
    ("attachment", "session_context", ATTACHMENT),
    ("attachment", "credential_org", ATTACHMENT),
    ("attachment", "edited_text_file", ATTACHMENT),
    ("attachment", "instructions", ATTACHMENT),
    ("attachment", "skill_listing", ATTACHMENT),
    ("attachment", "agent_listing_delta", ATTACHMENT),
    ("attachment", "hook_additional_context", ATTACHMENT),
    ("attachment", "auto_mode", ATTACHMENT),
    ("attachment", "hook_blocking_error", ATTACHMENT),
    ("attachment", "hook_non_blocking_error", ATTACHMENT),
    ("attachment", "advisor_tool", ATTACHMENT),
    ("attachment", "output_style_instructions", ATTACHMENT),
    ("attachment", "command_permissions", ATTACHMENT),
    ("attachment", "structured_output", ATTACHMENT),
    ("attachment", "batching_reminder_sent", ATTACHMENT),
    ("attachment", "file", ATTACHMENT),
    ("attachment", "pdf_reference", ATTACHMENT),
    ("attachment", "compact_file_reference", ATTACHMENT),
    ("attachment", "thinking_drop", ATTACHMENT),
    ("attachment", "invoked_skills", ATTACHMENT),
    ("attachment", "read_truncation_notice", ATTACHMENT),
    ("attachment", "critical_system_reminder", ATTACHMENT),
    ("attachment", "skill_mention", ATTACHMENT),
    ("attachment", "inlined_image_paths", ATTACHMENT),
    ("attachment", "task_status", ATTACHMENT),
    ("attachment", "unknown_command_fallback", ATTACHMENT),
    ("attachment", "at_mention_reference", ATTACHMENT),
    ("attachment", "todo_reminder", ATTACHMENT),
    ("attachment", "opened_file_in_ide", ATTACHMENT),
    ("attachment", "task_reminder", ATTACHMENT),
    ("attachment", "blocked_prompts_withdrawn", ATTACHMENT),
    ("attachment", "budget_usd", ATTACHMENT),
    ("attachment", "nested_memory", ATTACHMENT),
    ("attachment", "dynamic_skill", ATTACHMENT),
    ("attachment", "hook_cancelled", ATTACHMENT),
    ("attachment", "auto_mode_rules", ATTACHMENT),
    ("origin", "human", MAPPED),
    ("origin", "task-notification", TASK),
    ("origin", "peer", PEER),
    ("origin", "coordinator", PEER),
    ("origin", "unclassified", HOST),
    ("origin", "auto-continuation", HOST),
    ("turn_origin", "human", MAPPED),
    ("turn_origin", "sdk", MAPPED),
    ("turn_origin", "task_notification", TASK),
    ("turn_origin", "peer", PEER),
    ("turn_origin", "host_synthetic", HOST),
    ("turn_origin", "system", HOST),
    ("turn_origin", "scheduled", HOST),
    ("turn_origin", "auto_continuation", HOST),
    ("user_block", "text", MAPPED),
    ("user_block", "image", MAPPED),
    ("user_block", "document", MAPPED),
    ("user_block", "tool_result", MAPPED),
    ("assistant_block", "text", MAPPED),
    ("assistant_block", "thinking", Some("thinking")),
    ("assistant_block", "tool_use", MAPPED),
    ("assistant_block", "server_tool_use", MAPPED),
    ("assistant_block", "advisor_tool_result", MAPPED),
    ("result_block", "text", MAPPED),
    ("result_block", "image", MAPPED),
    ("result_block", "tool_reference", MAPPED),
    ("result_block", "advisor_redacted_result", MAPPED),
    ("result_block", "advisor_tool_result_error", MAPPED),
];

static RULES: LazyLock<HashMap<(&str, &str), Rule>> = LazyLock::new(|| {
    KNOWN_TYPES
        .iter()
        .map(|(place, name, rule)| ((*place, *name), *rule))
        .collect()
});

pub(super) fn rule(place: &'static str, name: Option<&str>) -> Option<Rule> {
    RULES.get(&(place, name?)).copied()
}

pub(super) fn provider_versions(rows: &[Row]) -> Result<(Vec<String>, u64), Error> {
    let mut versions = BTreeSet::new();
    for row in rows {
        versions.extend(identifier(row, "version")?);
    }
    let is_verified = |version: &&str| {
        let parts: Option<Vec<u32>> = version.split('.').map(|part| part.parse().ok()).collect();
        parts.is_some_and(|parts| {
            parts.len() == 3 && parts[..] >= OLDEST_VERIFIED[..] && parts[..] <= NEWEST_VERIFIED[..]
        })
    };
    let unverified = versions
        .iter()
        .filter(|version| !is_verified(version))
        .count() as u64;
    Ok((
        versions.into_iter().map(str::to_owned).collect(),
        unverified,
    ))
}
