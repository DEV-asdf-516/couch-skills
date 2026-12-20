use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::{
    Adapted, AdaptedFile, MAPPED, Rule, UnknownTypes, identifier, is_identifier, object,
    required_identifier, text,
};
use crate::model::{
    AncestorLink, Counts, Error, Event, EventKind, Session, SessionHead, SourceRef, SupportStatus,
    TurnRange, Warning, sort_keys,
};
use crate::snapshot::{Row, Snapshot, invalid_record};

const OLDEST_VERIFIED: [u32; 3] = [2, 1, 227];
const NEWEST_VERIFIED: [u32; 3] = [2, 1, 346];

const INTERRUPTIONS: [&str; 2] = [
    "[Request interrupted by user]",
    "[Request interrupted by user for tool use]",
];
const LOCAL_COMMAND_TAGS: [&str; 3] = [
    "<command-name>",
    "<local-command-caveat>",
    "<local-command-stdout>",
];

const QUESTION_TOOL: &str = "AskUserQuestion";
const ANCESTOR_LINKS: [&str; 3] = ["fork", "resume", "compact"];

const TELEMETRY: Rule = Some("telemetry");
const ATTACHMENT: Rule = Some("attachment");
const TASK: Rule = Some("task_notification");
const PEER: Rule = Some("peer_message");
const HOST: Rule = Some("host_injected");

const KNOWN_TYPES: &[(&str, &str, Rule)] = &[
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

#[derive(Debug, Clone, Copy, Default)]
pub struct Context<'a> {
    pub branch: Option<&'a str>,
    pub allow_unknown: bool,
    pub earlier: &'a [&'a Snapshot],
    pub later: &'a [&'a Snapshot],
}

pub fn adapt(snapshot: &Snapshot, context: Context) -> Result<Adapted, Error> {
    let rows = &snapshot.rows;
    let mut unknown = UnknownTypes::default();
    for row in rows {
        find_unknown_types(row, &mut unknown)?;
    }
    unknown.check(context.allow_unknown)?;

    let graph = Graph::build(rows)?;
    let identity = Identity::of(rows)?;
    let path = graph.active_path(context.branch)?;
    let copied = graph.copied_into(context.later)?;
    let earlier_rows = context.earlier.iter().flat_map(|read| &read.rows);

    let mut mapper = Mapper {
        identity: &identity,
        graph: &graph,
        earlier_uuids: earlier_rows
            .filter_map(|row| text(&row.value, "uuid"))
            .collect(),
        events: Vec::new(),
        exclusions: Counts::default(),
        warnings: unknown.warnings(&identity.file),
        turns: 0,
        compaction: None,
        question_calls: HashSet::new(),
    };
    mapper.exclusions.add("unknown_record", unknown.total());
    for (index, row) in rows.iter().enumerate() {
        if graph.duplicates.contains(&index) {
            continue;
        }
        let Some(rule) = rule("record", text(&row.value, "type")) else {
            continue;
        };
        if copied.contains(&index) {
            mapper.turns += u64::from(path.contains(&index) && starts_turn(row)?);
        } else if let Some(reason) = rule {
            mapper.exclude(reason);
        } else if path.contains(&index) {
            mapper.map_row(row)?;
        } else {
            mapper.exclude("inactive_branch");
        }
    }

    let total_turns = mapper.turns;
    let exported_turns = || mapper.events.iter().filter_map(|event| event.turn);
    let turn_range = if copied.is_empty() {
        TurnRange::whole(total_turns)
    } else {
        let bounds = exported_turns().min().zip(exported_turns().max());
        bounds.map(|(from, to)| TurnRange { from, to })
    };
    let (provider_versions, unverified) = provider_versions(rows)?;
    let support_status = if unverified == 0 && !provider_versions.is_empty() {
        SupportStatus::Verified
    } else {
        mapper.warnings.push(Warning {
            code: "UNVERIFIED_VERSION",
            file: Some(identity.file.clone()),
            line: None,
            block: None,
            subject: None,
            count: unverified,
            text: "the source records a provider version outside the verified range, or none",
        });
        SupportStatus::Unverified
    };
    Ok(Adapted {
        session: Session {
            session_id: identity.session_id.clone(),
            native_session_id: Some(identity.native_session_id.clone()),
            relation: "selected",
            parent_session_id: None,
            link_event_id: None,
            status: "included",
            turn_range,
            open_turn_id: None,
        },
        files: vec![AdaptedFile {
            file: identity.file.clone(),
            provider_versions,
            support_status,
        }],
        total_turns,
        events: mapper.events,
        duplicate_records: (graph.duplicates.len() + copied.len()) as u64,
        exclusions: mapper.exclusions,
        warnings: mapper.warnings,
    })
}

pub fn is_record(record: &Map<String, Value>) -> bool {
    text(record, "sessionId").is_some() && text(record, "type").is_some()
}

pub(super) fn release_bodies(record: &mut Map<String, Value>) {
    for (holder, key) in [("message", "content"), ("attachment", "prompt")] {
        let content = record.get_mut(holder).and_then(|held| held.get_mut(key));
        release_block_data(content);
    }
    if let Some(Value::Object(mut result)) = record.remove("toolUseResult") {
        let read_later = ["agentId", "answers"]
            .into_iter()
            .filter_map(|key| result.remove_entry(key))
            .collect();
        record.insert("toolUseResult".to_owned(), Value::Object(read_later));
    }
}

fn release_block_data(content: Option<&mut Value>) {
    let blocks = content.and_then(Value::as_array_mut);
    for block in blocks.into_iter().flatten() {
        match block.get("type").and_then(Value::as_str) {
            Some("tool_result") => release_block_data(block.get_mut("content")),
            Some("image" | "document") => {
                let source = block.get_mut("source");
                if let Some(Value::String(data)) = source.and_then(|it| it.get_mut("data")) {
                    *data = Sha256::digest(data.as_bytes())
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect();
                }
            }
            _ => {}
        }
    }
}

pub fn head(records: &[Map<String, Value>], is_whole: bool) -> Option<SessionHead> {
    let is_graph_row = |record: &&Map<String, Value>| record.contains_key("uuid");
    let first = records.iter().find(is_graph_row);
    let first = first.or_else(|| records.iter().find(|record| is_whole && is_record(record)))?;
    let is_child = first.get("isSidechain") == Some(&Value::Bool(true));
    let agent_id = text(first, "agentId").filter(|_| is_child);
    let session_id = agent_id.or(text(first, "sessionId"));
    Some(SessionHead {
        session_id: session_id.filter(|id| is_identifier(id))?.to_owned(),
        cwd: records.iter().find_map(recorded_cwd).map(str::to_owned),
        is_child,
        is_rewind: false,
    })
}

pub fn session_id(snapshot: &Snapshot) -> Option<String> {
    let identity = Identity::of(&snapshot.rows).ok()?;
    Some(identity.session_id)
}

pub fn ancestors(snapshot: &Snapshot) -> Vec<AncestorLink> {
    let mut links: Vec<AncestorLink> = Vec::new();
    for row in &snapshot.rows {
        if text(&row.value, "type") != Some("derived-from") {
            continue;
        }
        let sessions = row.value.get("sessions").and_then(Value::as_array);
        for session in sessions.into_iter().flatten().filter_map(Value::as_object) {
            let is_ancestor = text(session, "via").is_some_and(|via| ANCESTOR_LINKS.contains(&via));
            let session_id = text(session, "id").unwrap_or_default();
            if is_ancestor && links.iter().all(|link| link.session_id != session_id) {
                links.push(AncestorLink {
                    session_id: session_id.to_owned(),
                    end_ordinal: None,
                    file_index: 0,
                    line: row.line,
                });
            }
        }
    }
    links
}

pub fn started_agents(snapshot: &Snapshot) -> HashMap<String, String> {
    let agent = |row: &Row| {
        let result = row.value.get("toolUseResult")?.as_object()?;
        let agent_id = text(result, "agentId")?;
        let content = message_blocks(row).ok()?;
        let mut calls = content.iter().filter_map(|block| block.fields);
        let call_id = calls.find_map(|fields| text(fields, "tool_use_id"))?;
        Some((call_id.to_owned(), agent_id.to_owned()))
    };
    snapshot.rows.iter().filter_map(agent).collect()
}

pub fn start_call(agent_metadata: &Map<String, Value>) -> Option<&str> {
    text(agent_metadata, "toolUseId")
}

pub fn recorded_cwd(record: &Map<String, Value>) -> Option<&str> {
    text(record, "cwd")
}

pub fn recorded_time(record: &Map<String, Value>) -> Option<&str> {
    text(record, "timestamp")
}

fn rule(place: &'static str, name: Option<&str>) -> Option<Rule> {
    RULES.get(&(place, name?)).copied()
}

fn find_unknown_types(row: &Row, unknown: &mut UnknownTypes) -> Result<(), Error> {
    let line = row.line;
    let mut check = |place: &'static str, name: Option<&str>| {
        let known = rule(place, name).is_some();
        if !known {
            unknown.add(place, name, line);
        }
        known
    };

    let record_type = text(&row.value, "type");
    check("record", record_type);
    match record_type {
        Some("system") => {
            check("system", text(&row.value, "subtype"));
        }
        Some("attachment") => {
            let attachment = object(row, "attachment")?;
            let name = text(attachment, "type");
            check("attachment", name);
            if name == Some("queued_command") {
                for block in blocks(row, attachment.get("prompt"))? {
                    check("user_block", block.name);
                }
                if let Origin::Unknown(place, name) = queued_origin(row, attachment) {
                    unknown.add(place, name, line);
                }
            }
        }
        Some("user") => {
            let content = message_blocks(row)?;
            for block in &content {
                if check("user_block", block.name) && block.name == Some("tool_result") {
                    for inner in result_blocks(row, block)? {
                        check("result_block", inner.name);
                    }
                }
            }
            let is_plain = !has_tool_result(&content) && !flag(row, "isCompactSummary");
            if is_plain && let Origin::Unknown(place, name) = user_origin(row, &content) {
                unknown.add(place, name, line);
            }
        }
        Some("assistant") => {
            for block in message_blocks(row)? {
                if check("assistant_block", block.name) && block.name == Some("advisor_tool_result")
                {
                    check("result_block", advisor_result(row, &block)?.name);
                }
            }
        }
        _ => {}
    }
    Ok(())
}

struct Identity {
    session_id: String,
    native_session_id: String,
    file: String,
    is_agent: bool,
}

impl Identity {
    fn of(rows: &[Row]) -> Result<Self, Error> {
        let mut sessions = BTreeSet::new();
        let mut agents = BTreeSet::new();
        let is_graph_row = |row: &&Row| row.value.contains_key("uuid");
        for row in rows.iter().filter(is_graph_row) {
            sessions.extend(identifier(row, "sessionId")?);
            if flag(row, "isSidechain") {
                agents.extend(identifier(row, "agentId")?);
            }
        }
        if sessions.is_empty() {
            for row in rows {
                sessions.extend(identifier(row, "sessionId")?);
            }
        }
        let mut sessions = sessions.into_iter();
        let (Some(native), None) = (sessions.next(), sessions.next()) else {
            return Err(Error::source(
                "UNSUPPORTED_FORMAT",
                "the source does not record exactly one Claude session id",
            ));
        };
        let mut agents = agents.into_iter();
        Ok(match (agents.next(), agents.next()) {
            (Some(agent), None) => Self {
                session_id: agent.to_owned(),
                native_session_id: native.to_owned(),
                file: format!("claude:{native}:agent:{agent}"),
                is_agent: true,
            },
            _ => Self {
                session_id: native.to_owned(),
                native_session_id: native.to_owned(),
                file: format!("claude:{native}:main"),
                is_agent: false,
            },
        })
    }
}

struct Graph<'a> {
    rows: &'a [Row],
    by_uuid: HashMap<&'a str, usize>,
    parents: HashSet<&'a str>,
    last: Option<usize>,
    duplicates: HashSet<usize>,
}

impl<'a> Graph<'a> {
    fn build(rows: &'a [Row]) -> Result<Self, Error> {
        let mut graph = Self {
            rows,
            by_uuid: HashMap::new(),
            parents: HashSet::new(),
            last: None,
            duplicates: HashSet::new(),
        };
        for (index, row) in rows.iter().enumerate() {
            let Some(uuid) = identifier(row, "uuid")? else {
                continue;
            };
            graph.parents.extend(identifier(row, "parentUuid")?);
            let Some(&first) = graph.by_uuid.get(uuid) else {
                graph.by_uuid.insert(uuid, index);
                graph.last = Some(index);
                continue;
            };
            if !is_copy(&rows[first], row) {
                return Err(Error::source(
                    "DUPLICATE_CONFLICT",
                    format!(
                        "lines {} and {} share a uuid but differ",
                        rows[first].line, row.line
                    ),
                ));
            }
            graph.duplicates.insert(index);
        }
        Ok(graph)
    }

    fn copied_into(&self, later: &[&Snapshot]) -> Result<HashSet<usize>, Error> {
        let mut copied = HashSet::new();
        for row in later.iter().flat_map(|snapshot| &snapshot.rows) {
            let uuid = text(&row.value, "uuid");
            let Some(&index) = uuid.and_then(|uuid| self.by_uuid.get(uuid)) else {
                continue;
            };
            if !is_copy_across_sessions(&self.rows[index], row) {
                return Err(Error::source(
                    "DUPLICATE_CONFLICT",
                    format!(
                        "line {} of an ancestor and line {} of a later session share a uuid but differ",
                        self.rows[index].line, row.line
                    ),
                ));
            }
            copied.insert(index);
        }
        Ok(copied)
    }

    fn active_path(&self, branch: Option<&str>) -> Result<HashSet<usize>, Error> {
        let recorded_leaf = self.recorded_leaf()?;
        if let Some(branch) = branch {
            let selected = self.by_uuid.get_key_value(branch).filter(|(uuid, index)| {
                !self.parents.contains(*uuid) || recorded_leaf == Some(**index)
            });
            let Some((_, &leaf)) = selected else {
                return Err(Error::selection(
                    "BRANCH_NOT_FOUND",
                    "--branch does not name a leaf row of this session",
                ));
            };
            return self.path_to(leaf);
        }

        let Some(tail) = self.last else {
            return Ok(HashSet::new());
        };
        let path = self.path_to(tail)?;
        match recorded_leaf {
            Some(leaf) if !path.contains(&leaf) => Err(Error::selection(
                "AMBIGUOUS_BRANCH",
                format!(
                    "the recorded leaf is not on the last path; select one with --branch: {}, {}",
                    self.uuid(leaf),
                    self.uuid(tail)
                ),
            )),
            _ => Ok(path),
        }
    }

    fn recorded_leaf(&self) -> Result<Option<usize>, Error> {
        let last_prompt = self
            .rows
            .iter()
            .rfind(|row| text(&row.value, "type") == Some("last-prompt"));
        let Some(row) = last_prompt else {
            return Ok(None);
        };
        let leaf = identifier(row, "leafUuid")?;
        Ok(leaf.and_then(|uuid| self.by_uuid.get(uuid)).copied())
    }

    fn path_to(&self, leaf: usize) -> Result<HashSet<usize>, Error> {
        let mut path = HashSet::new();
        let mut current = Some(leaf);
        while let Some(index) = current {
            if !path.insert(index) {
                return Err(self.broken_link(index));
            }
            let next = self.parent(index)?;
            let is_logical_link = identifier(&self.rows[index], "parentUuid")?.is_none();
            current = next.filter(|next| !(is_logical_link && path.contains(next)));
        }

        let messages: HashSet<&str> = path.iter().filter_map(|i| self.message_id(*i)).collect();
        let siblings = (0..self.rows.len())
            .filter(|index| self.is_first_copy(*index))
            .filter(|index| {
                self.message_id(*index)
                    .is_some_and(|id| messages.contains(id))
            });
        path.extend(siblings);

        let mut calls = HashSet::new();
        for index in &path {
            calls.extend(self.block_ids(*index, "assistant", "id")?);
        }
        for index in (0..self.rows.len()).filter(|index| self.is_first_copy(*index)) {
            let results = self.block_ids(index, "user", "tool_use_id")?;
            if results.iter().any(|id| calls.contains(id)) {
                path.insert(index);
            }
        }
        Ok(path)
    }

    fn parent(&self, index: usize) -> Result<Option<usize>, Error> {
        if let Some(parent) = identifier(&self.rows[index], "parentUuid")? {
            let found = self.by_uuid.get(parent).copied();
            return found.map(Some).ok_or_else(|| self.broken_link(index));
        }
        self.logical_parent(index)
    }

    fn logical_parent(&self, index: usize) -> Result<Option<usize>, Error> {
        let row = &self.rows[index];
        if text(&row.value, "subtype") != Some("compact_boundary") {
            return Ok(None);
        }
        let logical = identifier(row, "logicalParentUuid")?;
        Ok(logical.and_then(|uuid| self.by_uuid.get(uuid)).copied())
    }

    fn is_first_copy(&self, index: usize) -> bool {
        self.rows[index].value.contains_key("uuid") && !self.duplicates.contains(&index)
    }

    fn message_id(&self, index: usize) -> Option<&'a str> {
        let row = &self.rows[index].value;
        if text(row, "type") != Some("assistant") {
            return None;
        }
        text(row.get("message")?.as_object()?, "id")
    }

    fn block_ids(&self, index: usize, record_type: &str, key: &str) -> Result<Vec<&'a str>, Error> {
        let row = &self.rows[index];
        if text(&row.value, "type") != Some(record_type) {
            return Ok(Vec::new());
        }
        let blocks = message_blocks(row)?;
        Ok(blocks
            .iter()
            .filter_map(|block| text(block.fields?, key))
            .collect())
    }

    fn uuid(&self, index: usize) -> &str {
        text(&self.rows[index].value, "uuid").unwrap_or_default()
    }

    fn broken_link(&self, index: usize) -> Error {
        Error::source(
            "BROKEN_PARENT_LINK",
            format!(
                "the parent of line {} is missing or forms a cycle",
                self.rows[index].line
            ),
        )
    }
}

struct Mapper<'a> {
    identity: &'a Identity,
    graph: &'a Graph<'a>,
    earlier_uuids: HashSet<&'a str>,
    events: Vec<Event>,
    exclusions: Counts,
    warnings: Vec<Warning>,
    turns: u64,
    compaction: Option<OpenCompaction>,
    question_calls: HashSet<String>,
}

struct OpenCompaction {
    event: usize,
    has_history: bool,
}

struct Draft {
    block: Option<usize>,
    event_id: String,
    role: &'static str,
    kind: EventKind,
    call_id: Option<String>,
    content: Value,
    holds_user_answer: bool,
    loses_precision: bool,
}

impl Mapper<'_> {
    fn map_row(&mut self, row: &Row) -> Result<(), Error> {
        match text(&row.value, "type") {
            Some("user") => self.map_user(row),
            Some("assistant") => self.map_assistant(row),
            Some("attachment") => self.map_attachment(row),
            _ => self.map_system(row),
        }
    }

    fn map_user(&mut self, row: &Row) -> Result<(), Error> {
        let content = message_blocks(row)?;
        if has_tool_result(&content) {
            return self.map_tool_results(row, &content);
        }
        if flag(row, "isCompactSummary") {
            return self.map_summary(row, &content);
        }
        let kind = match self.in_session(user_origin(row, &content)) {
            Origin::Input => {
                self.turns += 1;
                EventKind::Message
            }
            Origin::AgentPrompt => EventKind::Message,
            Origin::Interruption => EventKind::Lifecycle,
            Origin::Excluded(reason) => {
                self.exclude(reason);
                return Ok(());
            }
            Origin::Unknown(..) => return Ok(()),
        };
        let content = self.message_content(row, &content)?;
        self.push_row_event(row, "user", kind, content)
    }

    fn map_tool_results(&mut self, row: &Row, content: &[Block]) -> Result<(), Error> {
        for block in content {
            match block.name {
                Some("tool_result") => {}
                Some("text" | "image" | "document") => {
                    self.exclude("host_injected");
                    continue;
                }
                _ => continue,
            }
            let fields = block.fields.ok_or_else(|| invalid_record(row.line))?;
            let output = match fields.get("content") {
                None | Some(Value::Null) => Value::Null,
                Some(Value::String(output)) => json!(output),
                Some(_) => {
                    let inner = result_blocks(row, block)?;
                    Value::Array(known_blocks(row, "result_block", &inner)?)
                }
            };
            let status = match fields.get("is_error").and_then(Value::as_bool) {
                Some(true) => Some("error"),
                Some(false) => Some("ok"),
                None => None,
            };
            self.push_result(row, block, content.len(), status, output)?;
        }
        Ok(())
    }

    fn push_result(
        &mut self,
        row: &Row,
        block: &Block,
        block_count: usize,
        status: Option<&str>,
        output: Value,
    ) -> Result<(), Error> {
        let fields = block.fields.ok_or_else(|| invalid_record(row.line))?;
        let pointer = format!("/message/content/{}/content", block.index);
        let call_id = required_identifier(row, fields, "tool_use_id")?;
        self.push(
            row,
            Draft {
                block: Some(block.index),
                event_id: block_event_id(row, block, block_count)?,
                role: "tool",
                kind: EventKind::ToolResult,
                holds_user_answer: self.question_calls.contains(&call_id) && has_answers(row),
                call_id: Some(call_id),
                content: json!({"status": status, "output": output}),
                loses_precision: row.loses_precision(&pointer),
            },
        )
    }

    fn map_summary(&mut self, row: &Row, content: &[Block]) -> Result<(), Error> {
        let summary = self.message_content(row, content)?;
        match self.compaction.take() {
            Some(open) if open.has_history => self.exclude("compaction_summary"),
            Some(open) => self.events[open.event].content["summary"] = summary,
            None => {
                let has_history = self
                    .events
                    .iter()
                    .any(|event| event.kind == EventKind::Message);
                if has_history {
                    self.exclude("compaction_summary");
                } else {
                    self.warn_missing_history(row);
                }
                let summary = if has_history { Value::Null } else { summary };
                let content = json!({"trigger": null, "summary": summary});
                self.push_row_event(row, "system", EventKind::Compaction, content)?;
            }
        }
        Ok(())
    }

    fn map_assistant(&mut self, row: &Row) -> Result<(), Error> {
        let content = message_blocks(row)?;
        for block in &content {
            match rule("assistant_block", block.name) {
                None => continue,
                Some(Some(reason)) => {
                    self.exclude(reason);
                    continue;
                }
                Some(None) => {}
            }
            if block.name == Some("advisor_tool_result") {
                let inner = advisor_result(row, block)?;
                let is_error = inner.name == Some("advisor_tool_result_error");
                let output = Value::Array(known_blocks(row, "result_block", &[inner])?);
                let status = is_error.then_some("error");
                self.push_result(row, block, content.len(), status, output)?;
                continue;
            }

            let event_id = block_event_id(row, block, content.len())?;
            let draft = match (block.text, block.fields) {
                (Some(text), _) => Draft {
                    block: Some(block.index),
                    event_id,
                    role: "assistant",
                    kind: EventKind::Message,
                    call_id: None,
                    content: json!(text),
                    holds_user_answer: false,
                    loses_precision: false,
                },
                (None, Some(fields)) => {
                    let name = text(fields, "name").ok_or_else(|| invalid_record(row.line))?;
                    let input = fields.get("input").cloned().unwrap_or_default();
                    let pointer = format!("/message/content/{}/input", block.index);
                    let call_id = required_identifier(row, fields, "id")?;
                    if name == QUESTION_TOOL {
                        self.question_calls.insert(call_id.clone());
                    }
                    Draft {
                        block: Some(block.index),
                        event_id,
                        role: "assistant",
                        kind: EventKind::ToolCall,
                        call_id: Some(call_id),
                        content: json!({"name": name, "input": sort_keys(input)}),
                        holds_user_answer: false,
                        loses_precision: row.loses_precision(&pointer),
                    }
                }
                (None, None) => return Err(invalid_record(row.line)),
            };
            self.push(row, draft)?;
        }
        Ok(())
    }

    fn map_attachment(&mut self, row: &Row) -> Result<(), Error> {
        let attachment = object(row, "attachment")?;
        match rule("attachment", text(attachment, "type")) {
            None => return Ok(()),
            Some(Some(reason)) => {
                self.exclude(reason);
                return Ok(());
            }
            Some(None) => {}
        }
        match self.in_session(queued_origin(row, attachment)) {
            Origin::Excluded(reason) => self.exclude(reason),
            Origin::Unknown(..) => {}
            _ => {
                let prompt = blocks(row, attachment.get("prompt"))?;
                let content = self.message_content(row, &prompt)?;
                self.push_row_event(row, "user", EventKind::Message, content)?;
            }
        }
        Ok(())
    }

    fn map_system(&mut self, row: &Row) -> Result<(), Error> {
        match rule("system", text(&row.value, "subtype")) {
            None => return Ok(()),
            Some(Some(reason)) => {
                self.exclude(reason);
                return Ok(());
            }
            Some(None) => {}
        }
        let index = self.graph.by_uuid[required_identifier(row, &row.value, "uuid")?.as_str()];
        let logical_parent = text(&row.value, "logicalParentUuid");
        let is_in_ancestor = logical_parent.is_some_and(|uuid| self.earlier_uuids.contains(uuid));
        let parent = self.graph.parent(index)?;
        let has_history = is_in_ancestor || parent.is_some_and(|parent| parent < index);
        if !has_history {
            self.warn_missing_history(row);
        }
        let metadata = row.value.get("compactMetadata").and_then(Value::as_object);
        let trigger = metadata.and_then(|metadata| text(metadata, "trigger"));
        self.compaction = Some(OpenCompaction {
            event: self.events.len(),
            has_history,
        });
        let content = json!({"trigger": trigger, "summary": null});
        self.push_row_event(row, "system", EventKind::Compaction, content)
    }

    fn message_content(&mut self, row: &Row, content: &[Block]) -> Result<Value, Error> {
        let mut kept = Vec::new();
        for block in content {
            let is_reminder = content.len() > 1 && block.text.is_some_and(is_system_reminder);
            if is_reminder {
                self.exclude("system_reminder");
            } else {
                kept.push(*block);
            }
        }
        kept.retain(|block| rule("user_block", block.name).is_some());
        if let [
            Block {
                text: Some(text), ..
            },
        ] = kept[..]
        {
            return Ok(json!(text));
        }
        Ok(Value::Array(known_blocks(row, "user_block", &kept)?))
    }

    fn push_row_event(
        &mut self,
        row: &Row,
        role: &'static str,
        kind: EventKind,
        content: Value,
    ) -> Result<(), Error> {
        let draft = Draft {
            block: None,
            event_id: required_identifier(row, &row.value, "uuid")?,
            role,
            kind,
            call_id: None,
            content,
            holds_user_answer: false,
            loses_precision: false,
        };
        self.push(row, draft)
    }

    fn push(&mut self, row: &Row, draft: Draft) -> Result<(), Error> {
        self.events.push(Event {
            seq: 0,
            session_id: Some(self.identity.session_id.clone()),
            source_host: None,
            source_ref: SourceRef {
                file: self.identity.file.clone(),
                line: row.line,
                block: draft.block.map(|block| block as u64),
            },
            event_id: Some(draft.event_id),
            turn_id: (self.turns > 0).then(|| format!("turn-{}", self.turns)),
            timestamp: identifier(row, "timestamp")?.map(str::to_owned),
            role: Some(draft.role.to_owned()),
            kind: draft.kind,
            parent_id: identifier(row, "parentUuid")?.map(str::to_owned),
            call_id: draft.call_id,
            content: draft.content,
            turn: (self.turns > 0).then_some(self.turns),
            holds_user_answer: draft.holds_user_answer,
            loses_precision: draft.loses_precision,
        });
        Ok(())
    }

    fn in_session<'a>(&self, origin: Origin<'a>) -> Origin<'a> {
        match origin {
            Origin::Excluded(reason) if Some(reason) == PEER && self.identity.is_agent => {
                Origin::AgentPrompt
            }
            origin => origin,
        }
    }

    fn exclude(&mut self, reason: &str) {
        self.exclusions.add(reason, 1);
    }

    fn warn_missing_history(&mut self, row: &Row) {
        self.warnings.push(Warning {
            code: "HISTORY_MAY_BE_MISSING",
            file: Some(self.identity.file.clone()),
            line: Some(row.line),
            block: None,
            subject: None,
            count: 1,
            text: "the rows before this compaction are not in the source",
        });
    }
}

enum Origin<'a> {
    Input,
    AgentPrompt,
    Interruption,
    Excluded(&'static str),
    Unknown(&'static str, Option<&'a str>),
}

fn starts_turn(row: &Row) -> Result<bool, Error> {
    if text(&row.value, "type") != Some("user") || flag(row, "isCompactSummary") {
        return Ok(false);
    }
    let content = message_blocks(row)?;
    Ok(!has_tool_result(&content) && matches!(user_origin(row, &content), Origin::Input))
}

fn user_origin<'a>(row: &'a Row, content: &[Block]) -> Origin<'a> {
    let is_meta = flag(row, "isMeta");
    if let Some(origin) = row.value.get("origin").and_then(Value::as_object) {
        return origin_rule("origin", text(origin, "kind"), is_meta);
    }
    let only_text = match content {
        [block] => block.text,
        _ => None,
    };
    let turn_origin = text(&row.value, "turnOrigin");
    if !is_meta && only_text.is_some_and(|text| INTERRUPTIONS.contains(&text)) {
        return Origin::Interruption;
    }
    if turn_origin.is_some() {
        return origin_rule("turn_origin", turn_origin, is_meta);
    }
    if is_meta {
        return Origin::Excluded("meta");
    }
    let is_local_command = |text: &str| LOCAL_COMMAND_TAGS.iter().any(|tag| text.starts_with(tag));
    if only_text.is_some_and(is_local_command) {
        return Origin::Excluded("local_command");
    }
    let is_first = row.value.get("parentUuid").is_none_or(Value::is_null);
    let is_briefed = text(&row.value, "brief").is_some();
    if flag(row, "isSidechain") && (is_first || is_briefed) {
        return Origin::AgentPrompt;
    }
    Origin::Unknown("origin", Some("missing"))
}

fn queued_origin<'a>(row: &Row, attachment: &'a Map<String, Value>) -> Origin<'a> {
    let is_meta = flag(row, "isMeta") || attachment.get("isMeta") == Some(&Value::Bool(true));
    let origin = attachment.get("origin").and_then(Value::as_object);
    match origin {
        Some(origin) => origin_rule("origin", text(origin, "kind"), is_meta),
        None if is_meta => Origin::Excluded("meta"),
        None if hosts_own_prompt(attachment) => Origin::Input,
        None if text(attachment, "commandMode") == Some("task-notification") => {
            origin_rule("origin", Some("task-notification"), is_meta)
        }
        None => Origin::Unknown("origin", Some("missing")),
    }
}

fn hosts_own_prompt(attachment: &Map<String, Value>) -> bool {
    text(attachment, "commandMode") == Some("prompt")
        && attachment.get("hostsOwnTurn") == Some(&Value::Bool(true))
}

fn origin_rule<'a>(place: &'static str, name: Option<&'a str>, is_meta: bool) -> Origin<'a> {
    match rule(place, name) {
        None => Origin::Unknown(place, name),
        Some(Some(reason)) => Origin::Excluded(reason),
        Some(None) if is_meta => Origin::Excluded("meta"),
        Some(None) => Origin::Input,
    }
}

#[derive(Clone, Copy)]
struct Block<'a> {
    index: usize,
    name: Option<&'a str>,
    text: Option<&'a str>,
    fields: Option<&'a Map<String, Value>>,
}

fn message_blocks(row: &Row) -> Result<Vec<Block<'_>>, Error> {
    blocks(row, object(row, "message")?.get("content"))
}

fn blocks<'a>(row: &Row, content: Option<&'a Value>) -> Result<Vec<Block<'a>>, Error> {
    match content {
        Some(Value::String(text)) => Ok(vec![Block {
            index: 0,
            name: Some("text"),
            text: Some(text),
            fields: None,
        }]),
        Some(Value::Array(items)) => items
            .iter()
            .enumerate()
            .map(|(index, item)| block(row, index, item))
            .collect(),
        _ => Err(invalid_record(row.line)),
    }
}

fn block<'a>(row: &Row, index: usize, item: &'a Value) -> Result<Block<'a>, Error> {
    let fields = item.as_object().ok_or_else(|| invalid_record(row.line))?;
    let name = text(fields, "type");
    let body = text(fields, "text");
    if name == Some("text") && body.is_none() {
        return Err(invalid_record(row.line));
    }
    Ok(Block {
        index,
        name,
        text: body.filter(|_| name == Some("text")),
        fields: Some(fields),
    })
}

fn result_blocks<'a>(row: &Row, block: &Block<'a>) -> Result<Vec<Block<'a>>, Error> {
    match block.fields.and_then(|fields| fields.get("content")) {
        None | Some(Value::Null) => Ok(Vec::new()),
        content => blocks(row, content),
    }
}

fn advisor_result<'a>(row: &Row, outer: &Block<'a>) -> Result<Block<'a>, Error> {
    let content = outer.fields.and_then(|fields| fields.get("content"));
    block(row, 0, content.ok_or_else(|| invalid_record(row.line))?)
}

fn has_answers(row: &Row) -> bool {
    let result = row.value.get("toolUseResult").and_then(Value::as_object);
    let answers = result.and_then(|result| result.get("answers")?.as_object());
    answers.is_some_and(|answers| !answers.is_empty())
}

fn has_tool_result(content: &[Block]) -> bool {
    content
        .iter()
        .any(|block| block.name == Some("tool_result"))
}

fn known_blocks(row: &Row, place: &'static str, content: &[Block]) -> Result<Vec<Value>, Error> {
    content
        .iter()
        .filter(|block| rule(place, block.name).is_some())
        .map(|block| map_block(row, block))
        .collect()
}

fn map_block(row: &Row, block: &Block) -> Result<Value, Error> {
    if let Some(text) = block.text {
        return Ok(json!({"type": "text", "text": text}));
    }
    let fields = block.fields.ok_or_else(|| invalid_record(row.line))?;
    match block.name {
        Some("image" | "document" | "advisor_redacted_result") => {
            let source = fields.get("source").and_then(Value::as_object);
            Ok(json!({
                "type": block.name,
                "media_type": source.and_then(|source| text(source, "media_type")),
                "file_name": text(fields, "title"),
                "body_omitted": true,
            }))
        }
        Some("tool_reference") => Ok(json!({
            "type": block.name,
            "tool_name": text(fields, "tool_name"),
        })),
        Some("advisor_tool_result_error") => Ok(json!({
            "type": block.name,
            "error_code": text(fields, "error_code"),
        })),
        _ => Err(invalid_record(row.line)),
    }
}

fn is_system_reminder(text: &str) -> bool {
    const END: &str = "</system-reminder>";
    let trimmed = text.trim();
    trimmed.starts_with("<system-reminder>")
        && trimmed.find(END) == trimmed.len().checked_sub(END.len())
}

fn provider_versions(rows: &[Row]) -> Result<(Vec<String>, u64), Error> {
    let mut versions = BTreeSet::new();
    for row in rows {
        versions.extend(identifier(row, "version")?);
    }
    let is_verified = |version: &&str| {
        let parts: Option<Vec<u32>> = version.split('.').map(|part| part.parse().ok()).collect();
        parts.is_some_and(|parts| {
            parts[..] >= OLDEST_VERIFIED[..] && parts[..] <= NEWEST_VERIFIED[..]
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

fn block_event_id(row: &Row, block: &Block, block_count: usize) -> Result<String, Error> {
    let uuid = required_identifier(row, &row.value, "uuid")?;
    if block_count == 1 {
        return Ok(uuid);
    }
    Ok(format!("{uuid}:{}", block.index))
}

fn is_copy(left: &Row, right: &Row) -> bool {
    ["type", "message", "attachment"]
        .iter()
        .all(|key| left.value.get(*key) == right.value.get(*key))
}

fn is_copy_across_sessions(ancestor: &Row, later: &Row) -> bool {
    let message_without_usage = |row: &Row| {
        let mut message = row.value.get("message").cloned();
        if let Some(Value::Object(fields)) = &mut message {
            fields.remove("usage");
        }
        message
    };
    ["type", "attachment"]
        .iter()
        .all(|key| ancestor.value.get(*key) == later.value.get(*key))
        && message_without_usage(ancestor) == message_without_usage(later)
}

fn flag(row: &Row, key: &str) -> bool {
    row.value.get(key) == Some(&Value::Bool(true))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::snapshot::read_source;

    fn adapted(name: &str) -> Adapted {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/claude")
            .join(format!("{name}.jsonl"));
        adapt(&read_source(&path, false).unwrap(), Context::default()).unwrap()
    }

    #[test]
    fn tool_events_keep_their_ids_order_and_status() {
        let events = adapted("conversation").events;
        let tools: Vec<_> = events
            .iter()
            .filter(|event| event.call_id.is_some())
            .map(|event| {
                (
                    event.event_id.as_deref().unwrap(),
                    event.parent_id.as_deref().unwrap(),
                    event.call_id.as_deref().unwrap(),
                    event.kind,
                    event.content.to_string(),
                )
            })
            .collect();
        let (call, result) = (EventKind::ToolCall, EventKind::ToolResult);
        let content = [
            r#"{"name":"Read","input":{"limit":2,"path":"b.txt"}}"#,
            r#"{"name":"Read","input":{"path":"a.txt"}}"#,
            r#"{"status":null,"output":"first file"}"#,
            r#"{"status":"error","output":"no such file"}"#,
        ]
        .map(str::to_owned);
        let [first, second, third, fourth] = content;
        assert_eq!(
            tools,
            [
                ("c05", "c04", "toolu_a", call, first),
                ("c06", "c05", "toolu_b", call, second),
                ("c07", "c05", "toolu_a", result, third),
                ("c08", "c06", "toolu_b", result, fourth),
            ]
        );
    }

    #[test]
    fn released_data_leaves_a_digest_and_every_field_that_is_read() {
        let record = |data: &str| {
            let image =
                json!({"type": "image", "source": {"media_type": "image/png", "data": data}});
            let document = json!({
                "type": "document",
                "title": "plan.md",
                "source": {"media_type": "text/plain", "data": data},
            });
            let record = json!({
                "message": {"content": [
                    document,
                    {"type": "tool_result", "tool_use_id": "t1", "content": [image]},
                    {"type": "tool_use", "input": {"type": "image", "source": {"data": data}}},
                ]},
                "attachment": {"type": "queued_command", "prompt": [image]},
            });
            record.as_object().unwrap().clone()
        };
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let mut released = record("abc");
        release_bodies(&mut released);
        let mut expected = record(digest);
        expected["message"]["content"][2]["input"]["source"]["data"] = json!("abc");
        assert_eq!(released, expected);
    }

    #[test]
    fn a_tool_use_result_keeps_only_the_agent_and_the_answers() {
        let released = |result: Value| {
            let mut record = Map::from_iter([("toolUseResult".to_owned(), result)]);
            release_bodies(&mut record);
            record.remove("toolUseResult")
        };
        assert_eq!(
            released(json!({"file": "body", "answers": {"a": "b"}, "agentId": "x"})),
            Some(json!({"agentId": "x", "answers": {"a": "b"}}))
        );
        assert_eq!(released(json!("body")), None);
        assert_eq!(released(json!([{"type": "image"}])), None);
    }

    #[test]
    fn a_subagent_prompt_is_a_message_and_not_a_user_turn() {
        let adapted = adapted("subagent");
        assert_eq!(adapted.session.session_id, "agent-demo");
        assert_eq!(
            adapted.session.native_session_id.as_deref(),
            Some("demo-parent")
        );
        assert_eq!(adapted.total_turns, 0);
        assert_eq!(adapted.events[0].content, "Look up the file");
        assert!(adapted.events.iter().all(|event| event.turn_id.is_none()));
    }

    #[test]
    fn every_known_type_is_documented() {
        let document = include_str!("../../references/providers.md");
        for (place, name, rule) in KNOWN_TYPES {
            let result = match rule {
                Some(reason) => format!("excluded: `{reason}` |"),
                None => "mapped: ".to_owned(),
            };
            let entry = format!("| {place} | `{name}` | {result}");
            assert!(document.contains(&entry), "{entry}");
        }
    }
}
