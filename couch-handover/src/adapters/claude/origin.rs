use serde_json::{Map, Value};

use super::super::text;
use super::blocks::{Block, has_tool_result, message_blocks};
use super::records::flag;
use super::rules::rule;
use crate::model::Error;
use crate::snapshot::Row;

const INTERRUPTIONS: [&str; 2] = [
    "[Request interrupted by user]",
    "[Request interrupted by user for tool use]",
];
const LOCAL_COMMAND_TAGS: [&str; 3] = [
    "<command-name>",
    "<local-command-caveat>",
    "<local-command-stdout>",
];

pub(super) enum Origin<'a> {
    Input,
    AgentPrompt,
    Interruption,
    Excluded(&'static str),
    Unknown(&'static str, Option<&'a str>),
}

pub(super) fn starts_turn(row: &Row) -> Result<bool, Error> {
    if text(&row.value, "type") != Some("user") || flag(row, "isCompactSummary") {
        return Ok(false);
    }
    let content = message_blocks(row)?;
    Ok(!has_tool_result(&content) && matches!(user_origin(row, &content), Origin::Input))
}

pub(super) fn user_origin<'a>(row: &'a Row, content: &[Block]) -> Origin<'a> {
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

pub(super) fn queued_origin<'a>(row: &Row, attachment: &'a Map<String, Value>) -> Origin<'a> {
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
