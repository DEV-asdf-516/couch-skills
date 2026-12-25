use std::path::Path;

use serde_json::{Map, Value, json};

use super::super::Adapted;
use super::rules::KNOWN_TYPES;
use super::*;
use crate::model::EventKind;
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
        let image = json!({"type": "image", "source": {"media_type": "image/png", "data": data}});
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
    let document = include_str!("../../../references/providers.md");
    for (place, name, rule) in KNOWN_TYPES {
        let result = match rule {
            Some(reason) => format!("excluded: `{reason}` |"),
            None => "mapped: ".to_owned(),
        };
        let entry = format!("| {place} | `{name}` | {result}");
        assert!(document.contains(&entry), "{entry}");
    }
}
