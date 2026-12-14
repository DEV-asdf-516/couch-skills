use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use couch_handover::snapshot::{Row, read_source};
use serde_json::{Map, Value};

use crate::store::{Entry, SessionRecord};

const TIME_TO_APPEAR: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const COMMAND_NAME: &str = "<command-name>";
const COMMAND_OUTPUT: &str = "<local-command-stdout>";
const COMMAND_CAVEAT: &str = "<local-command-caveat>";

pub fn classify(rows: &[Row]) -> Entry {
    let Some(current) = rows.iter().rposition(|row| starts_turn(row, rows)) else {
        return Entry::Unknown;
    };
    let is_request = |row: &Row| starts_turn(row, rows) && is_human(&row.value);
    let Some(start) = rows.iter().rposition(is_request) else {
        return Entry::Unknown;
    };
    if start != current && !calls_couch_toss(&rows[start].value) {
        return Entry::Existing;
    }
    let earlier = &rows[..start];
    let mut entry = Entry::Empty;
    for row in earlier.iter().filter(|row| is_main_chain(&row.value)) {
        let is_work = match text(&row.value, "type") {
            Some("assistant") => true,
            Some("system") => text(&row.value, "subtype") == Some("compact_boundary"),
            Some("user") => flag(&row.value, "isCompactSummary") || !is_idle(row, earlier),
            _ if is_conversation(&row.value) => return Entry::Unknown,
            _ => false,
        };
        if is_work {
            entry = Entry::Existing;
        }
    }
    entry
}

pub fn rows_until_call(session: &SessionRecord) -> Vec<Row> {
    let deadline = Instant::now() + TIME_TO_APPEAR;
    loop {
        let Ok(snapshot) = read_source(Path::new(&session.transcript), true) else {
            return Vec::new();
        };
        let mut rows = snapshot.rows;
        if let Some(call) = rows.iter().position(|row| holds_call(&row.value, session)) {
            rows.truncate(call + 1);
            return rows;
        }
        if Instant::now() >= deadline {
            return Vec::new();
        }
        sleep(POLL_INTERVAL);
    }
}

fn holds_call(row: &Map<String, Value>, session: &SessionRecord) -> bool {
    let is_call = |block: &Value| {
        block["type"] == "tool_use" && block["id"].as_str() == session.call.as_deref()
    };
    text(row, "type") == Some("assistant")
        && text(row, "sessionId") == Some(&session.session)
        && session.call.is_some()
        && content(row)
            .and_then(Value::as_array)
            .is_some_and(|blocks| blocks.iter().any(is_call))
}

fn starts_turn(row: &Row, rows: &[Row]) -> bool {
    text(&row.value, "type") == Some("user")
        && is_main_chain(&row.value)
        && !flag(&row.value, "isCompactSummary")
        && !has_tool_result(&row.value)
        && !is_idle(row, rows)
}

fn is_idle(row: &Row, rows: &[Row]) -> bool {
    let starts_with =
        |row: &Row, tag: &str| only_text(&row.value).is_some_and(|text| text.starts_with(tag));
    if flag(&row.value, "isMeta")
        || starts_with(row, COMMAND_OUTPUT)
        || starts_with(row, COMMAND_CAVEAT)
    {
        return true;
    }
    let is_command = only_text(&row.value).is_some_and(|text| text.contains(COMMAND_NAME));
    let id = text(&row.value, "uuid");
    is_command
        && id.is_some()
        && rows.iter().any(|output| {
            starts_with(output, COMMAND_OUTPUT) && text(&output.value, "parentUuid") == id
        })
}

fn calls_couch_toss(row: &Map<String, Value>) -> bool {
    let name = only_text(row)
        .and_then(|text| text.split_once(COMMAND_NAME))
        .and_then(|(_, rest)| rest.split_once("</command-name>"));
    name.is_some_and(|(name, _)| name.trim().trim_start_matches('/') == "couch-toss")
}

fn is_human(row: &Map<String, Value>) -> bool {
    match row.get("origin") {
        Some(origin) => origin["kind"] == "human",
        None => matches!(text(row, "turnOrigin"), Some("human" | "sdk")),
    }
}

fn is_conversation(row: &Map<String, Value>) -> bool {
    row.contains_key("message") && text(row, "uuid").is_some()
}

fn is_main_chain(row: &Map<String, Value>) -> bool {
    !flag(row, "isSidechain")
}

fn has_tool_result(row: &Map<String, Value>) -> bool {
    let blocks = content(row).and_then(Value::as_array);
    blocks.is_some_and(|blocks| blocks.iter().any(|block| block["type"] == "tool_result"))
}

fn only_text(row: &Map<String, Value>) -> Option<&str> {
    match content(row)? {
        Value::String(text) => Some(text),
        Value::Array(blocks) => match &blocks[..] {
            [block] => block["text"].as_str(),
            _ => None,
        },
        _ => None,
    }
}

fn content(row: &Map<String, Value>) -> Option<&Value> {
    row.get("message")?.get("content")
}

fn text<'a>(row: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    row.get(name)?.as_str()
}

fn flag(row: &Map<String, Value>, name: &str) -> bool {
    row.get(name) == Some(&Value::Bool(true))
}
