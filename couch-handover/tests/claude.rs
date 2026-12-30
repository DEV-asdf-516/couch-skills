use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn crate_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)
}

fn fixture(name: &str) -> PathBuf {
    crate_path("tests/fixtures/claude").join(format!("{name}.jsonl"))
}

fn run(input: &Path, extra: &[&str]) -> Output {
    let home = tempfile::tempdir().unwrap();
    Command::new(env!("CARGO_BIN_EXE_couch-handover"))
        .env_clear()
        .env("HOME", home.path())
        .env("CLAUDE_CONFIG_DIR", home.path())
        .env("CODEX_HOME", home.path())
        .current_dir(home.path())
        .args(["--provider", "claude", "--stdout", "--input"])
        .arg(input)
        .args(extra)
        .output()
        .unwrap()
}

fn export(name: &str, extra: &[&str]) -> Value {
    document(&run(&fixture(name), extra))
}

fn document(output: &Output) -> Value {
    assert!(output.status.success(), "{}", stderr(output));
    toon_format::decode_strict(std::str::from_utf8(&output.stdout).unwrap()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

fn assert_failure(output: &Output, exit_code: i32, code: &str) -> String {
    assert_eq!(output.status.code(), Some(exit_code));
    assert!(output.stdout.is_empty());
    let message = stderr(output);
    assert!(
        message.starts_with(&format!("error[{code}]: ")),
        "{message}"
    );
    assert_eq!(message.lines().count(), 1);
    message
}

fn events(document: &Value) -> &[Value] {
    document["events"].as_array().unwrap()
}

fn column(document: &Value, key: &str) -> Vec<Value> {
    events(document)
        .iter()
        .map(|event| event[key].clone())
        .collect()
}

fn excluded(document: &Value, reason: &str) -> u64 {
    let exclusions = document["statistics"]["exclusions"].as_array().unwrap();
    exclusions
        .iter()
        .find(|entry| entry["name"] == reason)
        .map_or(0, |entry| entry["count"].as_u64().unwrap())
}

fn warning_codes(document: &Value) -> Vec<&str> {
    let warnings = document["warnings"].as_array().unwrap();
    warnings
        .iter()
        .map(|warning| warning["code"].as_str().unwrap())
        .collect()
}

fn temporary_source(bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("source.jsonl");
    fs::write(&path, bytes).unwrap();
    (directory, path)
}

#[test]
fn golden_documents_match() {
    for name in ["conversation", "branch", "compacted-start"] {
        let output = run(&fixture(name), &[]);
        assert!(output.status.success(), "{}", stderr(&output));
        let actual: String = Sha256::digest(&output.stdout)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();

        let snapshot = crate_path("tests/snapshots").join(format!("claude-{name}.toon"));
        let recorded = fs::read_to_string(snapshot.with_extension("toon.sha256")).unwrap();
        let expected = recorded.split_whitespace().next().unwrap();
        assert_eq!(
            actual, expected,
            "{name}: hash of the output and recorded hash"
        );
        assert!(
            output.stdout == fs::read(&snapshot).unwrap(),
            "{name}: golden bytes"
        );
    }
}

#[test]
fn texts_are_unchanged_and_in_order() {
    let document = export("conversation", &[]);
    let image = |media_type: &str| json!({"type": "image", "media_type": media_type, "file_name": null, "body_omitted": true});
    let text = |text: &str| json!({"type": "text", "text": text});
    let expected = [
        json!("  인증 모듈을 구현해 주세요 🙂  "),
        json!("はい、始めます。\n\n```rust\nfn main() {\n\tprintln!(\"a, b: c\");\n}\n```\n"),
        json!("Redis도 적용해"),
        json!([text("see this"), image("image/png")]),
        json!("JWT 기반으로 구현할게요."),
        json!([
            text("계속해 주세요.\r\nline two\r\n"),
            image("image/jpeg"),
            {"type": "document", "media_type": "text/plain", "file_name": "plan.md", "body_omitted": true},
            text(""),
        ]),
        json!("[Request interrupted by user]"),
        json!("계속해 주세요."),
        json!("계속해 주세요."),
        json!("계속해 주세요."),
        json!("<system-reminder>typed by the user</system-reminder>"),
        json!([text("[Request interrupted by user]"), text("왜 멈췄나요?")]),
        json!("true"),
    ];
    assert_eq!(column(&document, "content"), expected);
}

#[test]
fn only_recorded_input_starts_turns() {
    let document = export("conversation", &[]);
    let turns = [1, 1, 1, 1, 1, 2, 2, 3, 3, 4, 5, 6, 6].map(|turn| json!(format!("turn-{turn}")));
    assert_eq!(column(&document, "turn_id"), turns);
    assert_eq!(document["selection"]["total_turns"], 6);

    let queued = &events(&document)[2];
    assert_eq!(queued["event_id"], "c09");
    assert_eq!(
        (&queued["role"], &queued["kind"]),
        (&json!("user"), &json!("message"))
    );
    assert_eq!(queued["parent_id"], "c08");
    assert_eq!(events(&document)[6]["kind"], "lifecycle");

    let counts = [
        ("attachment", 1),
        ("host_injected", 1),
        ("local_command", 3),
        ("meta", 1),
        ("peer_message", 1),
        ("system_reminder", 1),
        ("task_notification", 2),
        ("telemetry", 4),
        ("thinking", 1),
        ("tool_call", 2),
        ("tool_result", 2),
    ];
    for (reason, count) in counts {
        assert_eq!(excluded(&document, reason), count, "{reason}");
    }
}

#[test]
fn the_active_path_leaves_out_the_abandoned_branch() {
    let document = export("branch", &[]);
    assert_eq!(column(&document, "event_id"), ["b1", "b2", "b5", "b10"]);
    assert_eq!(excluded(&document, "inactive_branch"), 2);
    assert_eq!(excluded(&document, "tool_call"), 2);
    assert_eq!(excluded(&document, "tool_result"), 2);
}

#[test]
fn a_recorded_leaf_off_the_path_needs_a_branch() {
    let source = fixture("ambiguous-branch");
    let message = assert_failure(&run(&source, &[]), 3, "AMBIGUOUS_BRANCH");
    assert!(
        message.contains("b4") && message.contains("b10"),
        "{message}"
    );

    let abandoned = document(&run(&source, &["--branch", "b4"]));
    assert_eq!(column(&abandoned, "event_id"), ["b1", "b2", "b3", "b4"]);
    assert_eq!(abandoned["selection"]["options"]["branch"], "b4");
    assert_eq!(excluded(&abandoned, "inactive_branch"), 6);
    let edited = document(&run(&source, &["--branch", "b10"]));
    assert_eq!(column(&edited, "event_id"), ["b1", "b2", "b5", "b10"]);

    assert_failure(&run(&source, &["--branch", "b2"]), 3, "BRANCH_NOT_FOUND");
    assert_failure(
        &run(&source, &["--branch", "nothing"]),
        3,
        "BRANCH_NOT_FOUND",
    );
}

#[test]
fn a_late_attachment_is_the_parent_of_the_reply_not_a_competing_leaf() {
    let user = r#"{"type":"user","sessionId":"demo","uuid":"start","parentUuid":null,"origin":{"kind":"human"},"message":{"role":"user","content":"Hello"}}"#;
    let answer = r#"{"type":"assistant","sessionId":"demo","uuid":"end","parentUuid":"late","message":{"role":"assistant","id":"m1","content":[{"type":"text","text":"Reply"}]}}"#;
    let late = r#"{"type":"attachment","sessionId":"demo","uuid":"late","parentUuid":"start","attachment":{"type":"deferred_tools_record"}}"#;
    let prompt = r#"{"type":"last-prompt","sessionId":"demo","leafUuid":"end"}"#;
    for marker in [prompt, ""] {
        let input = format!("{user}\n{answer}\n{late}\n{marker}");
        let (_directory, source) = temporary_source(input.as_bytes());
        let output = run(&source, &[]);
        assert!(output.status.success(), "{}", stderr(&output));
        assert_eq!(column(&document(&output), "content"), ["Hello", "Reply"]);
    }

    let other = answer.replace("end", "other").replace("m1", "m2");
    let input = format!("{user}\n{answer}\n{other}\n{late}\n");
    let (_directory, source) = temporary_source(input.as_bytes());
    let error = assert_failure(&run(&source, &[]), 3, "AMBIGUOUS_BRANCH");
    for id in ["end", "other"] {
        assert!(error.contains(id), "{error}");
        assert!(run(&source, &["--branch", id]).status.success());
    }
}

#[test]
fn broken_parent_links_fail() {
    let message = assert_failure(
        &run(&fixture("missing-parent"), &[]),
        4,
        "BROKEN_PARENT_LINK",
    );
    assert!(message.contains("line 1 "), "{message}");

    let row = r#"{"type":"user","uuid":"u1","parentUuid":"u1","sessionId":"s","version":"2.1.300","origin":{"kind":"human"},"message":{"role":"user","content":"x"}}"#;
    let (_directory, cycle) = temporary_source(format!("{row}\n").as_bytes());
    assert_failure(&run(&cycle, &[]), 4, "BROKEN_PARENT_LINK");
}

#[test]
fn compaction_keeps_the_summary_only_without_the_earlier_rows() {
    let complete = export("compacted", &[]);
    assert_eq!(
        column(&complete, "event_id"),
        ["k1", "k2", "k3", "k6", "k7"]
    );
    let compaction = &events(&complete)[2];
    assert_eq!(compaction["kind"], "compaction");
    assert_eq!(
        compaction["content"],
        json!({"trigger": "auto", "summary": null})
    );
    assert_eq!(excluded(&complete, "compaction_summary"), 1);
    assert!(warning_codes(&complete).is_empty());

    for (name, following) in [("compacted-start", 3), ("compacted-gone", 1)] {
        let cut = export(name, &[]);
        assert_eq!(events(&cut).len(), following + 1);
        let compaction = &events(&cut)[0];
        assert_eq!(compaction["kind"], "compaction");
        assert_eq!(compaction["role"], "system");
        assert_eq!(
            compaction["content"],
            json!({"trigger": "auto", "summary": "Summary of the earlier work"})
        );
        assert_eq!(excluded(&cut, "compaction_summary"), 0);
        assert_eq!(warning_codes(&cut), ["HISTORY_MAY_BE_MISSING"]);
    }
}

#[test]
fn unknown_types_fail_together_unless_allowed() {
    let source = fixture("unknown");
    let message = assert_failure(&run(&source, &[]), 4, "UNKNOWN_RECORD");
    for expected in [
        "record:hologram (count 2, first line 2)",
        "attachment:mystery_box (count 1, first line 3)",
        "assistant_block:<invalid> (count 1, first line 4)",
        "result_block:video (count 1, first line 7)",
        "origin:robot (count 1, first line 9)",
    ] {
        assert!(message.contains(expected), "{message}");
    }

    let output = run(&source, &["--allow-unknown"]);
    let document = document(&output);
    assert_eq!(column(&document, "content"), ["Hello", "Visible", "Bye"]);
    assert_eq!(excluded(&document, "unknown_record"), 6);
    assert_eq!(document["statistics"]["incomplete"], true);
    assert_eq!(warning_codes(&document), ["UNKNOWN_RECORD"; 5]);
    for channel in [stderr(&output), message] {
        assert!(!channel.contains("must not appear") && !channel.contains("hidden words"));
    }
}

#[test]
fn an_unclassified_queued_notice_is_host_injected() {
    let rows = [
        r#"{"type":"user","uuid":"u1","parentUuid":null,"sessionId":"demo","timestamp":"2026-01-05T09:00:01.000Z","version":"2.1.300","cwd":"/work/demo","isSidechain":false,"origin":{"kind":"human"},"message":{"role":"user","content":"Hello"}}"#,
        r#"{"type":"attachment","uuid":"u2","parentUuid":"u1","sessionId":"demo","timestamp":"2026-01-05T09:00:02.000Z","version":"2.1.300","cwd":"/work/demo","isSidechain":false,"attachment":{"type":"queued_command","prompt":"[Browser disconnected]","commandMode":"prompt","origin":{"kind":"unclassified"},"isMeta":true}}"#,
    ];
    let (_directory, source) = temporary_source(format!("{}\n", rows.join("\n")).as_bytes());
    let output = run(&source, &[]);
    assert!(output.status.success(), "{}", stderr(&output));
    let document = document(&output);
    assert_eq!(column(&document, "content"), ["Hello"]);
    assert_eq!(excluded(&document, "host_injected"), 1);
}

#[test]
fn a_started_call_is_exported_once_from_its_tool_use() {
    let rows = [
        r#"{"type":"user","uuid":"u1","parentUuid":null,"sessionId":"demo","timestamp":"2026-01-05T09:00:01.000Z","version":"2.1.353","cwd":"/work/demo","isSidechain":false,"origin":{"kind":"human"},"message":{"role":"user","content":"Hello"}}"#,
        r#"{"type":"call-started","sessionId":"demo","timestamp":"2026-01-05T09:00:02.000Z","toolUseId":"toolu_1","name":"Bash","input":{"command":"ls"},"promptUuid":"u1","lastRowUuid":"u1"}"#,
        r#"{"type":"assistant","uuid":"u2","parentUuid":"u1","sessionId":"demo","timestamp":"2026-01-05T09:00:03.000Z","version":"2.1.353","cwd":"/work/demo","isSidechain":false,"message":{"id":"m1","role":"assistant","content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"ls"}}]}}"#,
        r#"{"type":"user","uuid":"u3","parentUuid":"u2","sessionId":"demo","timestamp":"2026-01-05T09:00:04.000Z","version":"2.1.353","cwd":"/work/demo","isSidechain":false,"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","content":"done"}]}}"#,
    ];
    let (_directory, source) = temporary_source(format!("{}\n", rows.join("\n")).as_bytes());
    let output = run(&source, &["--include-tools"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let document = document(&output);
    assert_eq!(
        column(&document, "kind"),
        ["message", "tool_call", "tool_result"]
    );
    assert_eq!(excluded(&document, "telemetry"), 1);
    assert!(
        !warning_codes(&document).contains(&"UNKNOWN_RECORD"),
        "{:?}",
        warning_codes(&document)
    );
}

#[test]
fn pdf_language_and_away_notices_keep_the_turns_on_both_sides() {
    let rows = [
        r#"{"type":"user","uuid":"u1","parentUuid":null,"sessionId":"demo","version":"2.1.358","origin":{"kind":"human"},"message":{"role":"user","content":"Hello"}}"#,
        r#"{"type":"attachment","uuid":"u2","parentUuid":"u1","sessionId":"demo","attachment":{"type":"pdf_reference","filename":"private.pdf","pageCount":40,"fileSize":1234,"displayPath":"/private.pdf"}}"#,
        r#"{"type":"attachment","uuid":"u3","parentUuid":"u2","sessionId":"demo","attachment":{"type":"language","language":"ko"}}"#,
        r#"{"type":"system","uuid":"u4","parentUuid":"u3","sessionId":"demo","subtype":"away_summary","content":"private recap"}"#,
        r#"{"type":"user","uuid":"u5","parentUuid":"u4","sessionId":"demo","origin":{"kind":"human"},"message":{"role":"user","content":"Bye"}}"#,
    ];
    let (_directory, source) = temporary_source(format!("{}\n", rows.join("\n")).as_bytes());
    let output = run(&source, &[]);
    assert!(output.status.success(), "{}", stderr(&output));
    let document = document(&output);
    assert_eq!(column(&document, "content"), ["Hello", "Bye"]);
    assert_eq!(excluded(&document, "attachment"), 2);
    assert_eq!(excluded(&document, "telemetry"), 1);
    assert!(!document.to_string().contains("private"));
    assert!(warning_codes(&document).is_empty());
}

#[test]
fn host_notices_are_excluded_and_the_messages_around_them_stay() {
    let rows = [
        r#"{"type":"user","uuid":"u1","parentUuid":null,"sessionId":"demo","timestamp":"2026-01-05T09:00:01.000Z","version":"2.1.347","cwd":"/work/demo","isSidechain":false,"origin":{"kind":"human"},"message":{"role":"user","content":"Hello"}}"#,
        r#"{"type":"attachment","uuid":"u2","parentUuid":"u1","sessionId":"demo","timestamp":"2026-01-05T09:00:02.000Z","version":"2.1.347","cwd":"/work/demo","isSidechain":false,"attachment":{"type":"task_reminder","content":[],"itemCount":0}}"#,
        r#"{"type":"attachment","uuid":"u3","parentUuid":"u2","sessionId":"demo","timestamp":"2026-01-05T09:00:03.000Z","version":"2.1.347","cwd":"/work/demo","isSidechain":false,"attachment":{"type":"blocked_prompts_withdrawn","prompts":["u1"],"rest":[],"standIn":"Stand-in"}}"#,
        r#"{"type":"attachment","uuid":"u4","parentUuid":"u3","sessionId":"demo","timestamp":"2026-01-05T09:00:04.000Z","version":"2.1.347","cwd":"/work/demo","isSidechain":false,"attachment":{"type":"budget_usd","used":0,"total":1,"remaining":1}}"#,
        r#"{"type":"attachment","uuid":"u5","parentUuid":"u4","sessionId":"demo","timestamp":"2026-01-05T09:00:05.000Z","version":"2.1.347","cwd":"/work/demo","isSidechain":false,"attachment":{"type":"nested_memory","path":"/work/demo/CLAUDE.md","content":{"path":"/work/demo/CLAUDE.md","type":"Project","content":"Rules"},"displayPath":"CLAUDE.md"}}"#,
        r#"{"type":"attachment","uuid":"u6","parentUuid":"u5","sessionId":"demo","timestamp":"2026-01-05T09:00:06.000Z","version":"2.1.347","cwd":"/work/demo","isSidechain":false,"attachment":{"type":"dynamic_skill","skillDir":"/work/demo/.claude/skills","skillNames":["demo"],"displayPath":".claude/skills"}}"#,
        r#"{"type":"attachment","uuid":"u7","parentUuid":"u6","sessionId":"demo","timestamp":"2026-01-05T09:00:07.000Z","version":"2.1.347","cwd":"/work/demo","isSidechain":false,"attachment":{"type":"hook_cancelled","hookName":"Stop","toolUseID":"toolu_1","hookEvent":"Stop"}}"#,
        r#"{"type":"attachment","uuid":"u8","parentUuid":"u7","sessionId":"demo","timestamp":"2026-01-05T09:00:08.000Z","version":"2.1.347","cwd":"/work/demo","isSidechain":false,"attachment":{"type":"auto_mode_rules","text":"Rules"}}"#,
        r#"{"type":"system","subtype":"model_refusal_fallback","uuid":"u9","parentUuid":"u8","sessionId":"demo","timestamp":"2026-01-05T09:00:09.000Z","version":"2.1.347","cwd":"/work/demo","isSidechain":false,"content":"Switched"}"#,
        r#"{"type":"user","uuid":"u10","parentUuid":"u9","sessionId":"demo","timestamp":"2026-01-05T09:00:09.000Z","version":"2.1.347","cwd":"/work/demo","isSidechain":false,"origin":{"kind":"human"},"message":{"role":"user","content":"Bye"}}"#,
    ];
    let (_directory, source) = temporary_source(format!("{}\n", rows.join("\n")).as_bytes());
    let output = run(&source, &[]);
    assert!(output.status.success(), "{}", stderr(&output));
    let document = document(&output);
    assert_eq!(column(&document, "content"), ["Hello", "Bye"]);
    assert_eq!(excluded(&document, "attachment"), 7);
    assert_eq!(excluded(&document, "telemetry"), 1);
    assert!(!warning_codes(&document).contains(&"UNKNOWN_RECORD"));
}

#[test]
fn a_subagent_prompt_after_a_queued_notice_starts_no_turn() {
    let rows = [
        r#"{"type":"attachment","uuid":"u1","parentUuid":null,"sessionId":"demo","timestamp":"2026-01-05T09:00:01.000Z","version":"2.1.353","cwd":"/work/demo","isSidechain":true,"agentId":"agent-demo","attachment":{"type":"queued_command","prompt":"Notice","isMeta":true,"origin":{"kind":"unclassified"}}}"#,
        r#"{"type":"user","uuid":"u2","parentUuid":"u1","sessionId":"demo","timestamp":"2026-01-05T09:00:02.000Z","version":"2.1.353","cwd":"/work/demo","isSidechain":true,"agentId":"agent-demo","brief":"asked","message":{"role":"user","content":"Look up the file"}}"#,
        r#"{"type":"assistant","uuid":"u3","parentUuid":"u2","sessionId":"demo","timestamp":"2026-01-05T09:00:03.000Z","version":"2.1.353","cwd":"/work/demo","isSidechain":true,"agentId":"agent-demo","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"Found it"}]}}"#,
    ];
    let (_directory, source) = temporary_source(format!("{}\n", rows.join("\n")).as_bytes());
    let output = run(&source, &[]);
    assert!(output.status.success(), "{}", stderr(&output));
    let document = document(&output);
    assert_eq!(
        column(&document, "content"),
        ["Look up the file", "Found it"]
    );
    assert_eq!(excluded(&document, "host_injected"), 1);

    for prompt in [
        r#"{"type":"user","uuid":"u2","parentUuid":"u1","sessionId":"demo","timestamp":"2026-01-05T09:00:02.000Z","version":"2.1.353","cwd":"/work/demo","isSidechain":true,"agentId":"agent-demo","message":{"role":"user","content":"Look up the file"}}"#,
        r#"{"type":"user","uuid":"u2","parentUuid":"u1","sessionId":"demo","timestamp":"2026-01-05T09:00:02.000Z","version":"2.1.353","cwd":"/work/demo","isSidechain":false,"agentId":"agent-demo","brief":"asked","message":{"role":"user","content":"Look up the file"}}"#,
    ] {
        let rows = [rows[0], prompt, rows[2]];
        let (_directory, source) = temporary_source(format!("{}\n", rows.join("\n")).as_bytes());
        let message = assert_failure(&run(&source, &[]), 4, "UNKNOWN_RECORD");
        assert!(message.contains("origin:missing"), "{message}");
    }
}

#[test]
fn a_queued_task_notice_without_an_origin_is_excluded() {
    let rows = [
        r#"{"type":"user","uuid":"u1","parentUuid":null,"sessionId":"demo","timestamp":"2026-01-05T09:00:01.000Z","version":"2.1.353","cwd":"/work/demo","isSidechain":false,"origin":{"kind":"human"},"message":{"role":"user","content":"Hello"}}"#,
        r#"{"type":"attachment","uuid":"u2","parentUuid":"u1","sessionId":"demo","timestamp":"2026-01-05T09:00:02.000Z","version":"2.1.353","cwd":"/work/demo","isSidechain":false,"attachment":{"type":"queued_command","prompt":"Stopped","commandMode":"task-notification","rowSource":"harness"}}"#,
    ];
    let (_directory, source) = temporary_source(format!("{}\n", rows.join("\n")).as_bytes());
    let output = run(&source, &[]);
    assert!(output.status.success(), "{}", stderr(&output));
    let document = document(&output);
    assert_eq!(column(&document, "content"), ["Hello"]);
    assert_eq!(excluded(&document, "task_notification"), 1);

    let rows = [
        rows[0],
        r#"{"type":"attachment","uuid":"u2","parentUuid":"u1","sessionId":"demo","timestamp":"2026-01-05T09:00:02.000Z","version":"2.1.353","cwd":"/work/demo","isSidechain":false,"attachment":{"type":"queued_command","prompt":"Stopped","commandMode":"other","rowSource":"harness"}}"#,
    ];
    let (_directory, source) = temporary_source(format!("{}\n", rows.join("\n")).as_bytes());
    let message = assert_failure(&run(&source, &[]), 4, "UNKNOWN_RECORD");
    assert!(message.contains("origin:missing"), "{message}");
}

#[test]
fn records_of_claude_code_2_1_346_are_mapped() {
    let rows = [
        r#"{"type":"agent-setting","agentSetting":"reviewer","sessionId":"demo"}"#,
        r#"{"type":"user","uuid":"u1","parentUuid":null,"sessionId":"demo","timestamp":"2026-01-05T09:00:01.000Z","version":"2.1.346","cwd":"/work/demo","isSidechain":false,"origin":{"kind":"human"},"message":{"role":"user","content":"Hello"}}"#,
        r#"{"type":"attachment","uuid":"u2","parentUuid":"u1","sessionId":"demo","timestamp":"2026-01-05T09:00:02.000Z","version":"2.1.346","cwd":"/work/demo","isSidechain":false,"attachment":{"type":"queued_command","prompt":"Typed while busy","commandMode":"prompt","hostsOwnTurn":true,"rowSource":"local"}}"#,
        r#"{"type":"system","subtype":"subagent_file_changes","uuid":"u3","parentUuid":"u2","sessionId":"demo","timestamp":"2026-01-05T09:00:03.000Z","version":"2.1.346","cwd":"/work/demo","isSidechain":false,"isMeta":true,"bashEditDiff":{"files":[]}}"#,
        r#"{"type":"user","uuid":"u4","parentUuid":"u3","sessionId":"demo","timestamp":"2026-01-05T09:00:04.000Z","version":"2.1.346","cwd":"/work/demo","isSidechain":false,"isMeta":true,"origin":{"kind":"auto-continuation"},"turnOrigin":"auto_continuation","message":{"role":"user","content":"Continue"}}"#,
    ];
    let (_directory, source) = temporary_source(format!("{}\n", rows.join("\n")).as_bytes());
    let output = run(&source, &[]);
    assert!(output.status.success(), "{}", stderr(&output));
    let document = document(&output);
    assert_eq!(column(&document, "content"), ["Hello", "Typed while busy"]);
    assert_eq!(excluded(&document, "telemetry"), 2);
    assert_eq!(excluded(&document, "host_injected"), 1);
    assert!(
        warning_codes(&document).is_empty(),
        "{:?}",
        warning_codes(&document)
    );
}

#[test]
fn an_incomplete_last_line_is_dropped_only_on_request() {
    let mut bytes = fs::read(fixture("compacted")).unwrap();
    let complete = document(&run(&fixture("compacted"), &[]));
    bytes.extend_from_slice(b"{\"type\":\"user\",\"mess");
    let (_directory, path) = temporary_source(&bytes);

    let message = assert_failure(&run(&path, &[]), 4, "PARTIAL_LAST_LINE");
    assert!(message.contains("line 8 "), "{message}");

    let partial = document(&run(&path, &["--allow-partial"]));
    assert_eq!(partial["events"], complete["events"]);
    let source = &partial["sources"][0];
    assert_eq!(
        (&source["dropped_bytes"], &source["dropped_line"]),
        (&json!(20), &json!(8))
    );
    assert_eq!(source["bytes_read"], bytes.len());
    assert_eq!(partial["statistics"]["incomplete"], true);
    assert_eq!(warning_codes(&partial), ["PARTIAL_LAST_LINE"]);

    let (_directory, broken) =
        temporary_source(b"{\"type\":\"mode\"}\n{\"secret\n{\"type\":\"mode\"}\n");
    let message = assert_failure(&run(&broken, &["--allow-partial"]), 4, "INVALID_RECORD");
    assert!(
        message.contains("line 2 ") && !message.contains("secret"),
        "{message}"
    );
    let (_directory, empty) = temporary_source(b"");
    assert_failure(&run(&empty, &["--allow-partial"]), 4, "EMPTY_SOURCE");
}

#[test]
fn rows_that_repeat_a_uuid_must_be_equal() {
    let original = fs::read_to_string(fixture("compacted")).unwrap();
    let first = original.lines().next().unwrap();

    let (_directory, copied) = temporary_source(format!("{original}{first}\n").as_bytes());
    let document = document(&run(&copied, &[]));
    assert_eq!(document["statistics"]["duplicate_records"], 1);
    assert_eq!(events(&document).len(), 5);

    let changed = first.replace("Before", "Different");
    let (_directory, conflicting) = temporary_source(format!("{original}{changed}\n").as_bytes());
    assert_failure(&run(&conflicting, &[]), 4, "DUPLICATE_CONFLICT");
}

#[test]
fn rows_that_repeat_a_uuid_are_compared_by_their_image_data() {
    let row = |session: &str, data: &str| {
        format!(
            r#"{{"type":"user","uuid":"u1","parentUuid":null,{session}"version":"2.1.300","origin":{{"kind":"human"}},"message":{{"role":"user","content":[{{"type":"image","source":{{"type":"base64","media_type":"image/png","data":"{data}"}}}}]}}}}"#
        )
    };
    let first = row(r#""sessionId":"s","#, "QUJD");

    let equal = format!("{first}\n{}\n", row("", "QUJD"));
    let (_directory, path) = temporary_source(equal.as_bytes());
    let document = document(&run(&path, &[]));
    assert_eq!(document["statistics"]["duplicate_records"], 1);
    assert_eq!(events(&document).len(), 1);

    let different = format!("{first}\n{}\n", row("", "QUJE"));
    let (_directory, path) = temporary_source(different.as_bytes());
    assert_failure(&run(&path, &[]), 4, "DUPLICATE_CONFLICT");
}

#[test]
fn json_holds_the_same_document_and_no_source_path() {
    let source = fixture("conversation");
    let output = run(&source, &["--format", "json"]);
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    let toon = run(&source, &[]);
    assert_eq!(json.to_string(), document(&toon).to_string());
    let text = String::from_utf8(toon.stdout).unwrap();
    assert!(!text.contains(env!("CARGO_MANIFEST_DIR")) && !text.contains("/work/demo"));
}

#[test]
fn versions_outside_the_observed_range_are_unverified() {
    let known = export("compacted", &[]);
    assert_eq!(known["sources"][0]["support_status"], "verified");

    let newer = fs::read_to_string(fixture("compacted"))
        .unwrap()
        .replace("2.1.300", "3.0.0");
    let (_directory, path) = temporary_source(newer.as_bytes());
    let document = document(&run(&path, &[]));
    assert_eq!(document["sources"][0]["support_status"], "unverified");
    assert_eq!(
        document["sources"][0]["provider_versions"],
        json!(["3.0.0"])
    );
    assert_eq!(warning_codes(&document), ["UNVERIFIED_VERSION"]);
}
