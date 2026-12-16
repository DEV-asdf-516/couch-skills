mod support;

use std::fs;
use std::path::PathBuf;

use clap::Parser;
use couch_handover::cli::Options;
use couch_handover::redact::Redactor;
use couch_handover::tokens::Tokenizer;
use couch_handover::{Content, export};
use couch_toss::config::{Config, Limits, Rotation as RotationConfig};
use couch_toss::continuation::{Handover, continuation_path, prepare, verify};
use couch_toss::protocol::{Continuation, Message, RotationReason};
use couch_toss::run::Action;
use couch_toss::session::prompt;
use couch_toss::snapshot::{Scope, scope_file};
use couch_toss::store::{
    ROTATIONS_FILE, Rotation, RotationRequest, Rotations, Run, SessionRecord, Store, Workflow,
};
use serde_json::{Value, json};
use support::{Workspace, stderr};

const BUDGET: usize = 16_000;
const ANSWER: &str = "긴 답변은 새 세션에 넣지 않는다";

struct Fixture {
    workspace: Workspace,
    store: Store,
    workflow: Workflow,
    run: Run,
    rotation: Rotation,
    source: SessionRecord,
    config: Config,
}

impl Fixture {
    fn new(messages: &[String]) -> Self {
        let workspace = Workspace::new();
        let store = Store::open(&workspace.repository()).unwrap();
        let workflow = store.find_or_create("a").unwrap();
        let run = store.admit(&workflow, "chatgpt", 1).unwrap().run.value;
        let transcript = workspace.path("transcript.jsonl");
        fs::write(&transcript, transcript_of(messages)).unwrap();
        let mut rotation = Rotation {
            rotation_id: "rot-1".to_owned(),
            run_id: run.run_id.clone(),
            request: RotationRequest {
                run_id: run.run_id.clone(),
                reason: RotationReason::EntryContext,
                source_session: "a".to_owned(),
                tokens: Some(90_000),
                overshoot_tokens: None,
                requested_at: 1,
            },
            source_generation: 1,
            model: "claude-opus-5-5".to_owned(),
            starts: 0,
            successor: None,
            code_state: Some("tree".to_owned()),
            manifest_sha256: None,
            tokens_after: None,
            states: Vec::new(),
        };
        rotation.successor = Some("b".to_owned());
        let source = SessionRecord {
            session: "a".to_owned(),
            transcript: transcript.to_string_lossy().into_owned(),
            permission_mode: "acceptEdits".to_owned(),
            effort: None,
            generation: Some(1),
            call: None,
            stopped: None,
        };
        let config = Config {
            version: 1,
            project_url: "https://chatgpt.com/g/g-p-1/project".to_owned(),
            project_name: "Reviews".to_owned(),
            model: "GPT-6.3 Astra".to_owned(),
            effort: "Extra High".to_owned(),
            transport: "browser".to_owned(),
            limits: Limits::default(),
            rotation: RotationConfig::default(),
        };
        Self {
            workspace,
            store,
            workflow,
            run,
            rotation,
            source,
            config,
        }
    }

    fn action(&self) -> Action {
        Action::DefineScope {
            run: self.run.run_id.clone(),
        }
    }

    fn prompt(&self) -> String {
        let path = continuation_path(&self.workflow, &self.rotation);
        prompt(Some(&self.action()), Some(&path)).unwrap()
    }

    fn prepare(&mut self) -> Result<String, couch_handover::model::Error> {
        let action = self.action();
        let hash = prepare(&Handover {
            workflow: &self.workflow,
            config: &self.config,
            run: &self.run,
            rotation: &self.rotation,
            source: &self.source,
            worktree: self.store.root(),
            action: Some(&action),
            checks_to_repeat: &[],
            prompt: &self.prompt(),
        })?;
        self.rotation.manifest_sha256 = Some(hash);
        let rotations = Rotations {
            entries: vec![self.rotation.clone()],
        };
        self.workflow
            .write(ROTATIONS_FILE, 1, 0, rotations)
            .unwrap();
        verify(&self.workflow, &self.rotation, self.store.root())?;
        let path = continuation_path(&self.workflow, &self.rotation);
        Ok(fs::read_to_string(path).unwrap())
    }

    fn file(&self, name: &str) -> PathBuf {
        self.workflow.directory().join(self.rotation.file(name))
    }

    fn first_input(&self, continuation: &str) -> usize {
        let tokenizer = Tokenizer::default();
        tokenizer.count(continuation) + tokenizer.count(&self.prompt())
    }

    fn turns(&self, arguments: &[&str]) -> std::process::Output {
        self.workspace
            .command(env!("CARGO_BIN_EXE_couch-toss"))
            .env("CLAUDE_CODE_SESSION_ID", "a")
            .arg("turns")
            .args(arguments)
            .output()
            .unwrap()
    }
}

fn row(id: &str, parent: Option<&str>, mut fields: Value) -> String {
    let common = json!({
        "uuid": id,
        "parentUuid": parent,
        "sessionId": "a",
        "timestamp": "2026-01-05T09:00:00.000Z",
        "version": "2.1.340",
        "cwd": "/work/demo",
        "isSidechain": false,
    });
    let fields = fields.as_object_mut().unwrap();
    fields.extend(common.as_object().unwrap().clone());
    format!("{}\n", json!(fields))
}

fn transcript_of(messages: &[String]) -> String {
    let mut text = String::new();
    let mut parent = None;
    for (index, message) in messages.iter().enumerate() {
        let ids = ["u", "c", "r", "d"].map(|name| format!("{name}{index}"));
        let reply = |content: Value, id: &str| {
            json!({"type": "assistant", "message": {
                "role": "assistant", "id": format!("m-{id}"), "model": "claude-opus-5-5",
                "content": [content],
                "usage": {"input_tokens": 10, "output_tokens": 90},
            }})
        };
        let call = format!("toolu_{index}");
        let rows = [
            json!({"type": "user", "origin": {"kind": "human"}, "turnOrigin": "human",
                "message": {"role": "user", "content": message}}),
            reply(
                json!({"type": "tool_use", "id": call, "name": "Read", "input": {"file_path": "code.txt"}}),
                &ids[1],
            ),
            json!({"type": "user", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": call, "content": "도구 결과"}]}}),
            reply(json!({"type": "text", "text": ANSWER}), &ids[3]),
        ];
        for (id, fields) in ids.iter().zip(rows) {
            text.push_str(&row(id, parent.as_deref(), fields));
            parent = Some(id.clone());
        }
    }
    text
}

fn decoded(text: &str) -> Continuation {
    match Message::decode(text).unwrap() {
        Message::Continuation(continuation) => *continuation,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_short_session_hands_over_every_message_and_the_exact_export() {
    let secret = "AKIAIOSFODNN7EXAMPLE";
    let messages = ["인증을 고쳐 주세요".to_owned(), format!("키는 {secret}")];
    let mut fixture = Fixture::new(&messages);
    let text = fixture.prepare().unwrap();

    let source = &fixture.source.transcript;
    let arguments = ["", "--input", source, "--include-tools"];
    let options = Options::try_parse_from(arguments).unwrap();
    let exported = export(&options, &Redactor::built_in()).unwrap();
    let Content::Document(exported) = exported.content else {
        panic!("the export has parts");
    };
    let stored = fs::read(fixture.file("handover.toon")).unwrap();
    assert!(stored == exported.bytes);

    assert!(!text.contains(secret) && !text.contains(ANSWER));
    let document = decoded(&text);
    let turns: Vec<_> = document.messages.iter().map(|one| one.turn).collect();
    assert_eq!((turns, document.omitted_turns), (vec![1, 2], vec![]));
    assert_eq!(document.messages[0].text, messages[0]);
    assert_eq!(document.next_action, "DEFINE_SCOPE");
    assert_eq!(document.observed_context_tokens, Some(90_000));
    assert_eq!(
        (document.chat_url, document.round, document.snapshot_id),
        (None, None, None)
    );
    assert_eq!(document.references[0].name, "handover.toon");

    fixture.rotation.request.reason = RotationReason::ContextLimit;
    fs::remove_file(fixture.workflow.directory().join(ROTATIONS_FILE)).unwrap();
    let document = decoded(&fixture.prepare().unwrap());
    assert!(document.messages.is_empty() && document.omitted_turns.is_empty());
}

#[test]
fn a_long_session_stays_in_the_budget_and_names_what_was_left_out() {
    let mut messages: Vec<_> = (1..=60)
        .map(|turn| {
            format!(
                "{turn}번째 요청: {}",
                "모듈, \"설정\"을 바꿔 주세요. ".repeat(60)
            )
        })
        .collect();
    messages[58] = "큰 로그 ".repeat(40_000);
    let mut fixture = Fixture::new(&messages);
    let text = fixture.prepare().unwrap();
    let tokens = fixture.first_input(&text);
    assert!(tokens <= BUDGET && tokens > BUDGET / 2, "{tokens}");
    let manifest = fs::read_to_string(fixture.file("manifest.json")).unwrap();
    let manifest: Value = serde_json::from_str(&manifest).unwrap();
    assert_eq!(manifest["first_input_estimated_tokens"], tokens);
    assert_eq!(manifest["tokenizer"], "o200k_base");

    let document = decoded(&text);
    let kept: Vec<_> = document.messages.iter().map(|one| one.turn).collect();
    assert!(kept.contains(&60) && kept.is_sorted());
    assert!(document.omitted_turns.contains(&1) && document.omitted_turns.contains(&59));
    let mut all = [kept, document.omitted_turns].concat();
    all.sort();
    assert_eq!(all, (1..=60).collect::<Vec<_>>());
    assert!(
        document
            .messages
            .iter()
            .all(|one| one.text == messages[one.turn as usize - 1])
    );

    let output = fixture.turns(&["1", "--rotation", "rot-1"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let turn = String::from_utf8(output.stdout).unwrap();
    assert!(turn.contains("1번째 요청") && turn.contains(ANSWER));
    assert!(!turn.contains("2번째 요청") && !turn.contains("도구 결과"));
    let output = fixture.turns(&["1", "--rotation", "rot-1", "--include-tools"]);
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("도구 결과")
    );
    for (arguments, code) in [
        (["61", "--rotation", "rot-1"], "TURN_NOT_FOUND"),
        (["1", "--rotation", "../rot-1"], "ROTATION_NOT_FOUND"),
    ] {
        let output = fixture.turns(&arguments);
        assert!(stderr(&output).starts_with(&format!("error[{code}]")));
    }
}

#[test]
fn mandatory_fields_above_the_budget_block_the_handover() {
    let mut fixture = Fixture::new(&["고쳐 주세요".to_owned()]);
    let scope = Scope {
        root: fixture.workspace.repository(),
        base: "base".to_owned(),
        goal: "필수 목표 ".repeat(BUDGET),
        criteria: vec!["정확성".to_owned()],
        paths: vec!["code.txt".to_owned()],
        checks: Vec::new(),
        leaves_out_config: false,
    };
    let file = scope_file(&fixture.run.run_id);
    fixture.workflow.write(&file, 1, 0, scope).unwrap();
    assert_eq!(fixture.prepare().unwrap_err().code, "BLOCKED_HANDOVER");
    assert!(!fixture.file("manifest.json").exists());
}

#[test]
fn a_session_that_cannot_be_exported_and_damaged_files_are_refused() {
    let mut fixture = Fixture::new(&["고쳐 주세요".to_owned()]);
    let transcript = PathBuf::from(&fixture.source.transcript);
    let text = fs::read_to_string(&transcript).unwrap();
    fs::write(&transcript, format!("{text}{{\"type\":")).unwrap();
    assert_eq!(fixture.prepare().unwrap_err().code, "BLOCKED_HANDOVER");

    fs::write(&transcript, text).unwrap();
    fixture.prepare().unwrap();
    for name in ["handover.toon", "continuation.toon", "manifest.json"] {
        let path = fixture.file(name);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("{text} ")).unwrap();
        let error = verify(&fixture.workflow, &fixture.rotation, fixture.store.root());
        assert_eq!(error.unwrap_err().code, "BLOCKED_HANDOVER", "{name}");
        fs::write(&path, text).unwrap();
    }
    let error = verify(
        &fixture.workflow,
        &fixture.rotation,
        &fixture.workspace.path(""),
    );
    assert_eq!(error.unwrap_err().code, "BLOCKED_HANDOVER");
}

#[test]
fn the_prompt_of_a_successor_keeps_the_due_rows_of_the_action() {
    let row = json!({"id": "R01", "severity": "P2", "path": "code.txt", "line": 1, "issue": "a defect", "fix": "the smallest fix", "reported_round": 1});
    let action: Action = serde_json::from_value(json!({
        "action": "VERIFY_FINDINGS", "run": "run-1", "round": 1, "findings": ["R01"],
        "ledger": "findings.toon", "due": [row]
    }))
    .unwrap();
    let attached = PathBuf::from("continuation.toon");
    for continuation in [None, Some(attached.as_path())] {
        let text = prompt(Some(&action), continuation).unwrap();
        let line = text
            .lines()
            .find(|line| line.starts_with("Action: "))
            .unwrap();
        let shown: Value = serde_json::from_str(&line["Action: ".len()..]).unwrap();
        assert_eq!(shown["due"], json!([row]));
        assert!(text.contains("Judge the findings in due"));
    }
}

#[test]
fn a_turn_header_without_due_rows_still_reads_as_an_action() {
    let action: Action = serde_json::from_value(json!({
        "action": "VERIFY_FINDINGS", "run": "run-1", "round": 1, "findings": ["R01"], "ledger": "findings.toon"
    }))
    .unwrap();
    let Action::VerifyFindings { due, .. } = action else {
        panic!("{action:?}");
    };
    assert!(due.is_empty());
}
