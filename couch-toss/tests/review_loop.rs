#[path = "review_loop/findings.rs"]
mod findings;
#[path = "review_loop/gates.rs"]
mod gates;
#[path = "review_loop/recovery.rs"]
mod recovery;
mod support;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::env;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use couch_handover::model::Error;
use couch_toss::config::{Config, Limits, Rotation};
use couch_toss::ledger::ReviewerStatus;
use couch_toss::protocol::{
    Artifact, ArtifactKind, ContextKind, ContextRequest, ContextStatus, Control, Finding,
    Message as Document, Resolved, ResolvedStatus, ReviewRequest, ReviewResponse, SessionReady,
    Severity, Verdict, Verification, VerificationMethod, VerificationStatus, WorkStatus,
};
use couch_toss::provider::{Chat, Delivery, Label, Labels, Message, Mode, Provider};
use couch_toss::run::{Action, Parts, Step, advance, load_ledger, state_delivery, state_sent_chat};
use couch_toss::store::{
    self, EffectOutcome, JOURNAL_FILE, Journal, Mapping, Phase, Run, RunOutcome, Store, Stored,
    Workflow,
};
use serde_json::{Value, json};
use support::{Workspace, stderr};

const INSIDE: &str = "COUCH_TOSS_TEST_STARTED";
const LABEL: &str = "6.3 Astra Extra High";

fn isolated() -> bool {
    if env::var_os(INSIDE).is_some() {
        return true;
    }
    // libtest gives each test thread its fully qualified module path.
    let thread = std::thread::current();
    let test = thread.name().expect("test name");
    let workspace = Workspace::new();
    let output = workspace
        .command(env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env(INSIDE, "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{test}"
    );
    assert_eq!(workspace.started_programs(), "");
    false
}

#[derive(Clone, Default)]
struct Answer {
    verdict: Option<Verdict>,
    findings: Vec<&'static str>,
    resolved: Vec<(&'static str, ResolvedStatus)>,
    requests: Vec<(ContextKind, &'static str)>,
    uninspected: Vec<ArtifactKind>,
}

#[derive(Clone)]
enum Script {
    Answer(Answer),
    Invalid,
    Replay,
    Outcome(EffectOutcome, Option<&'static str>),
    Late,
    Meanwhile,
    Running,
}

fn approve(resolved: &[(&'static str, ResolvedStatus)]) -> Script {
    Script::Answer(Answer {
        verdict: Some(Verdict::Approve),
        resolved: resolved.to_vec(),
        ..Answer::default()
    })
}

fn find(findings: &[&'static str]) -> Script {
    Script::Answer(Answer {
        verdict: Some(Verdict::ChangesRequested),
        findings: findings.to_vec(),
        ..Answer::default()
    })
}

fn ask(requests: &[(ContextKind, &'static str)]) -> Script {
    Script::Answer(Answer {
        verdict: Some(Verdict::NeedContext),
        requests: requests.to_vec(),
        uninspected: vec![ArtifactKind::DeltaPatch],
        ..Answer::default()
    })
}

struct Sent {
    document: Document,
    chat: Option<String>,
    files: Vec<String>,
    bytes: u64,
}

struct Scripted {
    workflow: Workflow,
    meanwhile: RefCell<Box<dyn Fn()>>,
    scripts: RefCell<VecDeque<Script>>,
    sent: RefCell<Vec<Sent>>,
    artifacts: RefCell<Vec<Artifact>>,
    last_reply: RefCell<String>,
    collected: Cell<u32>,
    unbound_init: Cell<bool>,
}

impl Provider for Scripted {
    fn deliver(&self, message: &Message) -> Delivery {
        let script = match message.mode {
            Mode::Send => self.record(message),
            Mode::Collect => {
                self.collected.set(self.collected.get() + 1);
                self.scripts.borrow_mut().pop_front()
            }
        };
        let chat = message.chat.cloned().map(observe).unwrap_or_else(|| Chat {
            url: format!("https://chatgpt.com/g/g-p-1/c/{}", message.request_id),
            project_name: "Reviews".to_owned(),
            account_label: Some("Test Pro".to_owned()),
        });
        let mut delivery = Delivery {
            sent: EffectOutcome::Done,
            chat: Some(chat),
            labels: labels(),
            reply: None,
            problem: None,
            running_process: None,
        };
        let sent = self.sent.borrow();
        let document = &sent.last().unwrap().document;
        let is_init = matches!(document, Document::SessionInit(_));
        if message.mode == Mode::Send && is_init && self.unbound_init.get() {
            let text = ready(document);
            let path = message
                .directory
                .join(format!("{}-reply.txt", message.request_id));
            fs::write(&path, &text).unwrap();
            self.last_reply.replace(text);
            return Delivery {
                chat: None,
                reply: Some(path),
                problem: Some(Error::source("PROJECT_MISMATCH", "scripted")),
                ..delivery
            };
        }
        let text = match script {
            None => ready(document),
            Some(Script::Answer(answer)) => self.answer(document, &answer),
            Some(Script::Invalid) => "LGTM".to_owned(),
            Some(Script::Replay) => self.last_reply.borrow().clone(),
            Some(Script::Meanwhile) => {
                (self.meanwhile.borrow())();
                self.answer(document, &Answer::default())
            }
            Some(Script::Late) => {
                let file = self.workflow.directory().join(JOURNAL_FILE);
                let mut journal: Stored<Journal> = store::read_json(&file).unwrap().unwrap();
                journal.value.entries.last_mut().unwrap().intended_at -= 60 * 60;
                store::write_json(&file, &journal).unwrap();
                return delivery;
            }
            Some(Script::Running) => {
                return Delivery {
                    running_process: Some(4711),
                    ..Delivery::failed(
                        EffectOutcome::Unknown,
                        Error::source("SEND_UNKNOWN", "scripted"),
                    )
                };
            }
            Some(Script::Outcome(sent, code)) => {
                delivery.sent = sent;
                delivery.problem = code.map(|code| Error::source(code, "scripted"));
                return delivery;
            }
        };
        let name = format!("{}-reply.txt", message.request_id);
        let path = message.directory.join(name);
        fs::write(&path, &text).unwrap();
        self.last_reply.replace(text);
        delivery.reply = Some(path);
        delivery
    }
}

impl Scripted {
    fn record(&self, message: &Message) -> Option<Script> {
        let document = message.text.rsplit_once("Document:\n");
        let document = document.map_or(message.text, |(_, document)| document);
        let document = Document::decode(document).unwrap();
        if !matches!(document, Document::SessionInit(_)) {
            assert_eq!(message.text, document.encode().unwrap());
        }
        let artifacts = match &document {
            Document::ReviewRequest(request) => request.artifacts.clone(),
            Document::ContextResponse(response) => response.artifacts.clone(),
            _ => Vec::new(),
        };
        let files = message.files.iter();
        let is_init = matches!(document, Document::SessionInit(_));
        self.sent.borrow_mut().push(Sent {
            document,
            chat: message.chat.map(|chat| chat.url.clone()),
            files: files
                .clone()
                .map(|file| fs::read_to_string(file).unwrap())
                .collect(),
            bytes: files.map(|file| fs::metadata(file).unwrap().len()).sum(),
        });
        if is_init {
            return None;
        }
        let script = self.scripts.borrow_mut().pop_front().unwrap();
        if !matches!(script, Script::Outcome(EffectOutcome::NotDone, _)) {
            self.artifacts.borrow_mut().extend(artifacts);
        }
        Some(script)
    }

    fn answer(&self, document: &Document, answer: &Answer) -> String {
        let (run_id, round, request_id, snapshot_id) = identity(document);
        let mut verification: Vec<Verification> = Vec::new();
        for artifact in self.artifacts.borrow().iter() {
            if verification
                .iter()
                .any(|row| row.artifact_id == artifact.id)
            {
                continue;
            }
            let (status, method) = match answer.uninspected.contains(&artifact.kind) {
                true => (VerificationStatus::NotInspected, VerificationMethod::None),
                false => (
                    VerificationStatus::Inspected,
                    VerificationMethod::PatchReview,
                ),
            };
            verification.push(Verification {
                artifact_id: artifact.id.clone(),
                status,
                method,
            });
        }
        let findings = answer.findings.iter().map(|id| Finding {
            id: id.to_string(),
            severity: Severity::P1,
            path: "code.txt".to_owned(),
            line: 1,
            issue: format!("{id}, \"결함\""),
            fix: "수정".to_owned(),
        });
        let resolved = answer.resolved.iter().map(|(id, status)| Resolved {
            id: id.to_string(),
            status: *status,
        });
        let requests = answer.requests.iter().enumerate();
        let requests = requests.map(|(index, (kind, target))| ContextRequest {
            id: format!("C{index}"),
            kind: *kind,
            target: target.to_string(),
            reason: "확인".to_owned(),
        });
        let response = ReviewResponse {
            run_id,
            round,
            request_id,
            snapshot_id,
            verdict: answer.verdict.unwrap_or(Verdict::Approve),
            findings: findings.collect(),
            resolved: resolved.collect(),
            requests: requests.collect(),
            verification,
        };
        Document::ReviewResponse(response).encode().unwrap()
    }
}

fn identity(document: &Document) -> (String, u32, String, String) {
    let document = serde_json::to_value(document).unwrap();
    let text = |name: &str| document[name].as_str().unwrap().to_owned();
    let round = document["round"].as_u64().unwrap() as u32;
    (
        text("run_id"),
        round,
        text("request_id"),
        text("snapshot_id"),
    )
}

fn control(document: &Document) -> Option<Control> {
    match document {
        Document::ReviewRequest(request) => request.control.clone(),
        Document::ContextResponse(response) => response.control.clone(),
        other => panic!("{other:?}"),
    }
}

fn ready(document: &Document) -> String {
    let (run_id, round, request_id, snapshot_id) = identity(document);
    let ready = SessionReady {
        run_id,
        round,
        request_id,
        snapshot_id,
    };
    Document::SessionReady(ready).encode().unwrap()
}

fn observe(chat: Chat) -> Chat {
    Chat {
        account_label: chat.account_label.or(Some("Test Pro".to_owned())),
        ..chat
    }
}

fn labels() -> Labels {
    let label = || Label::compare(Some(LABEL.to_owned()), LABEL);
    Labels {
        model: Label::compare(Some("GPT-6.3 Astra".to_owned()), "GPT-6.3 Astra"),
        before_send: label(),
        after_send: label(),
        after_reply: label(),
    }
}

struct Fixture {
    workspace: Workspace,
    store: Store,
    session: &'static str,
    provider: Scripted,
    config: Config,
}

impl Fixture {
    fn new() -> Self {
        let workspace = Workspace::new();
        let root = workspace.repository();
        fs::write(root.join("code.txt"), "old\n").unwrap();
        let lines: String = (1..=20).map(|line| format!("line {line}\n")).collect();
        fs::write(root.join("other.txt"), lines).unwrap();
        fs::write(workspace.path("outside.txt"), "outside\n").unwrap();
        symlink(workspace.path("outside.txt"), root.join("link.txt")).unwrap();
        workspace.git(&["add", "--all"]);
        workspace.git(&["commit", "--quiet", "--message", "base"]);
        fs::write(root.join("code.txt"), "first\n").unwrap();
        workspace.add_program(
            "unit",
            "case \"$(/bin/cat code.txt)\" in *broken*) echo failed; exit 1;; esac\necho passed",
        );
        let store = Store::open(&root).unwrap();
        Self::with(workspace, store, "a")
    }

    fn with(workspace: Workspace, store: Store, session: &'static str) -> Self {
        let workflow = store.find_or_create(session).unwrap();
        Self {
            workspace,
            store,
            session,
            provider: Scripted {
                workflow,
                meanwhile: RefCell::new(Box::new(|| {})),
                scripts: RefCell::default(),
                sent: RefCell::default(),
                artifacts: RefCell::default(),
                last_reply: RefCell::default(),
                collected: Cell::new(0),
                unbound_init: Cell::new(false),
            },
            config: Config {
                version: 1,
                project_url: "https://chatgpt.com/g/g-p-1/project".to_owned(),
                project_name: "Reviews".to_owned(),
                model: "GPT-6.3 Astra".to_owned(),
                effort: "Extra High".to_owned(),
                transport: "browser".to_owned(),
                limits: Limits::default(),
                rotation: Rotation::default(),
            },
        }
    }

    fn workflow(&self) -> &Workflow {
        &self.provider.workflow
    }

    fn drive(&self, scripts: &[Script]) -> (Run, Option<Action>) {
        self.provider
            .scripts
            .borrow_mut()
            .extend(scripts.iter().cloned());
        let admission = self.store.admit(self.workflow(), "chatgpt", 1).unwrap();
        let parts = Parts {
            workflow: self.workflow(),
            generation: 1,
            provider: &self.provider,
            config: &self.config,
        };
        let mut run = admission.run.value.clone();
        let action = loop {
            match advance(&mut run, &parts).unwrap() {
                Step::Continue => {}
                Step::Act(action) => break Some(action),
                Step::Ended => break None,
            }
        };
        let stored = self.workflow().latest_run().unwrap().unwrap().value;
        assert_eq!(stored, run);
        assert!(self.provider.scripts.borrow().is_empty());
        (run, action)
    }

    fn command(&self, arguments: &[&str], input: &Value) -> std::process::Output {
        let path = self.workspace.path("input");
        fs::write(&path, input.to_string()).unwrap();
        self.workspace
            .command(env!("CARGO_BIN_EXE_couch-toss"))
            .env("CLAUDE_CODE_SESSION_ID", self.session)
            .args(arguments)
            .stdin(fs::File::open(path).unwrap())
            .output()
            .unwrap()
    }

    fn succeed(&self, arguments: &[&str], input: &Value) -> String {
        let output = self.command(arguments, input);
        assert!(output.status.success(), "{}", stderr(&output));
        String::from_utf8(output.stdout).unwrap()
    }

    fn run_after_hook(&self) -> String {
        let settings = self.workspace.path("home/.claude/settings.json");
        fs::write(settings, "{\"autoCompactWindow\": 1000000}").unwrap();
        let transcript = self.workspace.path("transcript.jsonl");
        fs::copy("tests/fixtures/sessions/startup.jsonl", &transcript).unwrap();
        let input = json!({
            "session_id": self.session,
            "transcript_path": transcript,
            "cwd": self.workspace.repository(),
            "permission_mode": "default",
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": {"command": "couch-toss run chatgpt"},
            "tool_use_id": "toolu_run",
        });
        assert_eq!(self.succeed(&["hook"], &input), "");
        self.succeed(&["run", "chatgpt"], &Value::Null)
    }

    fn start(&self, checks: &[&str]) -> Run {
        let (run, action) = self.drive(&[]);
        let id = run.run_id.clone();
        assert_eq!(action, Some(Action::DefineScope { run: id }));
        let checks: Vec<_> = checks
            .iter()
            .map(|name| json!({"name": name, "command": [name]}))
            .collect();
        let scope =
            json!({"goal": "검토", "criteria": ["정확성"], "paths": ["."], "checks": checks});
        self.succeed(&["scope", "--confirm", "--run", &run.run_id], &scope);
        run
    }

    fn check(&self) {
        let (run, action) = self.drive(&[]);
        let expected = Action::RunChecks {
            run: run.run_id.clone(),
            checks: vec!["unit".to_owned()],
        };
        assert_eq!(action, Some(expected));
        self.succeed(&["check", "unit", "--run", &run.run_id], &Value::Null);
    }

    fn resolve(&self, run: &Run, finding: &str, status: &str, evidence: &str) {
        let run = ["--run", &run.run_id, "--evidence", evidence];
        let arguments = [&["resolve", finding, status][..], &run].concat();
        self.succeed(&arguments, &Value::Null);
    }

    fn edit(&self, text: &str) {
        fs::write(self.workspace.repository().join("code.txt"), text).unwrap();
    }

    fn change_run(&self, change: impl FnOnce(&mut Run)) {
        let mut stored = self.workflow().latest_run().unwrap().unwrap();
        change(&mut stored.value);
        let file = store::run_file(&stored.value.run_id);
        self.workflow()
            .write(&file, 1, stored.version, stored.value)
            .unwrap();
    }

    fn lose_material(&self, run: &Run) {
        let month = 31 * 24 * 60 * 60;
        self.change_run(|run| {
            *run.ended_at.as_mut().unwrap() -= month;
        });
        let directory = self.workflow().directory().join("runs").join(&run.run_id);
        assert!(directory.join("objects").exists());
        self.store.remove_old_material().unwrap();
        assert!(!directory.join("objects").exists() && !directory.join("rounds/1").exists());
    }

    fn requests(&self) -> Vec<ReviewRequest> {
        let sent = self.provider.sent.borrow();
        let requests = sent.iter().filter_map(|sent| match &sent.document {
            Document::ReviewRequest(request) => Some(request.clone()),
            _ => None,
        });
        requests.collect()
    }

    fn sends(&self) -> usize {
        self.provider.sent.borrow().len()
    }

    fn chat(&self) -> String {
        let mapping = self
            .workflow()
            .read::<Mapping>(&store::mapping_file("chatgpt"));
        mapping.unwrap().unwrap().value.chat_url
    }

    fn git_state(&self) -> (Vec<u8>, String) {
        let git = self.workspace.repository().join(".git");
        let output = self
            .workspace
            .command(self.workspace.path("bin/git"))
            .args(["for-each-ref"])
            .output()
            .unwrap();
        let refs = String::from_utf8(output.stdout).unwrap();
        let head = fs::read_to_string(git.join("HEAD")).unwrap();
        let config = fs::read_to_string(git.join("config")).unwrap();
        (
            fs::read(git.join("index")).unwrap(),
            format!("{refs}{head}{config}"),
        )
    }
}

fn limit(run: &Run) -> &str {
    assert_eq!(run.outcome, Some(RunOutcome::LimitReached));
    &run.stop.as_ref().unwrap().code
}

fn stop_code(run: &Run) -> (RunOutcome, &str) {
    (run.outcome.unwrap(), &run.stop.as_ref().unwrap().code)
}
