mod support;

#[path = "fixtures/sessions/guarded.rs"]
mod guarded;

use std::fs;
use std::time::{Duration, Instant};

use couch_handover::snapshot::{Row, read_source};
use couch_toss::entry::classify;
use couch_toss::protocol::RotationReason;
use couch_toss::store::Entry;
use guarded::Guarded;
use serde_json::{Value, json};
use support::stderr;

#[test]
fn the_rows_before_the_current_turn_decide_the_class() {
    for (name, expected) in [
        ("startup", Entry::Empty),
        ("client_commands", Entry::Empty),
        ("skill_without_reply", Entry::Existing),
        ("earlier_work", Entry::Existing),
        ("compacted", Entry::Existing),
        ("unknown_message", Entry::Unknown),
        ("no_invocation", Entry::Unknown),
    ] {
        let rows = read_source(&Guarded::fixture(name), false).unwrap().rows;
        assert_eq!(classify(&rows), expected, "{name}");
    }
    assert!(read_source(&Guarded::fixture("damaged"), true).is_err());
}

#[test]
fn bookkeeping_rows_do_not_change_the_class() {
    let path = Guarded::fixture("bookkeeping");
    let rows = || read_source(&path, false).unwrap().rows;
    assert_eq!(classify(&rows()), Entry::Existing);

    let mut without_work = rows();
    without_work.retain(|row| {
        let id = row.value.get("uuid").and_then(Value::as_str);
        id.is_none_or(|id| !id.starts_with('w'))
    });
    assert!(without_work.len() < rows().len());
    assert_eq!(classify(&without_work), Entry::Empty);

    for mut rows in [rows(), without_work] {
        let row = rows
            .iter_mut()
            .find(|row| row.value.contains_key("message") && !row.value.contains_key("uuid"))
            .unwrap();
        row.value.insert("type".to_owned(), json!("new-message"));
        row.value.insert("uuid".to_owned(), json!("u1"));
        assert_eq!(classify(&rows), Entry::Unknown);
    }
}

#[test]
fn a_turn_after_a_notification_belongs_to_the_latest_human_row() {
    let directory = tempfile::tempdir().unwrap();
    let notified = |name: &str| {
        let text = fs::read_to_string(Guarded::fixture(name)).unwrap();
        let notification = json!({
            "type": "user", "uuid": "n1", "parentUuid": "z3", "sessionId": "a",
            "isSidechain": false, "origin": {"kind": "task-notification"},
            "message": {"role": "user", "content": "<task-notification>done</task-notification>"},
        });
        let call = text.lines().last().unwrap().replace("\"z3\"", "\"z4\"");
        let path = directory.path().join("transcript.jsonl");
        fs::write(&path, format!("{text}{notification}\n{call}\n")).unwrap();
        read_source(&path, false).unwrap().rows
    };
    assert_eq!(classify(&notified("startup")), Entry::Empty);
    assert_eq!(classify(&notified("earlier_work")), Entry::Existing);

    let mut other_request = notified("startup");
    let mut without_human = notified("startup");
    let is_command = |row: &Row| row.value.get("uuid") == Some(&json!("z1"));
    for text in [
        "고쳐 주세요",
        "<command-name>/couch-review</command-name>",
        "/couch-toss 를 설명해 줘",
    ] {
        let row = other_request.iter_mut().find(|row| is_command(row));
        row.unwrap().value["message"]["content"] = json!(text);
        assert_eq!(classify(&other_request), Entry::Existing, "{text}");
    }
    without_human.retain(|row| !is_command(row));
    assert_eq!(classify(&without_human), Entry::Unknown);
}

#[test]
fn an_empty_session_starts_and_git_changes_do_not_matter() {
    for name in ["startup", "client_commands"] {
        let guarded = Guarded::new();
        fs::write(guarded.workspace.repository().join("code.txt"), "new\n").unwrap();
        guarded.use_fixture(name, "a");
        let output = guarded.run("a", &[]);
        let action = String::from_utf8(output.stdout.clone()).unwrap();
        assert!(
            action.contains("DEFINE_SCOPE"),
            "{action}{}",
            stderr(&output)
        );
        assert_eq!(guarded.record().entry, Some(Entry::Empty));

        guarded.use_fixture("earlier_work", "a");
        let output = guarded.run("a", &[]);
        assert!(
            String::from_utf8(output.stdout)
                .unwrap()
                .contains("DEFINE_SCOPE")
        );
        assert_eq!(guarded.record().entry, Some(Entry::Empty));
    }
}

#[test]
fn a_session_with_work_requests_one_rotation_before_the_scope() {
    let guarded = Guarded::new();
    guarded.use_fixture("earlier_work", "a");
    guarded.run("a", &[]);
    assert_eq!(guarded.record().entry, Some(Entry::Existing));
    assert_eq!(guarded.stop_code(), "ROTATION_BLOCKED");
    let first = guarded.workflow().pending_rotation().unwrap().unwrap();
    assert_eq!(first.reason, RotationReason::EntryContext);
    assert_eq!(first.source_session, "a");
    guarded.run("a", &[]);
    let second = guarded.workflow().pending_rotation().unwrap().unwrap();
    assert_eq!(second, first);
}

#[test]
fn an_unreadable_command_boundary_blocks_the_run() {
    for name in ["damaged", "no_invocation", "unknown_message"] {
        let guarded = Guarded::new();
        guarded.use_fixture(name, "a");
        let output = guarded.run("a", &[]);
        let report = String::from_utf8(output.stdout).unwrap();
        assert!(report.contains("BLOCKED_CONTEXT_GUARD"), "{name}: {report}");
        assert_eq!(guarded.stop_code(), "BLOCKED_CONTEXT_GUARD");
        assert_eq!(guarded.record().entry, Some(Entry::Unknown));
        assert!(guarded.workflow().pending_rotation().unwrap().is_none());
    }
}

#[test]
fn a_stored_unknown_entry_is_not_classified_again() {
    let guarded = Guarded::new();
    guarded.use_fixture("damaged", "a");
    guarded.run("a", &[]);
    assert_eq!(guarded.record().entry, Some(Entry::Unknown));
    guarded.use_fixture("earlier_work", "a");
    guarded.run("a", &[]);
    assert_eq!(guarded.record().entry, Some(Entry::Unknown));
    assert_eq!(guarded.stop_code(), "BLOCKED_CONTEXT_GUARD");
    assert!(guarded.workflow().pending_rotation().unwrap().is_none());
}

#[test]
fn the_current_call_is_searched_for_five_seconds() {
    let guarded = Guarded::new();
    guarded.use_fixture("startup", "b");
    let started = Instant::now();
    guarded.run("a", &[]);
    assert!(started.elapsed() >= Duration::from_secs(5));
    assert_eq!(guarded.stop_code(), "BLOCKED_CONTEXT_GUARD");
}

#[test]
fn a_successor_is_not_classified() {
    let guarded = Guarded::new();
    guarded.use_fixture("damaged", "a");
    guarded.run("a", &[]);
    guarded.change_owner("b", 2);
    guarded.use_fixture("earlier_work", "b");
    let output = guarded.run("b", &[]);
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("DEFINE_SCOPE")
    );
    assert_eq!(guarded.record().entry, Some(Entry::Unknown));
    assert!(guarded.workflow().pending_rotation().unwrap().is_none());
}
