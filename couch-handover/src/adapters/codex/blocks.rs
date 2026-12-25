use serde_json::{Map, Value, json};

use super::super::text;
use super::entry::Entry;
use super::rules::rule;
use crate::model::{Error, sort_keys};
use crate::snapshot::{Row, invalid_record};

pub(super) fn message_content(mut blocks: Vec<Value>) -> Value {
    match &mut blocks[..] {
        [block] if block["type"] == "text" => block["text"].take(),
        _ => Value::Array(blocks),
    }
}

pub(super) fn known_blocks(
    entry: &Entry,
    place: &'static str,
    blocks: &[&Map<String, Value>],
) -> Result<Vec<Value>, Error> {
    blocks
        .iter()
        .filter(|block| rule(place, text(block, "type")).is_some())
        .map(|block| map_block(entry.row, block))
        .collect()
}

fn map_block(row: &Row, block: &Map<String, Value>) -> Result<Value, Error> {
    match text(block, "type") {
        Some("image" | "input_image") => {
            let media_type = text(block, "mimeType").or_else(|| {
                let url = text(block, "image_url")?.strip_prefix("data:")?;
                url.split_once([';', ',']).map(|(media_type, _)| media_type)
            });
            Ok(omitted_body("image", media_type, None))
        }
        Some("local_image") => Ok(omitted_body("image", None, text(block, "path"))),
        Some("encrypted_content") => Ok(omitted_body("encrypted_content", None, None)),
        _ => {
            let text = text(block, "text").ok_or_else(|| invalid_record(row.line))?;
            Ok(json!({"type": "text", "text": text}))
        }
    }
}

fn omitted_body(kind: &str, media_type: Option<&str>, path: Option<&str>) -> Value {
    let file_name = path.and_then(|path| path.rsplit(['/', '\\']).next());
    json!({
        "type": kind,
        "media_type": media_type,
        "file_name": file_name,
        "body_omitted": true,
    })
}

pub(super) fn mcp_output(entry: &Entry) -> Result<Value, Error> {
    let result = entry.body.get("result").and_then(Value::as_object);
    let recorded = |key: &str| result.and_then(|result| result.get(key)).cloned();
    let mut output = Map::new();
    if result.is_some() {
        let content = known_blocks(entry, "mcp_block", &entry.mcp_blocks()?)?;
        output.insert("content".to_owned(), Value::Array(content));
    }
    let fields = [
        ("error", entry.body.get("error").cloned()),
        ("isError", recorded("isError")),
        ("structuredContent", recorded("structuredContent")),
    ];
    for (key, value) in fields {
        if let Some(value) = value {
            output.insert(key.to_owned(), sort_keys(value));
        }
    }
    if output.is_empty() {
        return Ok(Value::Null);
    }
    Ok(Value::Object(output))
}

pub(super) fn image_output(entry: &Entry) -> Value {
    let has_image = entry.body.get("result").is_some_and(Value::is_string);
    let path = text(entry.body, "savedPath");
    json!({
        "failure": entry.body.get("failure").cloned().map(sort_keys),
        "result": has_image.then(|| omitted_body("image", None, path)),
        "savedPath": path,
    })
}

pub(super) fn has_answers(output: &str) -> bool {
    let output: Value = serde_json::from_str(output).unwrap_or_default();
    let answers = output.get("answers").and_then(Value::as_object);
    answers.is_some_and(|answers| !answers.is_empty())
}
