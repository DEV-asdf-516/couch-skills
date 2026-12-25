use std::path::Path;

use serde_json::{Map, Value, json};

use super::rules::{KNOWN_TYPES, is_verified_version};
use super::*;
use crate::model::Counts;
use crate::snapshot::Snapshot;
use crate::snapshot::read_source;

fn segment(name: &str) -> Snapshot {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/codex")
        .join(format!("{name}.jsonl"));
    read_source(&path, false).unwrap()
}

#[test]
fn released_images_keep_every_field_that_is_read() {
    let released = |payload: Value| {
        let mut record = Map::from_iter([("payload".to_owned(), payload)]);
        release_bodies(&mut record);
        record["payload"].take()
    };
    let blocks = |url: &str, data: &str| {
        json!([
            {"type": "input_image", "image_url": url},
            {"type": "image", "mimeType": "image/png", "data": data},
            {"type": "input_image", "image_url": "https://example.com/a,b.png"},
            {"type": "input_text", "text": "data:image/png;base64,BODY", "data": "kept"},
        ])
    };
    let full = blocks("data:image/png;base64,BODY", "BODY");
    let short = blocks("data:image/png;base64,", "");
    assert_eq!(
        released(json!({"content": full, "output": full})),
        json!({"content": short, "output": short})
    );
    assert_eq!(
        released(json!({"item": {"content": full, "result": {
            "content": full,
            "structuredContent": full,
        }}})),
        json!({"item": {"content": short, "result": {
            "content": short,
            "structuredContent": full,
        }}})
    );
    assert_eq!(
        released(json!({"item": {
            "kind": "image_gen.generation",
            "result": "BODY",
            "inputImages": ["BODY"],
        }})),
        json!({"item": {
            "kind": "image_gen.generation",
            "result": "",
            "inputImages": ["BODY"],
        }})
    );
    for untouched in [
        json!({"output": "data:image/png;base64,BODY"}),
        json!({"item": {"kind": "image_gen.generation", "result": null}}),
        json!({"item": {"kind": "web.search", "result": "BODY"}}),
    ] {
        assert_eq!(released(untouched.clone()), untouched);
    }
}

#[test]
fn a_rewound_segment_continues_its_base_before_the_cut() {
    for is_base_first in [true, false] {
        let mut snapshots = vec![segment("rewind-base"), segment("rewind-segment")];
        let mut files = vec!["codex:demo-rewind:rollout", "codex:demo-rewind:rewind-1"];
        if !is_base_first {
            snapshots.reverse();
            files.reverse();
        }
        let adapted = adapt(&snapshots, Context::default()).unwrap();
        let events: Vec<_> = adapted
            .events
            .iter()
            .map(|event| (event.event_id.as_deref().unwrap(), event.turn.unwrap()))
            .collect();
        assert_eq!(events, [("u1", 1), ("a1", 1), ("u3", 2), ("a3", 2)]);
        assert_eq!(
            adapted.events[0].source_ref.file,
            "codex:demo-rewind:rollout"
        );
        assert_eq!(
            adapted.events[2].source_ref.file,
            "codex:demo-rewind:rewind-1"
        );
        let adapted_files: Vec<_> = adapted.files.iter().map(|file| &file.file).collect();
        assert_eq!(adapted_files, files);
        assert_eq!(adapted.total_turns, 2);
        assert_eq!(adapted.session.open_turn_id.as_deref(), Some("t3"));
        let mut rewound = Counts::default();
        rewound.add("inactive_branch", 7);
        rewound.add("telemetry", 7);
        assert_eq!(adapted.exclusions, rewound);
        assert!(adapted.warnings.is_empty());
    }
}

#[test]
fn unlinked_files_of_one_id_are_ambiguous() {
    for other in ["rewind-base", "compacted"] {
        let snapshots = [segment("rewind-base"), segment(other)];
        let error = adapt(&snapshots, Context::default()).unwrap_err();
        assert_eq!((error.code, error.exit_code), ("AMBIGUOUS_SESSION", 3));
    }
}

#[test]
fn alpha_builds_come_before_their_release() {
    for verified in [
        "0.139.0",
        "0.153.4",
        "0.171.0-alpha.13.2",
        "0.174.0-alpha.17",
    ] {
        assert!(is_verified_version(verified), "{verified}");
    }
    for other in [
        "0.138.9",
        "0.139.0-alpha.1",
        "0.174.0-alpha.17.1",
        "0.174.0",
        "1.0.0",
        "0.150",
        "0.150.0-beta.1",
    ] {
        assert!(!is_verified_version(other), "{other}");
    }
}

#[test]
fn every_known_type_is_documented() {
    let document = include_str!("../../../references/providers.md");
    let section = document.split("\n## Codex\n").nth(1).unwrap();
    for (place, name, rule) in KNOWN_TYPES {
        let result = match rule {
            Some(reason) => format!("excluded: `{reason}` |"),
            None => "mapped: ".to_owned(),
        };
        let entry = format!("| {place} | `{name}` | {result}");
        assert!(section.contains(&entry), "{entry}");
    }
}
