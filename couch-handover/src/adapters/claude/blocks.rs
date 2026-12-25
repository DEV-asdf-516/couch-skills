use serde_json::{Map, Value, json};

use super::super::{object, required_identifier, text};
use super::rules::rule;
use crate::model::Error;
use crate::snapshot::{Row, invalid_record};

#[derive(Clone, Copy)]
pub(super) struct Block<'a> {
    pub(super) index: usize,
    pub(super) name: Option<&'a str>,
    pub(super) text: Option<&'a str>,
    pub(super) fields: Option<&'a Map<String, Value>>,
}

pub(super) fn message_blocks(row: &Row) -> Result<Vec<Block<'_>>, Error> {
    blocks(row, object(row, "message")?.get("content"))
}

pub(super) fn blocks<'a>(row: &Row, content: Option<&'a Value>) -> Result<Vec<Block<'a>>, Error> {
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

pub(super) fn block<'a>(row: &Row, index: usize, item: &'a Value) -> Result<Block<'a>, Error> {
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

pub(super) fn result_blocks<'a>(row: &Row, block: &Block<'a>) -> Result<Vec<Block<'a>>, Error> {
    match block.fields.and_then(|fields| fields.get("content")) {
        None | Some(Value::Null) => Ok(Vec::new()),
        content => blocks(row, content),
    }
}

pub(super) fn advisor_result<'a>(row: &Row, outer: &Block<'a>) -> Result<Block<'a>, Error> {
    let content = outer.fields.and_then(|fields| fields.get("content"));
    block(row, 0, content.ok_or_else(|| invalid_record(row.line))?)
}

pub(super) fn has_answers(row: &Row) -> bool {
    let result = row.value.get("toolUseResult").and_then(Value::as_object);
    let answers = result.and_then(|result| result.get("answers")?.as_object());
    answers.is_some_and(|answers| !answers.is_empty())
}

pub(super) fn has_tool_result(content: &[Block]) -> bool {
    content
        .iter()
        .any(|block| block.name == Some("tool_result"))
}

pub(super) fn known_blocks(
    row: &Row,
    place: &'static str,
    content: &[Block],
) -> Result<Vec<Value>, Error> {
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

pub(super) fn is_system_reminder(text: &str) -> bool {
    const END: &str = "</system-reminder>";
    let trimmed = text.trim();
    trimmed.starts_with("<system-reminder>")
        && trimmed.find(END) == trimmed.len().checked_sub(END.len())
}

pub(super) fn block_event_id(
    row: &Row,
    block: &Block,
    block_count: usize,
) -> Result<String, Error> {
    let uuid = required_identifier(row, &row.value, "uuid")?;
    if block_count == 1 {
        return Ok(uuid);
    }
    Ok(format!("{uuid}:{}", block.index))
}
