use serde_json::Value;

use super::*;
use crate::model::Event;
use crate::model::{EventKind, SourceRef};

fn event(turn: Option<u64>, call_id: Option<&str>) -> Event {
    Event {
        seq: 0,
        session_id: None,
        source_host: None,
        source_ref: SourceRef {
            file: String::new(),
            line: 1,
            block: None,
        },
        event_id: None,
        turn_id: None,
        timestamp: None,
        role: None,
        kind: EventKind::Message,
        parent_id: None,
        call_id: call_id.map(str::to_owned),
        content: Value::Null,
        turn,
        holds_user_answer: false,
        loses_precision: false,
    }
}

#[test]
fn linked_events_of_one_turn_are_a_group() {
    use Boundary::{Event as E, ToolGroup as G, Turn as T};

    let cases = [
        (None, None, T),
        (None, None, G),
        (Some(1), None, T),
        (Some(1), Some("a"), G),
        (Some(1), Some("b"), E),
        (Some(1), Some("a"), E),
        (Some(1), None, E),
        (Some(1), Some("b"), E),
        (Some(1), Some("open"), G),
        (Some(1), None, G),
        (Some(1), Some("c"), G),
        (Some(2), None, T),
        (Some(2), None, G),
        (Some(2), Some("c"), G),
    ];
    let events: Vec<Event> = cases
        .iter()
        .map(|(turn, id, _)| event(*turn, *id))
        .collect();
    let expected: Vec<Boundary> = cases.iter().map(|(_, _, boundary)| *boundary).collect();
    assert_eq!(boundaries(&events), expected);
    assert!(boundaries(&[]).is_empty());
}

#[test]
fn only_written_names_are_output_names() {
    for name in [
        "manifest.json",
        "part-0001.toon",
        "part-12345.json",
        "part-0002.txt",
    ] {
        assert!(is_output_name(name), "{name}");
    }
    for name in [
        "notes.txt",
        "part-1.toon",
        "part-0001.md",
        "part-0001",
        "part-00a1.txt",
        "part-0001.toon.json",
        "Manifest.json",
    ] {
        assert!(!is_output_name(name), "{name}");
    }
}
