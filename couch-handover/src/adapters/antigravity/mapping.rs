use serde_json::{Map, Value, json};

use super::super::{identifier, text};
use super::records::{RULES, call_id, classify, elements, step_index};
use crate::model::{Counts, Error, Event, EventKind, SourceRef, sort_keys};
use crate::snapshot::{Row, invalid_record};

pub(super) struct Mapper<'a> {
    pub(super) recorded_id: Option<&'a str>,
    pub(super) source_host: Option<&'static str>,
    pub(super) file: &'a str,
    pub(super) events: Vec<Event>,
    pub(super) exclusions: Counts,
    pub(super) turns: u64,
}

pub(super) struct Draft {
    role: &'static str,
    kind: EventKind,
    position: Option<usize>,
    call_id: Option<String>,
    content: Value,
    loses_precision: bool,
}

impl Draft {
    pub(super) fn new(role: &'static str, kind: EventKind, content: Value) -> Self {
        Self {
            role,
            kind,
            position: None,
            call_id: None,
            content,
            loses_precision: false,
        }
    }
}

impl Mapper<'_> {
    pub(super) fn active_rows<'r>(&mut self, rows: &'r [Row]) -> Result<Vec<&'r Row>, Error> {
        let mut active: Vec<(u64, &Row)> = Vec::with_capacity(rows.len());
        for row in rows {
            let has_step = row.value.contains_key("step_index");
            if !has_step && classify(row).is_err() {
                let last_step = active.last().map_or(0, |(step, _)| *step);
                active.push((last_step, row));
                continue;
            }
            let step = step_index(row)?;
            while let Some((_, rewound)) = active.pop_if(|(earlier, _)| *earlier >= step) {
                if classify(rewound).is_ok() {
                    self.exclude("inactive_branch");
                }
            }
            active.push((step, row));
        }
        Ok(active.into_iter().map(|(_, row)| row).collect())
    }

    pub(super) fn map_input(&mut self, row: &Row) -> Result<(), Error> {
        self.turns += 1;
        let mut request = "";
        for element in elements(row)? {
            match RULES.get(&("element", element.name)) {
                None => {}
                Some(Some(reason)) => self.exclude(reason),
                Some(None) => {
                    let body = element.body;
                    let body = body.strip_prefix('\n').unwrap_or(body);
                    request = body.strip_suffix('\n').unwrap_or(body);
                }
            }
        }

        let media = row.value.get("media").and_then(Value::as_array);
        let attachments: Vec<Value> = media.into_iter().flatten().map(omitted_media).collect();
        let content = if attachments.is_empty() {
            json!(request)
        } else {
            let mut blocks = vec![json!({"type": "text", "text": request})];
            blocks.extend(attachments);
            Value::Array(blocks)
        };
        self.push(row, Draft::new("user", EventKind::Message, content))
    }

    pub(super) fn map_response(
        &mut self,
        row: &Row,
        calls: &[&Map<String, Value>],
        is_linked: bool,
    ) -> Result<(), Error> {
        if row.value.get("thinking").is_some_and(Value::is_string) {
            self.exclude("thinking");
        }
        if let Some(content) = text(&row.value, "content") {
            let draft = Draft::new("assistant", EventKind::Message, json!(content));
            self.push(row, draft)?;
        }
        for (position, call) in calls.iter().enumerate() {
            let name = text(call, "name").ok_or_else(|| invalid_record(row.line))?;
            let input = call.get("args").cloned().unwrap_or_default();
            let content = json!({"name": name, "input": sort_keys(input)});
            let call_id = call_id(row, position)?;
            let draft = Draft {
                position: Some(position),
                call_id: is_linked.then_some(call_id),
                loses_precision: row.loses_precision(&format!("/tool_calls/{position}/args")),
                ..Draft::new("assistant", EventKind::ToolCall, content)
            };
            self.push(row, draft)?;
        }
        Ok(())
    }

    pub(super) fn map_result(&mut self, row: &Row, call_id: Option<String>) -> Result<(), Error> {
        let status = match text(&row.value, "status") {
            Some("DONE") => "ok",
            Some("ERROR") => "error",
            _ => "running",
        };
        let content = text(&row.value, "content");
        let error = text(&row.value, "error");
        let output = match (content, error) {
            (Some(content), Some(error)) if !content.contains(error) => json!([
                {"type": "text", "text": content},
                {"type": "text", "text": error},
            ]),
            _ => json!(content.or(error)),
        };
        let draft = Draft {
            call_id,
            ..Draft::new(
                "tool",
                EventKind::ToolResult,
                json!({"status": status, "output": output}),
            )
        };
        self.push(row, draft)
    }

    pub(super) fn push(&mut self, row: &Row, draft: Draft) -> Result<(), Error> {
        let event_id = match draft.position {
            Some(position) => call_id(row, position)?,
            None => format!("step-{}", step_index(row)?),
        };
        self.events.push(Event {
            seq: 0,
            session_id: self.recorded_id.map(str::to_owned),
            source_host: self.source_host,
            source_ref: SourceRef {
                file: self.file.to_owned(),
                line: row.line,
                block: draft.position.map(|position| position as u64),
            },
            event_id: Some(event_id),
            turn_id: (self.turns > 0).then(|| format!("turn-{}", self.turns)),
            timestamp: identifier(row, "created_at")?.map(str::to_owned),
            role: Some(draft.role.to_owned()),
            kind: draft.kind,
            parent_id: None,
            call_id: draft.call_id,
            content: draft.content,
            turn: (self.turns > 0).then_some(self.turns),
            holds_user_answer: false,
            loses_precision: draft.loses_precision,
        });
        Ok(())
    }

    pub(super) fn exclude(&mut self, reason: &str) {
        self.exclusions.add(reason, 1);
    }
}

fn omitted_media(media: &Value) -> Value {
    let field = |key: &str| media.get(key).and_then(Value::as_str);
    let media_type = field("mime_type");
    let is_image = media_type.is_some_and(|media_type| media_type.starts_with("image/"));
    json!({
        "type": if is_image { "image" } else { "document" },
        "media_type": media_type,
        "file_name": field("uri").and_then(|uri| uri.rsplit(['/', '\\']).next()),
        "body_omitted": true,
    })
}
