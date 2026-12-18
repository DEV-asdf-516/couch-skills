mod support;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use couch_toss::chatgpt::{ChatGpt, is_project_chat};
use couch_toss::provider::{Chat, Delivery, Message, Mode, Provider};
use couch_toss::store::EffectOutcome;
use serde_json::{Value, json};
use support::{Workspace, stderr};

const INSIDE: &str = "COUCH_TOSS_TEST_WORKSPACE";
const PROJECT: &str = "https://chatgpt.com/g/g-p-0123456789abcdef/project";
const CHAT: &str = "https://chatgpt.com/g/g-p-0123456789abcdef-reviews/c/6b1b-c8b5";
const PAGE_TEXT: &str = "private page text";

fn isolated(test: &str) -> Option<PathBuf> {
    if let Some(path) = env::var_os(INSIDE) {
        return Some(path.into());
    }
    let workspace = Workspace::new();
    let path = workspace.path("");
    workspace.add_program(
        "claude",
        &format!(
            "cd '{}'\nprintf '%s\\0' \"$@\" > arguments\nprevious=\nfor argument in \"$@\"; do [ \"$previous\" = --add-dir ] && /bin/rm -rf staged && /bin/cp -R \"$argument\" staged; previous=$argument; done\n[ -e reply ] && /bin/cp reply \"$COUCH_TOSS_REPLIES/req-1-reply.txt\"\n[ -e slow ] && exec /bin/sleep 30\n[ -e delay ] && /bin/sleep 1\nexec /bin/cat events",
            path.display()
        ),
    );
    fs::create_dir(workspace.path("round")).unwrap();
    fs::write(workspace.path("round/req-1-changes.patch"), "patch").unwrap();
    let output = workspace
        .command(env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env(INSIDE, path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    None
}

fn result(changes: &[(&str, Value)]) -> Value {
    let mut result = json!({
        "status": "DONE",
        "failed_step": null,
        "sent": 1,
        "project_name": "Reviews",
        "account_label": "Test Pro",
        "chat_url": CHAT,
        "model_label": "GPT-6.3 Astra",
        "label_before_send": "6.3 Astra Extra High",
        "label_after_send": "6.3 Astra Extra High",
        "label_after_reply": "6.3 Astra Extra High",
        "visible_options": [],
    });
    for (name, value) in changes {
        result[name] = value.clone();
    }
    result
}

fn init() -> Value {
    json!({"type": "system", "subtype": "init", "mcp_servers": [{"name": "claude-in-chrome", "status": "connected"}]})
}

fn tool(id: &str, name: &str, input: Value) -> Value {
    json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}})
}

fn answer(id: &str, text: &str) -> Value {
    json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": id, "content": [{"type": "text", "text": text}]}]}})
}

fn events(result: Value) -> Vec<Value> {
    vec![
        init(),
        tool("t1", "mcp__claude-in-chrome__navigate", json!({})),
        answer("t1", PAGE_TEXT),
        tool("t2", "StructuredOutput", result),
        json!({"type": "result", "result": PAGE_TEXT}),
    ]
}

fn chat() -> Chat {
    Chat {
        url: CHAT.to_owned(),
        project_name: "Reviews".to_owned(),
        account_label: Some("Test Pro".to_owned()),
    }
}

fn deliver(path: &Path, events: &[Value], chat: Option<&Chat>, mode: Mode) -> Delivery {
    let lines: String = events.iter().map(|event| format!("{event}\n")).collect();
    fs::write(path.join("events"), lines).unwrap();
    run(path, chat, mode)
}

fn run(path: &Path, chat: Option<&Chat>, mode: Mode) -> Delivery {
    let provider = ChatGpt {
        project_url: PROJECT.to_owned(),
        project_name: "Reviews".to_owned(),
        wait_minutes: 60,
        time_limit: Duration::from_secs(if path.join("slow").exists() { 1 } else { 20 }),
    };
    let directory = path.join("round");
    let delivery = provider.deliver(&Message {
        request_id: "req-1",
        text: "v: 1\ntype: REVIEW_REQUEST\n",
        files: &[directory.join("req-1-changes.patch")],
        chat,
        mode,
        directory: &directory,
    });
    if let Some(problem) = &delivery.problem {
        assert!(!problem.message.contains("private"), "{problem}");
    }
    delivery
}

fn problem(delivery: &Delivery) -> &str {
    delivery.problem.as_ref().map_or("", |problem| problem.code)
}

fn arguments(path: &Path) -> Vec<String> {
    let text = fs::read_to_string(path.join("arguments")).unwrap();
    text.split_terminator('\0').map(str::to_owned).collect()
}

#[test]
fn the_session_gets_the_contract_of_the_agent_file() {
    let Some(path) = isolated("the_session_gets_the_contract_of_the_agent_file") else {
        return;
    };
    let delivery = deliver(&path, &events(result(&[])), None, Mode::Send);
    assert_eq!(delivery.sent, EffectOutcome::Done);
    assert_eq!(delivery.chat, Some(chat()));
    assert!(delivery.labels.are_verified());
    assert_eq!((problem(&delivery), &delivery.reply), ("", &None));

    let first = arguments(&path);
    let value = |name: &str| {
        let index = first.iter().position(|argument| argument == name);
        first[index.unwrap() + 1].as_str()
    };
    assert_eq!(first[0], "-p");
    assert_eq!(first[2], "--chrome");
    assert_eq!(value("--model"), "claude-haiku-5-5");
    assert_eq!(value("--effort"), "medium");
    assert_eq!(value("--agent"), "couch-toss-browser");
    assert_eq!(value("--output-format"), "stream-json");
    assert!(first.contains(&"--verbose".to_owned()));
    for name in [
        "--session-id",
        "--agents",
        "--json-schema",
        "--add-dir",
        "--allowedTools",
        "--strict-mcp-config",
    ] {
        assert!(first.contains(&name.to_owned()), "{name}");
    }
    let settings: Value = serde_json::from_str(value("--settings")).unwrap();
    assert_eq!(
        settings,
        json!({"outputStyle": "default", "disableAllHooks": true})
    );
    let unused = ["--setting-sources", "--bare", "--safe-mode"];
    assert!(
        !first
            .iter()
            .any(|argument| unused.contains(&argument.as_str()))
    );
    let directory = path.join("round");
    let uploads = Path::new(value("--add-dir"));
    assert!(
        uploads
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("ct-")
    );
    assert!(uploads.as_os_str().len() < 32, "{}", uploads.display());
    assert!(!uploads.exists());
    let schema: Value = serde_json::from_str(value("--json-schema")).unwrap();
    assert_eq!(schema["required"].as_array().unwrap().len(), 11);
    let agents: Value = serde_json::from_str(value("--agents")).unwrap();
    let agent = &agents["couch-toss-browser"];
    assert_eq!(agent["disallowedTools"], json!(["advisor"]));
    assert!(agent["prompt"].as_str().unwrap().contains("check_account"));
    let forbidden = [
        "--max-budget-usd",
        "--dangerously-skip-permissions",
        "--permission-mode",
    ];
    assert!(
        !first
            .iter()
            .any(|argument| forbidden.contains(&argument.as_str()))
    );

    let input: Value = serde_json::from_str(&first[1]).unwrap();
    let allowed: Vec<_> = value("--allowedTools").split(',').collect();
    for name in ["arm_command", "save_command"] {
        let rule = format!("Bash({})", input[name].as_str().unwrap());
        assert!(allowed.contains(&rule.as_str()), "{rule}");
    }
    assert!(
        input["save_command"]
            .as_str()
            .unwrap()
            .ends_with(" clip save req-1")
    );
    assert!(!allowed.contains(&"Bash"));
    assert_eq!(input["start_at"], "check_composer");
    assert_eq!(input["request_id"], "req-1");
    assert!(agent["prompt"].as_str().unwrap().contains("\"find_reply\""));
    assert_eq!(
        (&input["chat_url"], &input["account_label"]),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(input["model_label"], "GPT-6.3 Astra");
    assert_eq!(input["composer_label"], "6.3 Astra Extra High");
    assert_eq!(input["wait_minutes"], 60);
    let message = input["message"].as_str().unwrap();
    let draft_prefix = input["draft_prefix"].as_str().unwrap();
    assert!(message.starts_with("couch-toss req-1"));
    assert!(message.starts_with(draft_prefix));
    assert!("couch-toss run-1: follow the attached request".starts_with(draft_prefix));
    let files = input["files"].as_array().unwrap();
    let staged = |index: usize| {
        let file = Path::new(files[index].as_str().unwrap());
        assert_eq!(file.parent().unwrap(), uploads);
        fs::read_to_string(path.join("staged").join(file.file_name().unwrap())).unwrap()
    };
    assert!(files[0].as_str().unwrap().ends_with("/req-1-request.txt"));
    assert_eq!(staged(0), "v: 1\ntype: REVIEW_REQUEST\n");
    assert!(files[1].as_str().unwrap().ends_with("/req-1-changes.patch"));
    assert_eq!(staged(1), "patch");

    fs::write(path.join("reply"), "request_id: req-1").unwrap();
    let known = chat();
    let delivery = deliver(&path, &events(result(&[])), Some(&known), Mode::Collect);
    assert_eq!(delivery.reply, Some(directory.join("req-1-reply.txt")));
    let second = arguments(&path);
    let input: Value = serde_json::from_str(&second[1]).unwrap();
    assert_eq!(input["start_at"], "wait_reply");
    assert_eq!(input["files"], json!([]));
    assert_eq!(
        (&input["chat_url"], &input["account_label"]),
        (&json!(CHAT), &json!("Test Pro"))
    );
    let session = |arguments: &[String]| {
        let index = arguments
            .iter()
            .position(|argument| argument == "--session-id");
        arguments[index.unwrap() + 1].clone()
    };
    assert_ne!(session(&first), session(&second));
}

#[test]
fn every_status_maps_to_its_outcome_and_problem() {
    let Some(path) = isolated("every_status_maps_to_its_outcome_and_problem") else {
        return;
    };
    use EffectOutcome::{Done, NotDone, Unknown};
    for (status, send_sent, collect_sent, code) in [
        ("DONE", &[1][..], &[0, 1][..], ""),
        ("REPLY_TIMEOUT", &[1], &[0, 1], ""),
        ("COPY_FAILED", &[1], &[0, 1], ""),
        ("MODEL_CHANGED", &[1], &[0, 1], "MODEL_NOT_VERIFIED"),
        ("PROJECT_MISMATCH", &[0], &[0, 1], "PROJECT_MISMATCH"),
        ("LOGIN_REQUIRED", &[0, 1], &[0, 1], "BLOCKED_TRANSPORT"),
        ("HUMAN_CHECK", &[0, 1], &[0, 1], "BLOCKED_TRANSPORT"),
        ("LIMIT_NOTICE", &[0, 1], &[0, 1], "BLOCKED_TRANSPORT"),
        ("UI_CHANGED", &[0], &[], "BLOCKED_TRANSPORT"),
        ("COMPOSER_NOT_EMPTY", &[0], &[], "COMPOSER_NOT_EMPTY"),
        ("MODEL_NOT_FOUND", &[0], &[], "MODEL_NOT_FOUND"),
        ("EFFORT_NOT_FOUND", &[0], &[], "EFFORT_NOT_FOUND"),
        ("UPLOAD_FAILED", &[0], &[], "UPLOAD_FAILED"),
        ("STATE_CHANGED", &[0], &[], "STATE_CHANGED"),
        ("SEND_UNKNOWN", &[], &[], ""),
        ("FINISHED", &[], &[], ""),
    ] {
        for value in [json!(0), json!(1), json!(null)] {
            let changes = [("status", json!(status)), ("sent", value.clone())];
            let delivery = deliver(&path, &events(result(&changes)), None, Mode::Send);
            let expected = match value.as_i64() {
                Some(value) if send_sent.contains(&value) => {
                    (if value == 1 { Done } else { NotDone }, code)
                }
                _ => (Unknown, "SEND_UNKNOWN"),
            };
            assert_eq!(
                (delivery.sent, problem(&delivery)),
                expected,
                "{status} {value}"
            );
            let known = chat();
            let collected = deliver(
                &path,
                &events(result(&changes)),
                Some(&known),
                Mode::Collect,
            );
            let code = match value.as_i64() {
                Some(value) if collect_sent.contains(&value) => code,
                _ => "SEND_UNKNOWN",
            };
            assert_eq!(
                (collected.sent, problem(&collected)),
                (Unknown, code),
                "{status} {value}"
            );
        }
    }

    let menu = [
        ("status", json!("UI_CHANGED")),
        ("sent", json!(0)),
        ("failed_step", json!("open_models")),
        (
            "visible_options",
            json!(["GPT-6.2", "최신", PAGE_TEXT.repeat(9)]),
        ),
    ];
    let delivery = deliver(&path, &events(result(&menu)), None, Mode::Send);
    let message = delivery.problem.unwrap().message;
    assert_eq!(
        message,
        "UI_CHANGED at step open_models; visible: GPT-6.2 | 최신"
    );
}

#[test]
fn labels_and_identity_are_compared_literally() {
    let Some(path) = isolated("labels_and_identity_are_compared_literally") else {
        return;
    };
    let wrong = [
        json!("Medium"),
        json!("GPT-6.2"),
        json!("Latest"),
        json!(""),
        json!(null),
    ];
    for name in [
        "model_label",
        "label_before_send",
        "label_after_send",
        "label_after_reply",
    ] {
        for label in &wrong {
            let changed = result(&[(name, label.clone())]);
            let delivery = deliver(&path, &events(changed), None, Mode::Send);
            assert!(!delivery.labels.are_verified(), "{name} {label}");
        }
    }
    let known = chat();
    let other_chat = CHAT.replace("6b1b", "7c2c");
    let other_project = CHAT.replace("0123456789abcdef", "fedcba9876543210");
    for (chat, name, value) in [
        (None, "account_label", json!(null)),
        (None, "account_label", json!(" ")),
        (None, "project_name", json!("Other")),
        (None, "chat_url", json!(other_project)),
        (None, "chat_url", json!("https://chatgpt.com/c/6b1b-c8b5")),
        (Some(&known), "account_label", json!("Other Pro")),
        (Some(&known), "account_label", json!(null)),
        (Some(&known), "chat_url", json!(other_chat)),
        (Some(&known), "chat_url", json!(null)),
    ] {
        let changed = result(&[(name, value.clone())]);
        let delivery = deliver(&path, &events(changed), chat, Mode::Send);
        assert_eq!(problem(&delivery), "PROJECT_MISMATCH", "{name} {value}");
        assert_eq!(delivery.chat, None);
    }
}

#[test]
fn output_without_a_readable_result_leaves_the_send_unknown() {
    let Some(path) = isolated("output_without_a_readable_result_leaves_the_send_unknown") else {
        return;
    };
    let mut incomplete = result(&[]);
    incomplete
        .as_object_mut()
        .unwrap()
        .remove("label_after_send");
    let mut rejected = events(result(&[]));
    rejected.push(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t2", "is_error": true, "content": "invalid"}]}}));
    let without_result = events(result(&[]))[..3].to_vec();
    let extended = result(&[("reply", json!(PAGE_TEXT))]);
    for events in [
        events(incomplete),
        rejected,
        without_result,
        events(extended),
    ] {
        let delivery = deliver(&path, &events, None, Mode::Send);
        assert_eq!(
            (delivery.sent, problem(&delivery)),
            (EffectOutcome::Unknown, "SEND_UNKNOWN")
        );
    }
    fs::write(path.join("events"), format!("{PAGE_TEXT}\n")).unwrap();
    let delivery = run(&path, None, Mode::Send);
    assert_eq!(delivery.sent, EffectOutcome::Unknown);

    fs::write(path.join("slow"), "").unwrap();
    let start = Instant::now();
    let delivery = run(&path, None, Mode::Send);
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(
        (delivery.sent, problem(&delivery)),
        (EffectOutcome::Unknown, "SEND_UNKNOWN")
    );
    assert_eq!(delivery.running_process, None);
}

#[test]
fn the_wait_ends_with_the_process() {
    let Some(path) = isolated("the_wait_ends_with_the_process") else {
        return;
    };
    fs::write(path.join("delay"), "").unwrap();
    let start = Instant::now();
    let delivery = deliver(&path, &events(result(&[])), None, Mode::Send);
    assert_eq!(delivery.sent, EffectOutcome::Done);
    let elapsed = start.elapsed();
    assert!(elapsed >= Duration::from_secs(1) && elapsed < Duration::from_secs(5));
}

#[test]
fn a_missing_connection_is_a_blocked_transport_without_a_send() {
    let Some(path) = isolated("a_missing_connection_is_a_blocked_transport_without_a_send") else {
        return;
    };
    let missing = "Browser extension is not connected. Please install it.";
    let refused = vec![
        init(),
        tool("t1", "mcp__claude-in-chrome__tabs_context_mcp", json!({})),
        answer("t1", missing),
    ];
    let no_server = vec![json!({"type": "system", "subtype": "init", "mcp_servers": []})];
    let failed_server = vec![
        json!({"type": "system", "subtype": "init", "mcp_servers": [{"name": "claude-in-chrome", "status": "failed"}]}),
    ];
    for events in [&refused, &no_server, &failed_server] {
        let delivery = deliver(&path, events, None, Mode::Send);
        assert_eq!(
            (delivery.sent, problem(&delivery)),
            (EffectOutcome::NotDone, "BLOCKED_TRANSPORT")
        );
    }
    for sent in [0, 1] {
        for mode in [Mode::Send, Mode::Collect] {
            let mut claimed = refused.clone();
            let changes = [("sent", json!(sent))];
            claimed.push(tool("t2", "StructuredOutput", result(&changes)));
            let delivery = deliver(&path, &claimed, Some(&chat()), mode);
            let outcome = match mode {
                Mode::Send => EffectOutcome::NotDone,
                Mode::Collect => EffectOutcome::Unknown,
            };
            assert_eq!(
                (delivery.sent, problem(&delivery)),
                (outcome, "BLOCKED_TRANSPORT")
            );
        }
    }
    let mut lost_later = events(result(&[]))[..3].to_vec();
    lost_later.extend([
        tool("t3", "mcp__claude-in-chrome__computer", json!({})),
        answer("t3", missing),
    ]);
    let delivery = deliver(&path, &lost_later, None, Mode::Send);
    assert_eq!(
        (delivery.sent, problem(&delivery)),
        (EffectOutcome::Unknown, "BLOCKED_TRANSPORT")
    );
    lost_later.push(tool(
        "t4",
        "StructuredOutput",
        result(&[("sent", json!(1))]),
    ));
    let delivery = deliver(&path, &lost_later, Some(&chat()), Mode::Send);
    assert_eq!(
        (delivery.sent, problem(&delivery)),
        (EffectOutcome::Unknown, "BLOCKED_TRANSPORT")
    );

    fs::rename(path.join("bin/claude"), path.join("bin/other")).unwrap();
    let delivery = run(&path, None, Mode::Send);
    assert_eq!(
        (delivery.sent, problem(&delivery)),
        (EffectOutcome::NotDone, "BLOCKED_TRANSPORT")
    );
}

#[test]
fn a_chat_named_by_the_user_is_opened_without_an_account_and_kept_only_when_the_page_shows_it() {
    assert!(is_project_chat(PROJECT, CHAT));
    for other in [
        "https://chatgpt.com/c/6b1b-c8b5",
        "https://chatgpt.com/g/g-p-fedcba9876543210-reviews/c/6b1b-c8b5",
        "https://example.com/g/g-p-0123456789abcdef/c/6b1b-c8b5",
        "chatgpt.com/g/g-p-0123456789abcdef/c/6b1b-c8b5",
    ] {
        assert!(!is_project_chat(PROJECT, other), "{other}");
    }
    let Some(path) = isolated(
        "a_chat_named_by_the_user_is_opened_without_an_account_and_kept_only_when_the_page_shows_it",
    ) else {
        return;
    };
    let named = Chat {
        account_label: None,
        ..chat()
    };
    let delivery = deliver(&path, &events(result(&[])), Some(&named), Mode::Collect);
    let input: Value = serde_json::from_str(&arguments(&path)[1]).unwrap();
    assert_eq!(
        (&input["chat_url"], &input["account_label"]),
        (&json!(CHAT), &Value::Null)
    );
    assert_eq!(delivery.chat, Some(chat()));
    for url in [
        CHAT.replace("6b1b", "7c2c"),
        "https://chatgpt.com/c/6b1b-c8b5".to_owned(),
    ] {
        let changed = result(&[("chat_url", json!(url))]);
        let delivery = deliver(&path, &events(changed), Some(&named), Mode::Collect);
        assert_eq!(problem(&delivery), "PROJECT_MISMATCH", "{url}");
        assert_eq!(delivery.chat, None);
    }
}
