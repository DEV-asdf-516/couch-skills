use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

const CLAUDE: &str = "CLAUDE_CODE_SESSION_ID";
const CODEX: &str = "CODEX_THREAD_ID";
const ANTIGRAVITY: &str = "ANTIGRAVITY_CONVERSATION_ID";

struct Workspace(tempfile::TempDir);

impl Workspace {
    fn new() -> Self {
        let workspace = Self(tempfile::tempdir().unwrap());
        for directory in ["work/first/below", "work/second", "elsewhere"] {
            fs::create_dir_all(workspace.path(directory)).unwrap();
        }
        let claude = |id: &str, row: &str, parent: Value, cwd: &str| {
            json!({
                "type": "user",
                "uuid": row,
                "parentUuid": parent,
                "sessionId": id,
                "timestamp": "2026-05-01T10:00:00.000Z",
                "version": "2.1.300",
                "cwd": workspace.path(cwd),
                "origin": {"kind": "human"},
                "message": {"role": "user", "content": format!("claude {row}")},
            })
        };
        workspace.add(
            "claude/projects/-demo/c-one.jsonl",
            &[
                claude("c-one", "r1", Value::Null, "work/first"),
                claude("c-one", "r2", json!("r1"), "work/second"),
            ],
        );
        workspace.add(
            "claude/projects/-demo/c-two.jsonl",
            &[claude("c-two", "r1", Value::Null, "work/first")],
        );
        let codex = |ordinal: u64, kind: &str, payload: Value| {
            json!({
                "timestamp": "2026-05-01T10:00:00.000Z",
                "ordinal": ordinal,
                "type": kind,
                "payload": payload,
            })
        };
        let item = json!({
            "type": "UserMessage",
            "id": "u1",
            "content": [{"type": "text", "text": "codex text"}],
        });
        workspace.add(
            "codex/sessions/2026/05/01/rollout-2026-05-01T10-00-00-x-one.jsonl",
            &[
                codex(
                    0,
                    "session_meta",
                    json!({
                        "id": "x-one",
                        "cwd": workspace.path("work/first"),
                        "cli_version": "0.160.1",
                        "source": "exec",
                    }),
                ),
                codex(
                    1,
                    "event_msg",
                    json!({"type": "task_started", "turn_id": "t1"}),
                ),
                codex(
                    2,
                    "turn_context",
                    json!({"turn_id": "t1", "cwd": workspace.path("work/second")}),
                ),
                codex(
                    3,
                    "event_msg",
                    json!({"type": "item_completed", "turn_id": "t1", "item": item}),
                ),
            ],
        );
        for (name, text) in [("transcript", "cut"), ("transcript_full", "uncut")] {
            let content = format!(
                "<USER_REQUEST>\n{text}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nm\n</ADDITIONAL_METADATA>"
            );
            workspace.add(
                &format!("{}/{name}.jsonl", logs("g-one")),
                &[json!({
                    "step_index": 0,
                    "source": "USER_EXPLICIT",
                    "type": "USER_INPUT",
                    "status": "DONE",
                    "created_at": "2026-05-01T10:00:00Z",
                    "content": content,
                })],
            );
        }
        workspace
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.0.path().join(relative)
    }

    fn add(&self, relative: &str, rows: &[Value]) {
        let path = self.path(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let lines: String = rows.iter().map(|row| format!("{row}\n")).collect();
        fs::write(path, lines).unwrap();
    }

    fn run(
        &self,
        directory: &str,
        pointers: &[(&str, &str)],
        arguments: &[&str],
        stdin: &str,
    ) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_couch-handover"))
            .env_clear()
            .env("HOME", self.path("home"))
            .env("CLAUDE_CONFIG_DIR", self.path("claude"))
            .env("CODEX_HOME", self.path("codex"))
            .envs(pointers.iter().copied())
            .current_dir(self.path(directory))
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(stdin.as_bytes()).unwrap();
        drop(input);
        let output = child.wait_with_output().unwrap();
        let target = self.path(directory).join("handover.toon");
        assert_eq!(target.exists(), output.status.success());
        output
    }

    fn exports(&self, directory: &str, output: &Output, provider: &str, first: &str) {
        assert!(output.status.success(), "{}", stderr(output));
        let target = self.path(directory).join("handover.toon");
        let text = fs::read_to_string(&target).unwrap();
        let document: Value = toon_format::decode_strict(&text).unwrap();
        assert_eq!(document["provider"], provider);
        assert_eq!(document["events"][0]["content"], first);
        fs::remove_file(target).unwrap();
    }

    fn hook(&self, hook: &Value) -> Output {
        self.run("elsewhere", &[], &["--hook-stdin"], &hook.to_string())
    }

    fn claude_hook(&self) -> Value {
        json!({
            "session_id": "c-one",
            "transcript_path": self.path("claude/projects/-demo/c-one.jsonl"),
            "cwd": self.path("work/second"),
            "hook_event_name": "Stop",
        })
    }

    fn antigravity_hook(&self) -> Value {
        json!({
            "conversationId": "g-one",
            "transcriptPath": self.path(&format!("{}/transcript.jsonl", logs("g-one"))),
            "workspacePaths": [self.path("elsewhere"), self.path("work/first")],
            "cwd": self.path("work/first/below"),
            "artifactDirectoryPath": self.path("nothing"),
        })
    }
}

fn logs(id: &str) -> String {
    format!("home/.gemini/antigravity/brain/{id}/.system_generated/logs")
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

fn assert_failure(output: &Output, code: &str) -> String {
    let message = stderr(output);
    assert_eq!(output.status.code(), Some(3), "{message}");
    assert!(
        message.starts_with(&format!("error[{code}]: ")),
        "{message}"
    );
    assert_eq!(message.lines().count(), 1, "{message}");
    message
}

#[test]
fn one_matching_pointer_exports_its_session() {
    let workspace = Workspace::new();
    for directory in ["work/first", "work/second", "work/first/below"] {
        let output = workspace.run(directory, &[(CLAUDE, "c-one")], &[], "");
        workspace.exports(directory, &output, "claude", "claude r1");
        let output = workspace.run(directory, &[(CODEX, "x-one")], &[], "");
        workspace.exports(directory, &output, "codex", "codex text");
    }
    let both = [(CLAUDE, "c-one"), (CODEX, "x-one")];
    let output = workspace.run("work/first", &both, &["--provider", "codex"], "");
    workspace.exports("work/first", &output, "codex", "codex text");
}

#[test]
fn a_fork_cannot_borrow_a_parent_directory_to_validate_the_current_session() {
    let workspace = Workspace::new();
    let row = |id: &str, uuid: &str, parent: Value, cwd: &str| {
        json!({
            "type": "user", "uuid": uuid, "parentUuid": parent, "sessionId": id,
            "timestamp": "2026-05-02T00:00:00Z", "version": "2.1.358",
            "cwd": workspace.path(cwd), "origin": {"kind":"human"},
            "message": {"role":"user","content":id}
        })
    };
    workspace.add("claude/projects/-demo/child.jsonl", &[
        row("original", "u1", Value::Null, "work/first"),
        json!({"type":"derived-from","sessionId":"child","sessions":[{"id":"original","via":"fork"}]}),
        row("child", "u2", json!("u1"), "work/second"),
    ]);
    let select = |dir| workspace.run(dir, &[(CLAUDE, "child")], &["--last", "1"], "");
    assert_failure(&select("work/first"), "POINTER_MISMATCH");
    workspace.exports("work/second", &select("work/second"), "claude", "child");
}

#[test]
fn missing_several_and_foreign_pointers_fail() {
    let workspace = Workspace::new();
    let run = |directory: &str, pointers: &[(&str, &str)], arguments: &[&str]| {
        workspace.run(directory, pointers, arguments, "")
    };
    assert_failure(&run("work/first", &[], &[]), "NO_CURRENT_SESSION");
    assert_failure(
        &run("work/first", &[(CLAUDE, "")], &[]),
        "NO_CURRENT_SESSION",
    );
    assert_failure(
        &run("work/first", &[(CLAUDE, "c-one")], &["--provider", "codex"]),
        "NO_CURRENT_SESSION",
    );
    assert_failure(
        &run("work/first", &[(CLAUDE, "c-one"), (CODEX, "x-one")], &[]),
        "AMBIGUOUS_POINTER",
    );
    for pointer in [(CLAUDE, "c-one"), (CODEX, "x-one")] {
        assert_failure(&run("elsewhere", &[pointer], &[]), "POINTER_MISMATCH");
        assert_failure(&run("work", &[pointer], &[]), "POINTER_MISMATCH");
    }
    assert_failure(
        &run("work/first", &[(CLAUDE, "c-nothing")], &[]),
        "POINTER_MISMATCH",
    );

    let message = assert_failure(
        &run("work/first", &[(ANTIGRAVITY, "g-one")], &[]),
        "POINTER_UNVERIFIED",
    );
    for option in ["--session", "--input", "--hook-stdin"] {
        assert!(message.contains(option), "{message}");
    }
}

#[test]
fn hook_input_exports_the_session_that_it_names() {
    let workspace = Workspace::new();
    let output = workspace.hook(&workspace.claude_hook());
    workspace.exports("elsewhere", &output, "claude", "claude r1");

    let codex = json!({
        "session_id": "x-one",
        "transcript_path":
            workspace.path("codex/sessions/2026/05/01/rollout-2026-05-01T10-00-00-x-one.jsonl"),
        "cwd": workspace.path("work/first"),
    });
    let output = workspace.hook(&codex);
    workspace.exports("elsewhere", &output, "codex", "codex text");

    let output = workspace.hook(&workspace.antigravity_hook());
    workspace.exports("elsewhere", &output, "antigravity", "uncut");
}

#[test]
fn hook_input_with_a_wrong_id_path_or_cwd_fails() {
    let workspace = Workspace::new();
    let copy = workspace.path("elsewhere/c-one.jsonl");
    fs::copy(workspace.path("claude/projects/-demo/c-one.jsonl"), &copy).unwrap();
    let other = workspace.path("claude/projects/-demo/c-two.jsonl");
    let claude = [
        ("session_id", json!("c-two")),
        ("transcript_path", json!(copy)),
        ("transcript_path", json!(other)),
        ("transcript_path", json!(workspace.path("missing.jsonl"))),
        ("cwd", json!(workspace.path("elsewhere"))),
        ("cwd", json!(workspace.path("work/first/below"))),
    ];
    for (key, value) in claude {
        let mut hook = workspace.claude_hook();
        hook[key] = value;
        assert_failure(&workspace.hook(&hook), "POINTER_MISMATCH");
    }

    let task = format!("{}/../../task.md", logs("g-one"));
    fs::write(workspace.path(&task), "# artifact\n").unwrap();
    let antigravity = [
        ("conversationId", json!("g-two")),
        ("transcriptPath", json!(copy)),
        ("transcriptPath", json!(workspace.path(&task))),
        ("cwd", json!(workspace.path("work"))),
        ("workspacePaths", json!([])),
    ];
    for (key, value) in antigravity {
        let mut hook = workspace.antigravity_hook();
        hook[key] = value;
        assert_failure(&workspace.hook(&hook), "POINTER_MISMATCH");
    }

    let hook = workspace.claude_hook().to_string();
    let arguments = ["--hook-stdin", "--provider", "codex"];
    let output = workspace.run("elsewhere", &[], &arguments, &hook);
    assert_failure(&output, "POINTER_MISMATCH");
    for input in ["", "secret text", "[]", r#"{"session_id":"c-one"}"#] {
        let output = workspace.run("elsewhere", &[], &["--hook-stdin"], input);
        let message = assert_failure(&output, "INVALID_HOOK_INPUT");
        assert!(!message.contains("secret"), "{message}");
    }
}
