mod location;
mod mapping;
mod records;
#[cfg(test)]
mod tests;

use serde_json::{Map, Value, json};

use super::{Adapted, AdaptedFile, UnknownTypes, text};
use crate::model::{Counts, Error, EventKind, Session, SupportStatus, TurnRange, Warning};
use crate::snapshot::Snapshot;

pub use location::{
    Location, StorageRoot, cached_conversations, stored_conversations, transcripts_of,
};
use mapping::{Draft, Mapper};
use records::{call_id, classify, cut_fields, find_unknown_types, tool_calls};

const UNKNOWN_CONVERSATION: &str = "unknown";

pub fn is_record(record: &Map<String, Value>) -> bool {
    record.contains_key("step_index") && text(record, "type").is_some()
}

pub fn recorded_time(record: &Map<String, Value>) -> Option<&str> {
    text(record, "created_at")
}

pub fn adapt(
    snapshot: &Snapshot,
    location: &Location,
    allow_unknown: bool,
) -> Result<Adapted, Error> {
    let rows = &snapshot.rows;
    let mut unknown = UnknownTypes::default();
    for row in rows {
        find_unknown_types(row, &mut unknown)?;
    }
    unknown.check(allow_unknown)?;

    let recorded_id = location.conversation_id.as_deref();
    let session_id = recorded_id.unwrap_or(UNKNOWN_CONVERSATION);
    let file = format!("antigravity:{session_id}:{}", location.role);
    let source_host = location.source_host();
    let mut warnings = unknown.warnings(&file);
    if source_host.is_some() {
        warnings.push(Warning {
            code: "UNVERIFIED_HOST",
            file: Some(file.clone()),
            line: None,
            block: None,
            subject: None,
            count: 1,
            text: "the format of this host was not verified with its own transcripts",
        });
    }
    let cut_rows = rows.iter().filter(|row| cut_fields(row).next().is_some());
    warnings.extend(cut_rows.map(|row| Warning {
        code: "SOURCE_TRUNCATED",
        file: Some(file.clone()),
        line: Some(row.line),
        block: None,
        subject: None,
        count: 1,
        text: "the provider cut this record",
    }));

    let mut mapper = Mapper {
        recorded_id,
        source_host,
        file: &file,
        events: Vec::new(),
        exclusions: Counts::default(),
        turns: 0,
    };
    mapper.exclusions.add("unknown_record", unknown.total());
    let active = mapper.active_rows(rows)?;
    let mut result_calls = vec![None; active.len()];
    for (index, row) in active.iter().enumerate() {
        match classify(row) {
            Err(_) => {}
            Ok("USER_INPUT") => mapper.map_input(row)?,
            Ok("PLANNER_RESPONSE") => {
                let calls = tool_calls(row)?;
                let following = active[index + 1..].iter();
                let results = following.take_while(|row| classify(row) == Ok("GENERIC"));
                let is_linked = results.count() == calls.len();
                if is_linked {
                    for position in 0..calls.len() {
                        result_calls[index + 1 + position] = Some(call_id(row, position)?);
                    }
                }
                mapper.map_response(row, &calls, is_linked)?;
            }
            Ok("GENERIC") => mapper.map_result(row, result_calls[index].take())?,
            Ok("ERROR_MESSAGE") => {
                let error = text(&row.value, "error").or(text(&row.value, "content"));
                let content = json!({"type": "error_message", "text": error});
                mapper.push(row, Draft::new("system", EventKind::Lifecycle, content))?;
            }
            Ok(_) => mapper.exclude("host_injected"),
        }
    }

    let total_turns = mapper.turns;
    Ok(Adapted {
        session: Session {
            session_id: session_id.to_owned(),
            native_session_id: recorded_id.map(str::to_owned),
            relation: "selected",
            parent_session_id: None,
            link_event_id: None,
            status: "included",
            turn_range: TurnRange::whole(total_turns),
            open_turn_id: None,
        },
        total_turns,
        events: mapper.events,
        duplicate_records: 0,
        exclusions: mapper.exclusions,
        warnings,
        files: vec![AdaptedFile {
            provider_versions: Vec::new(),
            support_status: match location.root {
                Some(StorageRoot::App) => SupportStatus::Verified,
                _ => SupportStatus::Unverified,
            },
            file,
        }],
    })
}
