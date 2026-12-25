use serde_json::{Map, Value};

use super::super::{UnknownTypes, identifier_in, object, text};
use super::rules::rule;
use crate::model::{Error, sort_keys};
use crate::snapshot::{Row, invalid_record};

#[derive(Clone, Copy)]
pub(super) struct Entry<'a> {
    pub(super) row: &'a Row,
    pub(super) place: &'static str,
    pub(super) name: Option<&'a str>,
    pub(super) body: &'a Map<String, Value>,
    pub(super) pointer: &'static str,
}

impl<'a> Entry<'a> {
    pub(super) fn of(row: &'a Row) -> Result<Self, Error> {
        let record_type = text(&row.value, "type");
        if rule("record", record_type).is_none() {
            return Ok(Self {
                row,
                place: "record",
                name: record_type,
                body: &row.value,
                pointer: "",
            });
        }
        let payload = object(row, "payload")?;
        let payload_type = text(payload, "type");
        let (place, name) = match record_type {
            Some("response_item") => ("response", payload_type),
            Some("event_msg") if payload_type == Some("item_completed") => {
                let item = payload.get("item").and_then(Value::as_object);
                let item = item.ok_or_else(|| invalid_record(row.line))?;
                return Ok(Self {
                    row,
                    place: "item",
                    name: text(item, "type"),
                    body: item,
                    pointer: "/payload/item",
                });
            }
            Some("event_msg") => ("event", payload_type),
            _ => ("record", record_type),
        };
        Ok(Self {
            row,
            place,
            name,
            body: payload,
            pointer: "/payload",
        })
    }

    pub(super) fn is(&self, place: &str, name: &str) -> bool {
        self.place == place && self.name == Some(name)
    }

    pub(super) fn is_message_of(&self, role: &str) -> bool {
        self.is("response", "message") && text(self.body, "role") == Some(role)
    }

    fn is_message_item(&self) -> bool {
        self.is("item", "UserMessage") || self.is("item", "AgentMessage")
    }

    pub(super) fn identifier(&self, key: &str) -> Result<Option<&'a str>, Error> {
        identifier_in(self.row, self.body, key)
    }

    pub(super) fn turn_id(&self) -> Result<Option<&'a str>, Error> {
        let payload = match self.place {
            "record" => return Ok(None),
            _ => object(self.row, "payload")?,
        };
        let holder = match self.place {
            "response" => payload
                .get("internal_chat_message_metadata_passthrough")
                .and_then(Value::as_object),
            _ => Some(payload),
        };
        holder.map_or(Ok(None), |holder| {
            identifier_in(self.row, holder, "turn_id")
        })
    }

    pub(super) fn ordinal(&self) -> Result<u64, Error> {
        let ordinal = self.row.value.get("ordinal").and_then(Value::as_u64);
        ordinal.ok_or_else(|| invalid_record(self.row.line))
    }

    pub(super) fn blocks(&self, key: &str) -> Result<Vec<&'a Map<String, Value>>, Error> {
        let items = self.body.get(key).and_then(Value::as_array);
        items
            .and_then(|items| items.iter().map(Value::as_object).collect())
            .ok_or_else(|| invalid_record(self.row.line))
    }

    pub(super) fn texts(&self) -> Result<Vec<&'a str>, Error> {
        let blocks = self.blocks("content")?;
        Ok(blocks
            .iter()
            .filter_map(|block| text(block, "text"))
            .collect())
    }

    pub(super) fn mcp_blocks(&self) -> Result<Vec<&'a Map<String, Value>>, Error> {
        let result = self.body.get("result").and_then(Value::as_object);
        match result.and_then(|result| result.get("content")) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(content) => content
                .as_array()
                .and_then(|items| items.iter().map(Value::as_object).collect())
                .ok_or_else(|| invalid_record(self.row.line)),
        }
    }

    pub(super) fn fields(&self, keys: &[&str]) -> Value {
        let recorded: Map<String, Value> = keys
            .iter()
            .filter_map(|key| Some(((*key).to_owned(), self.body.get(*key)?.clone())))
            .collect();
        if recorded.is_empty() {
            return Value::Null;
        }
        sort_keys(Value::Object(recorded))
    }
}

pub(super) fn check_format(segments: &[Vec<Entry>]) -> Result<(), Error> {
    for entries in segments {
        let is_meta = |entry: &&Entry| entry.is("record", "session_meta");
        if entries.iter().filter(is_meta).count() != 1 {
            return Err(Error::source(
                "UNSUPPORTED_FORMAT",
                "the source does not hold exactly one Codex session_meta record",
            ));
        }
    }
    let has_items = segments.iter().flatten().any(Entry::is_message_item);
    let is_legacy =
        |entry: &Entry| entry.is("event", "user_message") || entry.is("event", "agent_message");
    if !has_items && segments.iter().flatten().any(is_legacy) {
        return Err(Error::source(
            "UNSUPPORTED_FORMAT",
            "the source records messages only as legacy user_message or agent_message events",
        ));
    }
    Ok(())
}

pub(super) fn find_unknown_types(entry: &Entry, unknown: &mut UnknownTypes) -> Result<(), Error> {
    let line = entry.row.line;
    let mut check = |place: &'static str, name: Option<&str>| {
        let is_known = rule(place, name).is_some();
        if !is_known {
            unknown.add(place, name, line);
        }
        is_known
    };

    if !check(entry.place, entry.name) {
        return Ok(());
    }
    let (block_place, blocks) = match (entry.place, entry.name) {
        ("item", Some("UserMessage")) => ("user_block", entry.blocks("content")?),
        ("item", Some("AgentMessage")) => ("agent_block", entry.blocks("content")?),
        ("item", Some("McpToolCall")) => ("mcp_block", entry.mcp_blocks()?),
        ("item", Some("Extension")) => {
            check("extension", text(entry.body, "kind"));
            return Ok(());
        }
        ("response", Some("message")) => {
            check("response_role", text(entry.body, "role"));
            ("response_block", entry.blocks("content")?)
        }
        ("response", Some("agent_message")) => ("response_block", entry.blocks("content")?),
        ("response", Some("function_call_output" | "custom_tool_call_output"))
            if entry.body.get("output").is_some_and(Value::is_array) =>
        {
            ("response_block", entry.blocks("output")?)
        }
        _ => return Ok(()),
    };
    for block in blocks {
        check(block_place, text(block, "type"));
    }
    Ok(())
}
