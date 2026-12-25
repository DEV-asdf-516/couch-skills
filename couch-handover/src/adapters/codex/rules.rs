use std::collections::HashMap;
use std::sync::LazyLock;

use super::super::{MAPPED, Rule};

const OLDEST_VERIFIED: &str = "0.139.0";
const NEWEST_VERIFIED: &str = "0.174.0-alpha.17";

const TELEMETRY: Rule = Some("telemetry");
const THINKING: Rule = Some("thinking");
const HOST: Rule = Some("host_injected");
pub(super) const PEER: &str = "peer_message";
const SUMMARY: Rule = Some("compaction_summary");

pub(super) const KNOWN_TYPES: &[(&str, &str, Rule)] = &[
    ("record", "event_msg", MAPPED),
    ("record", "response_item", MAPPED),
    ("record", "compacted", MAPPED),
    ("record", "session_meta", TELEMETRY),
    ("record", "turn_context", TELEMETRY),
    ("record", "token_usage_record", TELEMETRY),
    ("record", "world_state", TELEMETRY),
    ("record", "inter_agent_communication_metadata", TELEMETRY),
    ("event", "item_completed", MAPPED),
    ("event", "turn_aborted", MAPPED),
    ("event", "task_complete", MAPPED),
    ("event", "task_started", TELEMETRY),
    ("event", "token_count", TELEMETRY),
    ("event", "thread_settings_applied", TELEMETRY),
    ("item", "UserMessage", MAPPED),
    ("item", "AgentMessage", MAPPED),
    ("item", "CommandExecution", MAPPED),
    ("item", "FileChange", MAPPED),
    ("item", "McpToolCall", MAPPED),
    ("item", "WebSearch", MAPPED),
    ("item", "Extension", MAPPED),
    ("item", "ImageView", MAPPED),
    ("item", "ContextCompaction", MAPPED),
    ("item", "Reasoning", THINKING),
    ("item", "SubAgentActivity", Some("agent_activity")),
    ("extension", "image_gen.generation", MAPPED),
    ("extension", "web.search", MAPPED),
    ("extension", "clock.sleep", MAPPED),
    ("response", "message", MAPPED),
    ("response", "function_call", MAPPED),
    ("response", "function_call_output", MAPPED),
    ("response", "custom_tool_call", MAPPED),
    ("response", "custom_tool_call_output", MAPPED),
    ("response", "tool_search_call", MAPPED),
    ("response", "tool_search_output", MAPPED),
    ("response", "web_search_call", MAPPED),
    ("response", "reasoning", THINKING),
    ("response", "additional_tools", HOST),
    ("response", "agent_message", MAPPED),
    ("response", "compaction", SUMMARY),
    ("response_role", "assistant", MAPPED),
    ("response_role", "user", HOST),
    ("response_role", "developer", Some("developer_message")),
    ("user_block", "text", MAPPED),
    ("user_block", "image", MAPPED),
    ("user_block", "local_image", MAPPED),
    ("agent_block", "Text", MAPPED),
    ("response_block", "input_text", MAPPED),
    ("response_block", "output_text", MAPPED),
    ("response_block", "input_image", MAPPED),
    ("response_block", "encrypted_content", MAPPED),
    ("mcp_block", "text", MAPPED),
    ("mcp_block", "image", MAPPED),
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

pub(super) fn is_verified_version(version: &str) -> bool {
    let bounds = version_key(OLDEST_VERIFIED).zip(version_key(NEWEST_VERIFIED));
    let position = version_key(version).zip(bounds);
    position.is_some_and(|(version, (oldest, newest))| (oldest..=newest).contains(&version))
}

fn version_key(version: &str) -> Option<(Vec<u64>, Vec<u64>)> {
    let numbers = |text: &str| -> Option<Vec<u64>> {
        text.split('.').map(|part| part.parse().ok()).collect()
    };
    let (release, alpha) = match version.split_once("-alpha.") {
        Some((release, alpha)) => (release, numbers(alpha)?),
        None => (version, vec![u64::MAX]),
    };
    let release = numbers(release).filter(|parts| parts.len() == 3)?;
    Some((release, alpha))
}
