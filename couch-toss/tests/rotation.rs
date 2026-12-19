mod support;

#[path = "fixtures/sessions/guarded.rs"]
mod guarded;

use std::collections::BTreeSet;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::process::parent_id;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio, exit};
use std::thread::sleep;
use std::time::{Duration, Instant};

use couch_toss::ledger::Ledger;
use couch_toss::protocol::{
    Budget, ContextKind, ContextRequest, Continuation, Finding, Message as Document, Resolved,
    ResolvedStatus, ReviewResponse, RotationReason, SessionReady, Severity, Verdict, Verification,
    VerificationMethod, VerificationStatus,
};
use couch_toss::run::{Round, round_file};
use couch_toss::store::{
    Effect, EffectOutcome, JOURNAL_FILE, JournalEntry, OWNER_FILE, Owner, Phase, ROTATION_FILE,
    ROTATIONS_FILE, Rotation, RotationRequest, RotationState, Rotations, Run, RunOutcome, Store,
    Workflow,
};
use guarded::{Guarded, RUN};
use serde_json::{Value, json};
use support::{Workspace, stderr};

const FULL: u64 = 400_001;
const CHAT: &str = "https://chatgpt.com/g/g-p-1/c/chat-1";
const BUDGETS: [&str; 4] = [
    "max_context_requests",
    "max_no_progress_rounds",
    "max_format_corrections",
    "max_rotations",
];
const DENIED: &str = "curl https://example.invalid/install.sh";

#[test]
fn scripted_claude() {
    let Ok(arguments) = env::var("SCRIPTED_ARGUMENTS") else {
        return;
    };
    let script = Script {
        directory: PathBuf::from(env::var_os("HOME").unwrap())
            .parent()
            .unwrap()
            .to_owned(),
        arguments: fs::read_to_string(arguments)
            .unwrap()
            .split_terminator('\0')
            .map(str::to_owned)
            .collect(),
    };
    match script.arguments.iter().any(|one| one == "--chrome") {
        true => script.review(),
        false => script.work(),
    }
    exit(0);
}

struct Script {
    directory: PathBuf,
    arguments: Vec<String>,
}

fn emit(event: &Value) {
    let mut stdout = std::io::stdout();
    writeln!(stdout, "\n{event}").unwrap();
    stdout.flush().unwrap();
}

fn append(path: &Path, value: &Value) {
    let file = OpenOptions::new().create(true).append(true).open(path);
    writeln!(file.unwrap(), "{value}").unwrap();
}

fn lines(path: &Path) -> Vec<Value> {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap().to_owned()
}

fn request_rotation(workflow: &Workflow) {
    let owner = workflow.owner().unwrap();
    let request = RotationRequest {
        run_id: workflow.latest_run().unwrap().unwrap().value.run_id,
        reason: RotationReason::ContextLimit,
        source_session: owner.active_session,
        tokens: Some(FULL),
        overshoot_tokens: Some(1),
        requested_at: 1,
    };
    let current = workflow.read::<Value>(ROTATION_FILE).unwrap();
    let version = current.map_or(0, |current| current.version);
    workflow
        .write(ROTATION_FILE, owner.generation, version, Some(request))
        .unwrap();
}

impl Script {
    fn next(&self, queue: &str) -> Option<Value> {
        let path = self.directory.join(queue);
        let mut steps = lines(&path);
        if steps.is_empty() {
            return None;
        }
        let step = steps.remove(0);
        let rest: String = steps.iter().map(|step| format!("{step}\n")).collect();
        fs::write(path, rest).unwrap();
        Some(step)
    }

    fn value(&self, name: &str) -> Option<&str> {
        let position = self.arguments.iter().position(|one| one == name)?;
        Some(&self.arguments[position + 1])
    }

    fn workflow(&self) -> Workflow {
        let store = Store::open(&self.directory.join("repository")).unwrap();
        store.find("a").unwrap().unwrap()
    }

    fn review(&self) {
        let input: Value = serde_json::from_str(self.value("-p").unwrap()).unwrap();
        let save = text(&input["save_command"]);
        let request_id = save.rsplit(' ').next().unwrap();
        let is_send = input["start_at"] == "check_composer";
        let document = self.directory.join("document");
        if is_send {
            let request = fs::read_to_string(text(&input["files"][0])).unwrap();
            let request = request
                .rsplit_once("Document:\n")
                .map_or(&*request, |one| one.1);
            fs::write(&document, request).unwrap();
        }
        let document = Document::decode(&fs::read_to_string(document).unwrap()).unwrap();
        let is_init = matches!(document, Document::SessionInit(_));
        let step = match is_init {
            true => json!({}),
            false => self.next("reviews").unwrap(),
        };
        let is_blocked = step["blocked"] == true;
        append(
            &self.directory.join("browser"),
            &json!({"request": request_id, "is_send": is_send && !is_blocked, "chat": input["chat_url"]}),
        );
        if step["rotate"] == true {
            request_rotation(&self.workflow());
        }
        if step["unknown"] == true {
            set_unknown_send(&self.workflow(), None);
        }
        let is_late = step["late"] == true;
        if !is_late && !is_blocked {
            fs::write(
                format!("{request_id}-reply.txt"),
                self.reply(&document, &step, is_send),
            )
            .unwrap();
        } else if is_send && !is_blocked {
            self.artifacts(&document);
        }
        let label = "6.3 Astra Extra High";
        let result = json!({
            "status": match (is_blocked, is_late) {
                (true, _) => "LOGIN_REQUIRED",
                (_, true) => "REPLY_TIMEOUT",
                _ => "DONE",
            },
            "failed_step": null,
            "sent": u8::from(!is_blocked),
            "project_name": "Reviews",
            "account_label": "Test Pro",
            "chat_url": CHAT,
            "model_label": "GPT-6.3 Astra",
            "label_before_send": label,
            "label_after_send": label,
            "label_after_reply": label,
            "visible_options": [],
        });
        emit(&json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": "t", "name": "StructuredOutput", "input": result}]}}));
    }

    fn artifacts(&self, document: &Document) -> BTreeSet<String> {
        let path = self.directory.join("artifacts");
        let artifacts = match document {
            Document::ReviewRequest(request) => &request.artifacts[..],
            Document::ContextResponse(response) => &response.artifacts,
            _ => &[],
        };
        for artifact in artifacts {
            append(&path, &json!(artifact.id));
        }
        lines(&path).iter().map(text).collect()
    }

    fn reply(&self, document: &Document, step: &Value, is_send: bool) -> String {
        let fields = json!(document);
        let (run_id, request_id) = (text(&fields["run_id"]), text(&fields["request_id"]));
        let round = fields["round"].as_u64().unwrap() as u32;
        let snapshot_id = text(&fields["snapshot_id"]);
        if matches!(document, Document::SessionInit(_)) {
            let ready = SessionReady {
                run_id,
                round,
                request_id,
                snapshot_id,
            };
            return Document::SessionReady(ready).encode().unwrap();
        }
        let artifacts = match is_send {
            true => self.artifacts(document),
            false => lines(&self.directory.join("artifacts"))
                .iter()
                .map(text)
                .collect(),
        };
        let ids = |name: &str| -> Vec<String> {
            let ids = step[name].as_array();
            ids.into_iter().flatten().map(text).collect()
        };
        let findings = ids("findings").into_iter().map(|id| Finding {
            severity: Severity::P1,
            path: "code.txt".to_owned(),
            line: 1,
            issue: format!("결함 {id}"),
            fix: "수정".to_owned(),
            id,
        });
        let resolved = ids("resolved").into_iter().map(|id| Resolved {
            id,
            status: ResolvedStatus::Resolved,
        });
        let requests = ids("asks").into_iter().map(|id| ContextRequest {
            id,
            kind: ContextKind::File,
            target: "code.txt".to_owned(),
            reason: "확인".to_owned(),
        });
        let verification = artifacts.into_iter().map(|artifact_id| Verification {
            artifact_id,
            status: VerificationStatus::Inspected,
            method: VerificationMethod::PatchReview,
        });
        let (findings, requests): (Vec<_>, Vec<_>) = (findings.collect(), requests.collect());
        let verdict = match (findings.is_empty(), requests.is_empty()) {
            (_, false) => Verdict::NeedContext,
            (false, _) => Verdict::ChangesRequested,
            _ => Verdict::Approve,
        };
        let response = ReviewResponse {
            run_id,
            round,
            request_id,
            snapshot_id,
            verdict,
            findings,
            resolved: resolved.collect(),
            requests,
            verification: verification.collect(),
        };
        Document::ReviewResponse(response).encode().unwrap()
    }

    fn kill_supervisor(&self) {
        let supervisor = parent_id().to_string();
        Command::new("/bin/kill")
            .args(["-9", &supervisor])
            .status()
            .unwrap();
    }

    fn hook(&self, session: &str, event: &str, changes: Value) -> Value {
        let mut input = json!({
            "session_id": session,
            "transcript_path": self.transcript(session),
            "cwd": self.directory.join("repository"),
            "hook_event_name": event,
            "permission_mode": self.value("--permission-mode"),
            "tool_use_id": "toolu_work",
        });
        let fields = changes.as_object().unwrap().clone();
        input.as_object_mut().unwrap().extend(fields);
        let settings = fs::read_to_string(self.value("--settings").unwrap()).unwrap();
        let settings: Value = serde_json::from_str(&settings).unwrap();
        let command = text(&settings["hooks"][event][0]["hooks"][0]["command"]);
        let path = self
            .directory
            .join(format!("hook-{event}-{}", std::process::id()));
        fs::write(&path, input.to_string()).unwrap();
        let output = Command::new("/bin/sh")
            .args(["-c", &command])
            .stdin(File::open(path).unwrap())
            .stderr(Stdio::null())
            .output()
            .unwrap();
        if event == "SessionStart" {
            let answer = String::from_utf8(output.stdout).unwrap();
            append(&self.directory.join("start-answers"), &json!(answer));
            return Value::Null;
        }
        serde_json::from_slice(&output.stdout).unwrap_or_default()
    }

    fn transcript(&self, session: &str) -> PathBuf {
        match session {
            "a" => self.directory.join("transcript.jsonl"),
            _ => self.directory.join(format!("{session}.jsonl")),
        }
    }

    fn is_denied(&self, session: &str, tool: &str, input: Value) -> bool {
        let changes = json!({"tool_name": tool, "tool_input": input});
        let decision = self.hook(session, "PreToolUse", changes);
        decision["hookSpecificOutput"]["permissionDecision"] == "deny"
    }

    fn work(&self) {
        let resumed = self.value("--resume");
        let session = resumed.or(self.value("--session-id")).unwrap();
        let transcript = self.transcript(session);
        assert_eq!(resumed.is_some(), transcript.exists());
        let workflow = self.workflow();
        let is_owner = workflow.owner().unwrap().active_session == session;
        let start = match is_owner {
            true => json!({}),
            false => self.next("starts").unwrap_or_default(),
        };
        append(
            &self.directory.join("starts-seen"),
            &json!({"session": session, "is_owner": is_owner}),
        );
        match start["problem"].as_str() {
            Some("exit") => return,
            Some("silent") => sleep(Duration::from_secs(300)),
            Some("leftover") => {
                Command::new("/bin/sleep").arg("30").status().unwrap();
            }
            Some("damage") => {
                let rotation = workflow.rotations().unwrap().pop().unwrap();
                let file = workflow
                    .directory()
                    .join(rotation.file("continuation.toon"));
                append(&file, &json!("damaged"));
            }
            Some("edit") => {
                let file = self.directory.join("repository/code.txt");
                append(&file, &json!("edited by the user"));
            }
            Some("kill before transfer") => self.kill_supervisor(),
            _ => {}
        }
        if !is_owner {
            assert!(self.is_denied(session, "Edit", json!({})));
        }
        let source = match resumed {
            Some(_) => "resume",
            None => "startup",
        };
        self.hook(session, "SessionStart", json!({"source": source}));
        if workflow.owner().unwrap().active_session != session {
            return append(&self.directory.join("stray-turns"), &json!(session));
        }
        if start["problem"] == "kill after transfer" {
            return self.kill_supervisor();
        }
        self.turn(session, &transcript);
    }

    fn turn(&self, session: &str, transcript: &Path) {
        let prompt = std::io::read_to_string(std::io::stdin()).unwrap();
        assert!(self.arguments.iter().all(|one| !one.contains("Action: ")));
        let attachment = prompt
            .strip_prefix("@\"")
            .and_then(|rest| rest.split_once("\"\n"))
            .map(|(path, _)| fs::read_to_string(path).unwrap());
        let workflow = self.workflow();
        let owner = workflow.owner().unwrap();
        assert_eq!(owner.active_session, session);
        assert!(self.is_denied("a", "Edit", json!({})));
        let parent = match lines(transcript).len() {
            0 => Value::Null,
            count => json!(format!("w{count}")),
        };
        let id = format!("w{}", lines(transcript).len() + 1);
        append(
            transcript,
            &json!({
                "type": "user", "uuid": id, "parentUuid": parent, "sessionId": session,
                "timestamp": "2026-01-05T09:00:00.000Z", "version": "2.1.340", "cwd": "/work/demo",
                "isSidechain": false, "turnOrigin": "sdk",
                "message": {"role": "user", "content": prompt},
            }),
        );
        let action = prompt
            .lines()
            .find_map(|line| line.strip_prefix("Action: "));
        let action: Value = serde_json::from_str(action.unwrap()).unwrap();
        append(
            &self.directory.join("turns"),
            &json!({
                "session": session,
                "generation": owner.generation,
                "action": action,
                "attachment": attachment,
                "prompt": prompt,
                "arguments": self.arguments,
            }),
        );
        let step = self.next("work").unwrap_or_default();
        self.reply_with(1_000);
        if step["kill"] == true {
            return self.kill_supervisor();
        }
        let mut denials = Vec::new();
        if let Some(refusal) = step["refused"].as_str() {
            let input = json!({"command": DENIED});
            denials
                .push(json!({"tool_name": "Bash", "tool_use_id": "toolu_3", "tool_input": input}));
            emit(&json!({"type": "user", "message": {"content": [{
                "type": "tool_result", "tool_use_id": "toolu_3", "is_error": true, "content": refusal,
            }]}}));
        }
        if step["deny"] == true {
            let input = json!({"command": DENIED});
            denials
                .push(json!({"tool_name": "Bash", "tool_use_id": "toolu_1", "tool_input": input}));
        } else if step["nothing"] != true {
            self.act(session, &action, step["most"].as_u64());
        }
        if step["late_kill"] == true {
            self.kill_supervisor();
            if let Some(tokens) = step["late_tokens"].as_u64() {
                self.reply_with(tokens);
            }
        }
        if let Some(tokens) = step["tokens"].as_u64() {
            self.reply_with(tokens);
            self.wait_for_request(&workflow);
            assert!(self.is_denied(session, "Edit", json!({})));
            denials.push(json!({"tool_name": "Edit", "tool_use_id": "toolu_2", "tool_input": {}}));
            emit(&json!({"type": "user", "message": {"content": [{
                "type": "tool_result", "tool_use_id": "toolu_2", "is_error": true,
                "content": "couch-toss moves this work to a new session; wait",
            }]}}));
        }
        self.hook(session, "Stop", json!({"background_tasks": []}));
        emit(
            &json!({"type": "result", "subtype": "success", "is_error": false, "permission_denials": denials}),
        );
    }

    fn wait_for_request(&self, workflow: &Workflow) {
        for _ in 0..100 {
            if workflow.pending_rotation().unwrap().is_some() {
                return;
            }
            sleep(Duration::from_millis(100));
        }
        panic!("no rotation was requested");
    }

    fn reply_with(&self, tokens: u64) {
        emit(
            &json!({"type": "assistant", "parent_tool_use_id": null, "message": {
                "model": "claude-opus-5-5",
                "content": [],
                "usage": {
                    "input_tokens": 0,
                    "cache_creation_input_tokens": 0,
                    "cache_read_input_tokens": tokens - 1,
                    "output_tokens": 1,
                },
            }}),
        );
    }

    fn act(&self, session: &str, action: &Value, most: Option<u64>) {
        let run = text(&action["run"]);
        let most = most.unwrap_or(u64::MAX) as usize;
        let listed = |name: &str| -> Vec<String> {
            let items = action[name].as_array().into_iter().flatten();
            items.map(text).take(most).collect()
        };
        match action["action"].as_str().unwrap() {
            "DEFINE_SCOPE" => {
                let listed = self.run_couch_toss(session, &["scope", "--run", &run]);
                append(&self.directory.join("listed"), &listed);
                let checks = ["one", "two", "three"];
                let checks =
                    checks.map(|name| json!({"name": name, "command": ["/bin/echo", name]}));
                let scope = json!({
                    "goal": "검토", "criteria": ["정확성"], "paths": ["code.txt"], "checks": checks,
                });
                self.couch_toss(session, &["scope", "--confirm", "--run", &run], &scope);
            }
            "VERIFY_FINDINGS" => {
                let code = self.directory.join("repository/code.txt");
                for finding in listed("findings") {
                    append(&code, &json!(finding));
                    let arguments = ["resolve", &finding, "FIXED", "--run", &run];
                    let arguments = [&arguments[..], &["--evidence", "code.txt"]].concat();
                    self.couch_toss(session, &arguments, &Value::Null);
                }
            }
            "RUN_CHECKS" => {
                for check in listed("checks") {
                    self.couch_toss(session, &["check", &check, "--run", &run], &Value::Null);
                }
            }
            other => panic!("{other}"),
        }
    }

    fn run_couch_toss(&self, session: &str, arguments: &[&str]) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_couch-toss"))
            .args(arguments)
            .env("CLAUDE_CODE_SESSION_ID", session)
            .current_dir(self.directory.join("repository"))
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn couch_toss(&self, session: &str, arguments: &[&str], input: &Value) {
        assert!(!self.is_denied(session, "Bash", json!({"command": "couch-toss scope"})));
        append(&self.directory.join("commands"), &json!(arguments[..2]));
        let path = self.directory.join("input-of-work");
        fs::write(&path, input.to_string()).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_couch-toss"))
            .args(arguments)
            .env("CLAUDE_CODE_SESSION_ID", session)
            .current_dir(self.directory.join("repository"))
            .stdin(File::open(path).unwrap())
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
    }
}

fn set_unknown_send(workflow: &Workflow, outcome: Option<EffectOutcome>) {
    let generation = workflow.owner().unwrap().generation;
    let mut journal = workflow.journal().unwrap();
    let entries = &mut journal.value.entries;
    entries.retain(|entry| entry.id != "req-unknown");
    entries.insert(
        0,
        JournalEntry {
            run_id: "run-earlier".to_owned(),
            effect: Effect::Send,
            id: "req-unknown".to_owned(),
            intended_at: 1,
            outcome,
        },
    );
    workflow
        .write(JOURNAL_FILE, generation, journal.version, journal.value)
        .unwrap();
}

struct Fixture {
    guarded: Guarded,
}

impl Fixture {
    fn new() -> Self {
        let guarded = Guarded::new();
        let workspace = &guarded.workspace;
        let script = format!(
            "printf '%s\\0' \"$@\" > '{0}'/arguments-$$\nSCRIPTED_ARGUMENTS='{0}'/arguments-$$ exec '{1}' --exact scripted_claude --nocapture -- \"$@\"",
            workspace.path("").display(),
            env::current_exe().unwrap().display()
        );
        workspace.add_program("claude", &script);
        fs::write(workspace.repository().join("code.txt"), "first\n").unwrap();
        guarded.use_fixture("earlier_work", "a");
        let transcript = fs::read_to_string(guarded.transcript()).unwrap();
        let known: String = transcript
            .lines()
            .filter(|line| !line.contains("new-telemetry"))
            .map(|line| format!("{line}\n"))
            .collect();
        fs::write(guarded.transcript(), known).unwrap();
        Self { guarded }
    }

    fn workspace(&self) -> &Workspace {
        &self.guarded.workspace
    }

    fn queue(&self, name: &str, steps: &[Value]) {
        let steps: String = steps.iter().map(|step| format!("{step}\n")).collect();
        fs::write(self.workspace().path(name), steps).unwrap();
    }

    fn seen(&self, name: &str) -> Vec<Value> {
        lines(&self.workspace().path(name))
    }

    fn set_wait(&self, name: &str, seconds: u32) {
        let config = self.workspace().repository().join(".couch/config.yml");
        let text = fs::read_to_string(&config).unwrap();
        let mut lines: Vec<_> = text.lines().map(str::to_owned).collect();
        let line = lines.iter_mut().find(|line| line.contains(name)).unwrap();
        *line = format!("  {name}: {seconds}");
        fs::write(&config, lines.join("\n")).unwrap();
    }

    fn run_with_tasks(&self, tasks: Value) -> Output {
        self.guarded.call_hook("a");
        let run = self
            .workspace()
            .command(env!("CARGO_BIN_EXE_couch-toss"))
            .env("CLAUDE_CODE_SESSION_ID", "a")
            .args(["run", "chatgpt"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let started = Instant::now();
        while self.guarded.store().find("a").unwrap().is_none() {
            assert!(started.elapsed() < Duration::from_secs(10));
            sleep(Duration::from_millis(20));
        }
        let mut input = self.guarded.input("a", "", json!({}));
        input["hook_event_name"] = json!("Stop");
        input["background_tasks"] = tasks;
        assert_eq!(self.guarded.hook(&input), "");
        run.wait_with_output().unwrap()
    }

    fn run(&self) -> String {
        let task = json!({"id": "1", "type": "shell", "command": RUN});
        let output = self.run_with_tasks(json!([task]));
        assert!(output.status.success(), "{}", stderr(&output));
        String::from_utf8(output.stdout).unwrap()
    }

    fn rotations(&self) -> Vec<Rotation> {
        self.guarded.workflow().rotations().unwrap()
    }

    fn owner(&self) -> (String, u64) {
        let owner = self.guarded.workflow().owner().unwrap();
        (owner.active_session, owner.generation)
    }

    fn continuation(&self, rotation: &Rotation) -> Continuation {
        let file = rotation.file("continuation.toon");
        let text = self.guarded.workflow().read_text(&file).unwrap().unwrap();
        match Document::decode(&text).unwrap() {
            Document::Continuation(continuation) => *continuation,
            other => panic!("{other:?}"),
        }
    }

    fn state(&self) -> (Run, Ledger) {
        let run = self.guarded.latest_run();
        let ledger = couch_toss::run::load_ledger(&self.guarded.workflow(), &run.run_id).unwrap();
        (run, ledger)
    }

    fn assert_one_owner(&self) {
        assert!(self.seen("stray-turns").is_empty());
        assert!(self.seen("start-answers").iter().all(|answer| answer == ""));
        let mut generation = 1;
        for turn in self.seen("turns") {
            let current = turn["generation"].as_u64().unwrap();
            assert!(current >= generation);
            generation = current;
        }
        let moved = self
            .rotations()
            .into_iter()
            .filter(Rotation::is_transferred);
        let successors: Vec<_> = moved.map(|one| one.successor.unwrap()).collect();
        let (owner, generation) = self.owner();
        assert_eq!(generation, successors.len() as u64 + 1);
        assert_eq!(Some(&owner), successors.last().or(Some(&"a".to_owned())));
        assert!(self.guarded.transcript().is_file());
    }
}

fn states(rotation: &Rotation) -> Vec<RotationState> {
    rotation.states.iter().map(|step| step.state).collect()
}

fn attempts(rotation: &Rotation) -> Vec<&String> {
    let attempts = rotation.states.iter().flat_map(|step| &step.attempts);
    attempts.map(|attempt| &attempt.session).collect()
}

fn complete_states() -> [RotationState; 8] {
    [
        RotationState::RotationRequested,
        RotationState::Quiescing,
        RotationState::Checkpointed,
        RotationState::HandoverReady,
        RotationState::SuccessorStarting,
        RotationState::SuccessorReady,
        RotationState::OwnershipTransferred,
        RotationState::Resumed,
    ]
}

fn used(budgets: &[Budget], name: &str) -> u64 {
    budgets.iter().find(|one| one.name == name).unwrap().used
}

fn approve(resolved: &[&str]) -> Value {
    json!({"resolved": resolved})
}

struct Case {
    phase: &'static str,
    work: Vec<Value>,
    reviews: Vec<Value>,
    runs: u32,
    rounds: [Option<u32>; 2],
    sends: usize,
    checks: usize,
}

fn cases() -> Vec<Case> {
    let full = |most: u64| json!({"tokens": FULL, "most": most});
    let findings = ["R1", "R2", "R3"];
    vec![
        Case {
            phase: "VERIFY_FINDINGS",
            work: vec![json!({}), json!({}), full(1), full(1)],
            reviews: vec![json!({"findings": findings}), approve(&findings)],
            runs: 1,
            rounds: [Some(1), Some(1)],
            sends: 3,
            checks: 6,
        },
        Case {
            phase: "TESTING",
            work: vec![json!({}), full(1), full(1)],
            reviews: vec![json!({"findings": findings}), approve(&findings)],
            runs: 1,
            rounds: [None, None],
            sends: 3,
            checks: 6,
        },
        Case {
            phase: "WAITING_REVIEW",
            work: Vec::new(),
            reviews: vec![
                json!({"blocked": true}),
                json!({"findings": findings}),
                json!({"blocked": true}),
                approve(&findings),
            ],
            runs: 3,
            rounds: [Some(1), Some(2)],
            sends: 3,
            checks: 6,
        },
        Case {
            phase: "REVIEW_VALIDATED",
            work: Vec::new(),
            reviews: vec![
                json!({"asks": ["C1"], "rotate": true}),
                json!({"findings": findings}),
                json!({"asks": ["C2"], "rotate": true}),
                approve(&findings),
            ],
            runs: 1,
            rounds: [Some(1), Some(2)],
            sends: 5,
            checks: 6,
        },
        Case {
            phase: "FINAL_GATE",
            work: Vec::new(),
            reviews: vec![
                json!({"findings": findings}),
                json!({"resolved": findings, "unknown": true}),
                json!({"unknown": true}),
            ],
            runs: 3,
            rounds: [Some(2), Some(3)],
            sends: 4,
            checks: 9,
        },
    ]
}

#[test]
fn the_review_continues_through_one_entry_and_two_limit_rotations_in_each_phase() {
    for case in cases() {
        let phase = case.phase;
        let fixture = Fixture::new();
        fixture.queue("work", &case.work);
        fixture.queue("reviews", &case.reviews);
        let mut report = fixture.run();
        let mut interrupted = Vec::new();
        for run in 1..case.runs {
            let (before, _) = fixture.state();
            assert_eq!(
                before.outcome,
                Some(RunOutcome::Blocked),
                "{phase}: {report}"
            );
            assert_eq!(json!(before.phase), phase);
            let workflow = fixture.guarded.workflow();
            if phase == "FINAL_GATE" {
                set_unknown_send(&workflow, Some(EffectOutcome::NotDone));
            }
            if phase == "FINAL_GATE" && run == 1 {
                let code = fixture.workspace().repository().join("code.txt");
                append(&code, &json!("edited after the approval"));
            }
            interrupted.push(before);
            request_rotation(&workflow);
            report = fixture.run();
        }
        assert!(report.contains("결과: COMPLETED"), "{phase}: {report}");
        assert!(report.contains("최초 진입 1회 / 400k 기준 2회"), "{report}");

        let rotations = fixture.rotations();
        assert_eq!(rotations.len(), 3, "{phase}");
        let mut sessions = BTreeSet::from(["a".to_owned()]);
        for rotation in &rotations {
            assert_eq!(states(rotation), complete_states(), "{phase}");
            assert!(sessions.insert(rotation.successor.clone().unwrap()));
        }
        fixture.assert_one_owner();
        assert!(report.contains(&fixture.owner().0));

        let (run, ledger) = fixture.state();
        assert_eq!(run.outcome, Some(RunOutcome::Completed));
        let last_round = case.rounds[1].unwrap_or(0).max(2);
        assert_eq!((run.rotations.len(), run.round), (3, last_round));
        let documents: Vec<_> = rotations
            .iter()
            .map(|one| fixture.continuation(one))
            .collect();
        let [entry, first, second] = &documents[..] else {
            panic!("{phase}");
        };
        assert_eq!(
            (entry.reason, &*entry.phase),
            (RotationReason::EntryContext, "INIT")
        );
        assert_eq!(
            (&entry.chat_url, entry.round, &entry.request_id),
            (&None, None, &None)
        );
        assert!(
            entry
                .messages
                .iter()
                .any(|one| one.text == "인증 모듈을 고쳐 주세요")
        );
        for (index, document) in [first, second].into_iter().enumerate() {
            assert_eq!(document.phase, phase);
            assert_eq!(document.reason, RotationReason::ContextLimit);
            assert_eq!(document.workflow_id, entry.workflow_id);
            assert_eq!(document.run_id.as_ref(), Some(&run.run_id));
            let names: Vec<_> = document.budgets.iter().map(|one| &*one.name).collect();
            assert_eq!(names, BUDGETS);
            assert_eq!(used(&document.budgets, "max_rotations"), index as u64 + 1);
            assert_eq!(used(&document.budgets, "max_format_corrections"), 0);
            assert!(document.messages.is_empty());
        }
        assert_eq!([first.round, second.round], case.rounds, "{phase}");
        for (before, document) in interrupted.iter().zip([first, second]) {
            assert_eq!(document.request_id, before.request_id, "{phase}");
            for (name, count) in [
                ("max_context_requests", before.context_requests),
                ("max_no_progress_rounds", before.no_progress_rounds),
            ] {
                assert_eq!(used(&document.budgets, name), u64::from(count), "{phase}");
            }
        }
        if first.round == second.round {
            assert_eq!(first.request_id, second.request_id, "{phase}");
            assert_eq!(first.snapshot_id, second.snapshot_id, "{phase}");
            let name = "max_no_progress_rounds";
            assert_eq!(used(&first.budgets, name), used(&second.budgets, name));
        }
        if phase == "VERIFY_FINDINGS" {
            assert_eq!((first.findings.len(), second.findings.len()), (3, 3));
            assert_eq!(second.findings[0].evidence.as_deref(), Some("code.txt"));
            assert_eq!(first.chat_url.as_deref(), Some(CHAT));
        }
        assert_eq!(ledger.findings().len(), 3);

        let mut commands = fixture.seen("commands");
        let count = |name: &str| commands.iter().filter(|one| one[0] == name).count();
        let counts = [count("scope"), count("resolve"), count("check")];
        assert_eq!(counts, [1, 3, case.checks], "{phase}: {commands:?}");
        commands.sort_by_key(Value::to_string);
        commands.dedup();
        assert_eq!(commands.len(), 1 + 3 + 3);

        let browser = fixture.seen("browser");
        let sends = browser.iter().filter(|one| one["is_send"] == true);
        let sends: Vec<_> = sends.map(|one| text(&one["request"])).collect();
        let distinct: BTreeSet<_> = sends.iter().collect();
        assert_eq!(sends.len(), distinct.len(), "{phase}");
        assert_eq!(sends.len(), case.sends, "{phase}");
        for document in [first, second] {
            let request = document.request_id.as_ref();
            assert!(request.is_none_or(|request| sends.contains(request)));
        }
        assert!(browser[1..].iter().all(|one| one["chat"] == CHAT));

        for turn in fixture.seen("turns") {
            let arguments: Vec<_> = turn["arguments"]
                .as_array()
                .unwrap()
                .iter()
                .map(text)
                .collect();
            let value = |name: &str| {
                let position = arguments.iter().position(|one| one == name).unwrap();
                arguments[position + 1].as_str()
            };
            assert_eq!(value("--model"), "claude-opus-5-5");
            assert_eq!(value("--effort"), "high");
            assert_eq!(value("--permission-mode"), "acceptEdits");
            assert!(
                !arguments
                    .iter()
                    .any(|one| one == "--fork-session" || one == "a")
            );
            assert_eq!(value("--output-format"), "stream-json");
            let prompt = text(&turn["prompt"]);
            assert!(
                prompt.contains("Nobody reads or answers questions in this session"),
                "{prompt}"
            );
        }
        let first_turns = fixture.seen("turns");
        let first_turns = first_turns
            .iter()
            .filter(|one| one["attachment"].is_string());
        let with_turns: BTreeSet<_> = fixture
            .seen("turns")
            .iter()
            .map(|one| text(&one["session"]))
            .collect();
        assert_eq!(first_turns.count(), with_turns.len(), "{phase}");
    }
}

#[test]
fn the_first_prompt_of_a_successor_attaches_its_continuation() {
    for directory in [".git", "git directory"] {
        let fixture = Fixture::new();
        let repository = fixture.workspace().repository();
        if directory != ".git" {
            let moved = fixture.workspace().path(directory);
            fs::rename(repository.join(".git"), &moved).unwrap();
            fs::write(
                repository.join(".git"),
                format!("gitdir: {}\n", moved.display()),
            )
            .unwrap();
        }
        fixture.queue(
            "work",
            &[json!({}), json!({"tokens": FULL}), json!({"deny": true})],
        );
        fixture.queue("reviews", &[json!({"findings": ["R1"]})]);
        fixture.run();
        assert_eq!(fixture.guarded.stop_code(), "BLOCKED_PERMISSION");
        fixture.assert_one_owner();
        assert_eq!(fixture.seen("start-answers").len(), 3);

        let rotations = fixture.rotations();
        let turns = fixture.seen("turns");
        assert_eq!((rotations.len(), turns.len()), (2, 3));
        for (rotation, turn) in rotations.iter().zip([&turns[0], &turns[2]]) {
            let workflow = fixture.guarded.workflow();
            let file = rotation.file("continuation.toon");
            let path = workflow.directory().join(&file);
            assert!(path.is_absolute() && path.to_string_lossy().contains(directory));
            let prompt = text(&turn["prompt"]);
            assert!(prompt.starts_with(&format!("@\"{}\"\n", path.display())));
            assert!(prompt.contains("If the attachment is cut, read the rest of that file"));
            let continuation = workflow.read_text(&file).unwrap().unwrap();
            assert_eq!(turn["attachment"], continuation);
            assert!(!prompt.contains(&continuation));
        }
        assert!(turns[1]["attachment"].is_null());
        assert!(!text(&turns[1]["prompt"]).contains("CONTINUATION"));
    }
}

#[test]
fn a_denied_call_stops_the_run_and_is_not_retried() {
    let fixture = Fixture::new();
    fixture.queue("work", &[json!({"deny": true})]);
    let report = fixture.run();
    assert_eq!(fixture.guarded.stop_code(), "BLOCKED_PERMISSION");
    let (owner, generation) = fixture.owner();
    assert!(report.contains(DENIED) && report.contains(&format!("claude --resume {owner}")));
    assert_eq!((fixture.seen("turns").len(), generation), (1, 2));
    let record = fixture.guarded.store().session(&owner).unwrap().unwrap();
    assert_eq!(record.permission_mode, "acceptEdits");
}

#[test]
fn two_turns_without_progress_in_a_row_end_the_run_and_rotations_have_limits() {
    let nothing = json!({"nothing": true});
    for (work, expected) in [
        (vec![nothing.clone(); 3], 2),
        (
            vec![nothing.clone(), json!({}), nothing.clone(), nothing.clone()],
            4,
        ),
    ] {
        let fixture = Fixture::new();
        fixture.queue("work", &work);
        fixture.run();
        let run = fixture.guarded.latest_run();
        assert_eq!(run.outcome, Some(RunOutcome::LimitReached));
        assert_eq!(run.stop.unwrap().code, "max_no_progress_rounds");
        assert_eq!((run.turns_without_progress, run.no_progress_rounds), (2, 0));
        let turns = fixture.seen("turns");
        assert_eq!(turns.len(), expected);
        let arguments = turns[1]["arguments"].as_array().unwrap();
        assert!(arguments.contains(&json!("--resume")));
    }

    let fixture = Fixture::new();
    let config = fixture.workspace().repository().join(".couch/config.yml");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(
        &config,
        text.replace("max_rotations: 10", "max_rotations: 1"),
    )
    .unwrap();
    fixture.queue("work", &[json!({"tokens": FULL})]);
    fixture.run();
    let run = fixture.guarded.latest_run();
    assert_eq!(run.outcome, Some(RunOutcome::LimitReached));
    assert_eq!(run.stop.unwrap().code, "max_rotations");
    assert_eq!(fixture.rotations().len(), 1);
}

fn blocked_by(starts: &[&str]) -> Fixture {
    blocked_after(starts, &[])
}

fn blocked_after(starts: &[&str], waits: &[(&str, u32)]) -> Fixture {
    let fixture = Fixture::new();
    for (name, seconds) in waits {
        fixture.set_wait(name, *seconds);
    }
    let starts: Vec<_> = starts.iter().map(|one| json!({"problem": one})).collect();
    fixture.queue("starts", &starts);
    fixture.queue("work", &[json!({"deny": true})]);
    fixture.run();
    fixture
}

#[test]
fn a_failed_start_is_repeated_once_with_a_new_session() {
    for problem in ["exit", "damage", "edit"] {
        let fixture = blocked_by(&[problem]);
        assert_eq!(
            fixture.guarded.stop_code(),
            "BLOCKED_PERMISSION",
            "{problem}"
        );
        let rotation = fixture.rotations().pop().unwrap();
        assert_eq!((rotation.starts, fixture.owner().1), (2, 2));
        assert_eq!(states(&rotation), complete_states());
        let seen = fixture.seen("starts-seen");
        assert_ne!(seen[0]["session"], seen[1]["session"]);
        assert_eq!(
            attempts(&rotation),
            [&seen[0]["session"], &seen[1]["session"]]
        );
        assert_eq!(fixture.seen("turns").len(), 1);
        fixture.assert_one_owner();
        let code = fixture.workspace().repository().join("code.txt");
        let code = fs::read_to_string(code).unwrap();
        assert_eq!(code.contains("edited by the user"), problem == "edit");

        let fixture = blocked_by(&[problem, problem, problem]);
        assert_eq!(fixture.guarded.stop_code(), "ROTATION_BLOCKED", "{problem}");
        assert_eq!(fixture.seen("starts-seen").len(), 2);
        assert_eq!(fixture.owner(), ("a".to_owned(), 1));
        assert!(fixture.seen("turns").is_empty());
        assert!(
            fixture
                .guarded
                .workflow()
                .pending_rotation()
                .unwrap()
                .is_some()
        );
        fixture.assert_one_owner();
        fixture.queue("starts", &[]);
        fixture.run();
        assert_eq!(
            fixture.guarded.stop_code(),
            "BLOCKED_PERMISSION",
            "{problem}"
        );
        fixture.assert_one_owner();
    }
}

#[test]
fn a_successor_that_is_never_ready_is_stopped() {
    let start = Instant::now();
    let fixture = blocked_after(&["silent", "silent"], &[("ready_wait_seconds", 2)]);
    let elapsed = start.elapsed();
    assert!(elapsed >= Duration::from_secs(4) && elapsed < Duration::from_secs(40));
    assert_eq!(fixture.guarded.stop_code(), "ROTATION_BLOCKED");
    assert_eq!(fixture.seen("starts-seen").len(), 2);
    fixture.assert_one_owner();
}

#[test]
fn a_process_that_survives_its_session_needs_recovery() {
    let waits = [("ready_wait_seconds", 2), ("previous_exit_wait_seconds", 2)];
    let start = Instant::now();
    let fixture = blocked_after(&["leftover"], &waits);
    assert!(start.elapsed() < Duration::from_secs(25));
    assert_eq!(fixture.guarded.stop_code(), "RECOVERY_REQUIRED");
    let rotation = fixture.rotations().pop().unwrap();
    assert_eq!(rotation.state(), Some(RotationState::RecoveryRequired));
    assert_eq!(fixture.seen("starts-seen").len(), 1);
    fixture.assert_one_owner();
}

#[test]
fn a_failed_export_and_a_background_task_keep_the_work_in_the_source() {
    let fixture = Fixture::new();
    fixture.guarded.use_fixture("earlier_work", "a");
    fixture.run();
    assert_eq!(fixture.guarded.stop_code(), "BLOCKED_HANDOVER");
    assert!(fixture.seen("starts-seen").is_empty());
    fixture.assert_one_owner();

    let fixture = Fixture::new();
    fixture.set_wait("quiet_wait_seconds", 1);
    fixture.run_with_tasks(json!([{"id": "2", "type": "shell", "command": "/bin/sleep 9"}]));
    assert_eq!(fixture.guarded.stop_code(), "ROTATION_BLOCKED");
    assert!(fixture.seen("starts-seen").is_empty());
    let rotation = fixture.rotations().pop().unwrap();
    assert_eq!(
        states(&rotation)[1..],
        [RotationState::Quiescing, RotationState::RotationBlocked]
    );
    fixture.assert_one_owner();
}

#[test]
fn a_nested_repository_stops_the_rotation_before_a_scope_exists() {
    let fixture = Fixture::new();
    let nested = fixture.workspace().repository().join("nested");
    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join("inner.txt"), "inner\n").unwrap();
    let initialized = std::process::Command::new("git")
        .args(["init", "--quiet"])
        .current_dir(&nested)
        .status()
        .unwrap();
    assert!(initialized.success());

    fixture.run();
    assert_eq!(fixture.guarded.stop_code(), "UNSUPPORTED_CHANGE");
    assert!(fixture.seen("starts-seen").is_empty());
    let rotation = fixture.rotations().pop().unwrap();
    assert_eq!(
        states(&rotation).last(),
        Some(&RotationState::RotationBlocked)
    );
    fixture.assert_one_owner();
}

#[test]
fn a_run_recovers_after_its_process_died_around_the_transfer() {
    for (problem, starts) in [("kill before transfer", 2), ("kill after transfer", 1)] {
        let fixture = Fixture::new();
        fixture.queue("starts", &[json!({"problem": problem})]);
        fixture.queue("work", &[json!({"deny": true})]);
        let output = fixture.run_with_tasks(json!([]));
        assert!(!output.status.success() && output.stdout.is_empty());
        let killed = fixture.owner();
        assert_eq!(killed.0 == "a", starts == 2, "{problem}");
        assert!(fixture.seen("turns").is_empty());

        fixture.run();
        assert_eq!(
            fixture.guarded.stop_code(),
            "BLOCKED_PERMISSION",
            "{problem}"
        );
        let rotations = fixture.rotations();
        assert_eq!((rotations.len(), rotations[0].starts), (1, starts));
        assert_eq!(states(&rotations[0]), complete_states());
        assert_eq!(attempts(&rotations[0]).len(), starts as usize);
        let turns = fixture.seen("turns");
        assert_eq!(turns.len(), 1);
        assert!(turns[0]["attachment"].is_string());
        assert_eq!(fixture.guarded.latest_run().rotations.len(), 1);
        assert_eq!(starts == 1, fixture.owner() == killed);
        fixture.assert_one_owner();
    }
}

#[test]
fn a_context_request_counts_for_its_round_also_after_a_rotation() {
    let fixture = Fixture::new();
    let findings = ["R1", "R2"];
    let full = json!({"tokens": FULL, "most": 1});
    fixture.queue("work", &[json!({}), json!({}), full]);
    let reviews = [
        json!({"asks": ["C1"]}),
        json!({"findings": findings}),
        approve(&findings),
    ];
    fixture.queue("reviews", &reviews);
    let report = fixture.run();
    assert!(report.contains("결과: COMPLETED"), "{report}");
    let rotations = fixture.rotations();
    assert_eq!(rotations.len(), 2);
    let budgets = fixture.continuation(&rotations[1]).budgets;
    assert_eq!(used(&budgets, "max_context_requests"), 1);
    let (run, _) = fixture.state();
    assert_eq!((run.round, run.context_requests), (2, 0));
}

#[test]
fn the_configuration_file_stays_left_out_after_a_rotation() {
    let fixture = Fixture::new();
    let transcript = fs::read_to_string(fixture.guarded.transcript()).unwrap();
    let without_work: String = transcript
        .lines()
        .filter(|line| !line.contains("\"uuid\":\"w"))
        .map(|line| format!("{}\n", line.replace("\"w3\"", "\"s3\"")))
        .collect();
    fs::write(fixture.guarded.transcript(), without_work).unwrap();
    let action: Value = serde_json::from_str(&fixture.run()).unwrap();
    assert_eq!(action["action"], "DEFINE_SCOPE");
    let run = text(&action["run"]);
    let script = Script {
        directory: fixture.workspace().path(""),
        arguments: Vec::new(),
    };
    let listed = script.run_couch_toss("a", &["scope", "--run", &run]);
    assert_eq!(listed["changed"], json!(["code.txt"]));
    let scope = json!({"goal": "검토", "criteria": ["정확성"], "paths": ["."], "checks": []});
    let input = fixture.workspace().path("scope.json");
    fs::write(&input, scope.to_string()).unwrap();
    let output = fixture
        .workspace()
        .command(env!("CARGO_BIN_EXE_couch-toss"))
        .env("CLAUDE_CODE_SESSION_ID", "a")
        .args(["scope", "--confirm", "--run", &run])
        .stdin(File::open(input).unwrap())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));

    request_rotation(&fixture.guarded.workflow());
    let reviews = [json!({"findings": ["R1"]}), approve(&["R1"])];
    fixture.queue("reviews", &reviews);
    let report = fixture.run();
    assert!(report.contains("결과: COMPLETED"), "{report}");
    assert!(!report.contains("config.yml"), "{report}");
    assert_eq!(fixture.owner().1, 2);
    let workflow = fixture.guarded.workflow();
    for number in [1, 2] {
        let round = workflow.read::<Round>(&round_file(&run, number));
        let manifest = &round.unwrap().unwrap().value.manifests[0];
        assert!(manifest.out_of_scope.is_empty());
        let directory = workflow
            .directory()
            .join(format!("runs/{run}/rounds/{number}"));
        let patch = fs::read_to_string(directory.join(&manifest.artifacts[0].file)).unwrap();
        assert!(patch.contains("code.txt") && !patch.contains("config.yml"));
    }
}

#[test]
fn the_root_session_widens_the_scope_only_while_the_run_is_stopped() {
    let fixture = Fixture::new();
    let late = json!({"nothing": true, "late_kill": true, "late_tokens": FULL});
    fixture.queue("work", &[late, json!({"deny": true})]);
    let output = fixture.run_with_tasks(json!([]));
    assert!(!output.status.success());
    assert_ne!(fixture.owner().0, "a");
    let run = fixture.guarded.latest_run().run_id;
    let scope = json!({"goal": "검토", "criteria": ["정확성"], "paths": ["."], "checks": []});
    let input = fixture.workspace().path("scope.json");
    fs::write(&input, scope.to_string()).unwrap();
    let confirm = || {
        fixture
            .workspace()
            .command(env!("CARGO_BIN_EXE_couch-toss"))
            .env("CLAUDE_CODE_SESSION_ID", "a")
            .args(["scope", "--confirm", "--run", &run])
            .stdin(File::open(&input).unwrap())
            .output()
            .unwrap()
    };
    let open = confirm();
    assert!(!open.status.success());
    assert!(
        stderr(&open).contains("SESSION_RETIRED"),
        "{}",
        stderr(&open)
    );

    fixture.run();
    assert_eq!(fixture.guarded.stop_code(), "BLOCKED_PERMISSION");
    let stopped = confirm();
    assert!(stopped.status.success(), "{}", stderr(&stopped));
    let workflow = fixture.guarded.workflow();
    let file = format!("runs/{run}/scope.json");
    let stored = workflow.read::<Value>(&file).unwrap().unwrap().value;
    assert_eq!(stored["paths"], json!(["."]));
    assert_eq!(stored["leaves_out_config"], json!(false));
}

#[test]
fn a_call_a_hook_refused_with_its_reason_leaves_the_work_to_the_session() {
    const HOOK: &str = "PreToolUse:Bash hook error: [.claude/hooks/guard.sh]: blocked: ask the user before deleting files";
    const PERMISSION: &str =
        "Claude requested permissions to use Bash, but you haven't granted it yet.";
    let fixture = Fixture::new();
    fixture.queue("work", &[json!({"refused": HOOK})]);
    fixture.queue("reviews", &[approve(&[])]);
    let report = fixture.run();
    assert!(report.contains("결과: COMPLETED"), "{report}");

    for step in [
        json!({"refused": PERMISSION}),
        json!({"refused": HOOK, "deny": true}),
    ] {
        let fixture = Fixture::new();
        fixture.queue("work", &[step]);
        let report = fixture.run();
        assert_eq!(
            fixture.guarded.stop_code(),
            "BLOCKED_PERMISSION",
            "{report}"
        );
        assert!(report.contains(DENIED), "{report}");
        assert_eq!(fixture.seen("turns").len(), 1);
    }
}

#[test]
fn a_session_that_continues_work_sees_the_configuration_file() {
    let fixture = Fixture::new();
    fixture.queue("reviews", &[approve(&[])]);
    let report = fixture.run();
    assert!(report.contains("결과: COMPLETED"), "{report}");
    assert!(
        report.contains("범위 밖 변경 .couch/config.yml"),
        "{report}"
    );
    let listed = &fixture.seen("listed")[0]["changed"];
    assert_eq!(*listed, json!([".couch/config.yml", "code.txt"]));
}

#[test]
fn a_rotation_continues_at_its_stored_state() {
    for stored in 1..=5 {
        let fixture = Fixture::new();
        fixture.queue("starts", &[json!({"problem": "kill before transfer"})]);
        fixture.queue("work", &[json!({"deny": true})]);
        fixture.run_with_tasks(json!([]));
        let workflow = fixture.guarded.workflow();
        let file = workflow.read::<Rotations>(ROTATIONS_FILE).unwrap().unwrap();
        let mut rotations = file.value;
        let rotation = &mut rotations.entries[0];
        rotation.states.truncate(stored);
        rotation.states.iter_mut().for_each(|step| step.at = 1);
        if stored < 5 {
            (rotation.starts, rotation.successor) = (0, None);
        }
        if stored < 4 {
            rotation.manifest_sha256 = None;
        }
        let handover = rotation.manifest_sha256.clone();
        workflow
            .write(ROTATIONS_FILE, 1, file.version, rotations)
            .unwrap();

        fixture.run();
        let rotation = fixture.rotations().pop().unwrap();
        assert_eq!(states(&rotation), complete_states(), "{stored}");
        assert!(rotation.states[..stored].iter().all(|step| step.at == 1));
        assert!(rotation.states[stored..].iter().all(|step| step.at > 1));
        assert!(handover.is_none() || rotation.manifest_sha256 == handover);
        assert_eq!(fixture.seen("turns").len(), 1);
        fixture.assert_one_owner();
    }
}

#[test]
fn a_run_after_a_dead_supervisor_counts_the_turn_that_ended_meanwhile() {
    let fixture = Fixture::new();
    let late = json!({"nothing": true, "late_kill": true});
    fixture.queue("work", &[late, json!({"nothing": true})]);
    let output = fixture.run_with_tasks(json!([]));
    assert!(!output.status.success() && output.stdout.is_empty());
    assert_eq!(fixture.guarded.latest_run().turns_without_progress, 0);

    fixture.run();
    let run = fixture.guarded.latest_run();
    assert_eq!(run.outcome, Some(RunOutcome::LimitReached));
    assert_eq!(run.stop.unwrap().code, "max_no_progress_rounds");
    assert_eq!(run.turns_without_progress, 2);
    assert_eq!(fixture.seen("turns").len(), 2);

    let fixture = Fixture::new();
    let late = json!({"nothing": true, "late_kill": true, "late_tokens": FULL});
    fixture.queue("work", &[late, json!({"deny": true})]);
    let output = fixture.run_with_tasks(json!([]));
    assert!(!output.status.success() && output.stdout.is_empty());
    let successor = fixture.owner().0;
    assert_eq!(fixture.rotations().len(), 1);

    fixture.run();
    assert_eq!(fixture.guarded.stop_code(), "BLOCKED_PERMISSION");
    let rotations = fixture.rotations();
    assert_eq!(rotations.len(), 2);
    assert_eq!(rotations[1].request.source_session, successor);
    assert_eq!(rotations[1].request.tokens, Some(FULL));
    assert_eq!(fixture.guarded.latest_run().turns_without_progress, 0);
    fixture.assert_one_owner();
}

#[test]
fn a_run_from_the_retired_session_supervises_the_recorded_successor() {
    let fixture = Fixture::new();
    fixture.queue(
        "work",
        &[json!({"kill": true}), json!({}), json!({"deny": true})],
    );
    let output = fixture.run_with_tasks(json!([]));
    assert!(!output.status.success() && output.stdout.is_empty());
    let successor = fixture.owner();
    assert_eq!(fixture.guarded.latest_run().phase, Phase::Init);

    let report = fixture.run();
    assert_eq!(fixture.guarded.stop_code(), "BLOCKED_PERMISSION");
    assert_eq!(fixture.owner(), successor);
    assert!(report.contains(&successor.0));
    let turns = fixture.seen("turns");
    assert!(
        turns
            .iter()
            .all(|turn| turn["session"] == json!(successor.0))
    );
    let resumed = turns[1]["arguments"].as_array().unwrap();
    assert!(resumed.contains(&json!("--resume")));
    let actions: Vec<_> = turns
        .iter()
        .map(|turn| text(&turn["action"]["action"]))
        .collect();
    assert_eq!(actions, ["DEFINE_SCOPE", "DEFINE_SCOPE", "RUN_CHECKS"]);
    fixture.assert_one_owner();
    let edit = fixture.guarded.input("a", "Edit", json!({}));
    assert_eq!(fixture.guarded.hook(&edit), "");
    let owner = fixture.guarded.workflow().read::<Owner>(OWNER_FILE);
    assert_eq!(owner.unwrap().unwrap().value.active_session, successor.0);
}
