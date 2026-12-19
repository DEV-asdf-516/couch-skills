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

fn isolated(test: &str) -> bool {
    if env::var_os(INSIDE).is_some() {
        return true;
    }
    let workspace = Workspace::new();
    let output = workspace
        .command(env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env(INSIDE, "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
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

#[test]
fn two_findings_are_fixed_and_approved_with_a_delta() {
    if !isolated("two_findings_are_fixed_and_approved_with_a_delta") {
        return;
    }
    let fixture = Fixture::new();
    let git = fixture.git_state();
    fixture.start(&["unit"]);
    fixture.check();
    let (run, action) = fixture.drive(&[find(&["R01", "R02"])]);
    let Some(Action::VerifyFindings {
        findings,
        ledger,
        due,
        ..
    }) = action
    else {
        panic!("{action:?}");
    };
    assert_eq!(findings, ["R01", "R02"]);
    assert!(fs::read_to_string(ledger).unwrap().contains("R02"));
    let rows = load_ledger(fixture.workflow(), &run.run_id).unwrap();
    let rows_due: Vec<_> = rows.findings().iter().map(|row| row.due()).collect();
    assert_eq!(due, rows_due);

    fixture.edit("second\n");
    fixture.resolve(&run, "R01", "FIXED", "code.txt:1");
    let (_, action) = fixture.drive(&[]);
    let Some(Action::VerifyFindings {
        findings,
        ledger,
        due,
        ..
    }) = action.clone()
    else {
        panic!("{action:?}");
    };
    assert_eq!(findings, ["R02"]);
    assert!(ledger.exists());
    let rows = load_ledger(fixture.workflow(), &run.run_id).unwrap();
    assert_eq!(due, [rows.find("R02").unwrap().due()]);
    assert_eq!(
        rows.find("R01").unwrap().work_status,
        Some(WorkStatus::Fixed)
    );
    let shown = serde_json::to_value(&action).unwrap();
    assert_eq!(shown["due"][0]["id"], "R02");
    assert_eq!(shown["due"].as_array().unwrap().len(), 1);
    let row = shown["due"][0].as_object().unwrap();
    for absent in ["status", "evidence", "work_status", "work_round"] {
        assert!(!row.contains_key(absent), "{absent}");
    }
    assert!(shown["findings"].is_array() && shown["ledger"].is_string());
    fixture.resolve(&run, "R02", "FIXED", "code.txt:1");
    fixture.check();
    let resolved = [
        ("R01", ResolvedStatus::Resolved),
        ("R02", ResolvedStatus::Resolved),
    ];
    let (run, action) = fixture.drive(&[approve(&resolved)]);
    assert_eq!((run.outcome, action), (Some(RunOutcome::Completed), None));
    assert_eq!(run.round, 2);

    let requests = fixture.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].artifacts[0].kind, ArtifactKind::FullPatch);
    assert_eq!(requests[0].goal.as_deref(), Some("검토"));
    let second = &requests[1];
    let kinds: Vec<_> = second.artifacts.iter().map(|one| one.kind).collect();
    assert_eq!(kinds, [ArtifactKind::DeltaPatch]);
    assert_eq!((&second.goal, second.scope.len()), (&None, 0));
    assert_eq!(
        second.previous_snapshot_id.as_ref(),
        Some(&requests[0].snapshot_id)
    );
    let statuses: Vec<_> = second.resolutions.iter().map(|one| one.status).collect();
    assert_eq!(statuses, [WorkStatus::Fixed, WorkStatus::Fixed]);
    let sent = fixture.provider.sent.borrow();
    assert_eq!(sent.len(), 3);
    let delta = &sent[2].files;
    assert!(delta[0].contains("-first\n+second") && !delta[0].contains("old"));
    assert!(
        sent[1..]
            .iter()
            .all(|one| one.chat.as_ref() == Some(&fixture.chat()))
    );
    assert_eq!(fixture.git_state(), git);
}

#[test]
fn a_disputed_finding_closes_only_when_the_reviewer_withdraws_it() {
    if !isolated("a_disputed_finding_closes_only_when_the_reviewer_withdraws_it") {
        return;
    }
    let fixture = Fixture::new();
    fixture.start(&[]);
    let (run, _) = fixture.drive(&[find(&["R01"])]);
    fixture.resolve(&run, "R01", "DISPUTED", "호출자가 이미 검사한다");
    let status = || {
        let ledger = load_ledger(fixture.workflow(), &run.run_id).unwrap();
        ledger.find("R01").unwrap().status
    };
    assert_eq!(status(), ReviewerStatus::Open);
    let (run, _) = fixture.drive(&[approve(&[("R01", ResolvedStatus::Withdrawn)])]);
    assert_eq!(run.outcome, Some(RunOutcome::Completed));
    assert_eq!(status(), ReviewerStatus::Withdrawn);
    assert!(fixture.requests()[1].artifacts.is_empty());
    let output = fixture.command(
        &[
            "resolve",
            "R01",
            "FIXED",
            "--run",
            &run.run_id,
            "--evidence",
            "x",
        ],
        &Value::Null,
    );
    assert!(stderr(&output).starts_with("error[RUN_NOT_FOUND]"));
}

#[test]
fn requested_context_stays_in_the_round_and_the_reviewed_state() {
    if !isolated("requested_context_stays_in_the_round_and_the_reviewed_state") {
        return;
    }
    let fixture = Fixture::new();
    fixture.start(&[]);
    let (run, _) = fixture.drive(&[find(&["R01"])]);
    fixture.edit("second\n");
    fixture.resolve(&run, "R01", "FIXED", "code.txt:1");
    let range = (ContextKind::FileRange, "other.txt:3-4");
    let (run, _) = fixture.drive(&[
        ask(&[
            range,
            (ContextKind::File, "../outside.txt"),
            (ContextKind::File, "link.txt"),
            (ContextKind::File, "code.txt"),
        ]),
        ask(&[range]),
        ask(&[(ContextKind::FullPatch, "all")]),
        Script::Answer(Answer {
            verdict: Some(Verdict::Approve),
            resolved: vec![("R01", ResolvedStatus::Resolved)],
            uninspected: vec![ArtifactKind::DeltaPatch],
            ..Answer::default()
        }),
    ]);
    assert_eq!(run.outcome, Some(RunOutcome::Completed));
    assert_eq!((run.round, run.context_requests), (2, 3));

    let sent = fixture.provider.sent.borrow();
    let mut previous = fixture.requests()[1].request_id.clone();
    let mut answers = Vec::new();
    for one in &sent[3..] {
        let Document::ContextResponse(answer) = &one.document else {
            panic!("{:?}", one.document);
        };
        assert_eq!((answer.round, &answer.previous_request_id), (2, &previous));
        assert_eq!(one.chat, Some(fixture.chat()));
        previous.clone_from(&answer.request_id);
        answers.push((answer, &one.files));
    }
    let statuses: Vec<_> = answers[0].0.items.iter().map(|item| item.status).collect();
    use ContextStatus::{AlreadyDelivered, Provided, Refused};
    assert_eq!(statuses, [Provided, Refused, Refused, Provided]);
    assert_eq!(answers[0].1, &["line 3\nline 4\n", "second\n"]);
    assert_eq!(answers[1].0.items[0].status, AlreadyDelivered);
    assert!(answers[1].1.is_empty());
    assert!(answers[2].1[0].contains("-old\n+second"));
    assert_eq!(answers[2].0.findings[0].id, "R01");
}

#[test]
fn a_file_that_is_edited_during_the_review_is_answered_from_the_reviewed_state() {
    if !isolated("a_file_that_is_edited_during_the_review_is_answered_from_the_reviewed_state") {
        return;
    }
    let mut fixture = Fixture::new();
    fixture.start(&[]);
    fixture.config.limits.max_context_requests = 0;
    let request = ask(&[(ContextKind::File, "code.txt")]);
    let (run, _) = fixture.drive(&[request]);
    assert_eq!(limit(&run), "max_context_requests");
    fixture.edit("edited later\n");
    fixture.config.limits.max_context_requests = 1;
    fixture.drive(&[find(&["R01"])]);
    let sent = fixture.provider.sent.borrow();
    assert_eq!(sent.last().unwrap().files, ["first\n"]);
}

#[test]
fn approval_needs_the_inspection_of_all_required_data() {
    if !isolated("approval_needs_the_inspection_of_all_required_data") {
        return;
    }
    let mut fixture = Fixture::new();
    let data: String = (0..3000)
        .map(|index| format!("{{\"run\":{index}}}\n"))
        .collect();
    let path = fixture.workspace.repository().join("measured.json");
    fs::write(path, &data).unwrap();
    fixture.config.limits.max_message_bytes = 30_000;
    fixture.start(&[]);
    let code_only = approve(&[]);
    let (run, _) = fixture.drive(&[code_only, Script::Invalid, approve(&[])]);
    assert_eq!(run.outcome, Some(RunOutcome::Completed));
    assert_eq!((run.round, run.format_corrections), (1, 0));
    let sent = fixture.provider.sent.borrow();
    assert!(sent.iter().all(|one| one.bytes <= 30_000));
    assert!(matches!(sent[1].document, Document::ReviewRequest(_)));
    let parts: Vec<_> = sent[1..].iter().map(|one| control(&one.document)).collect();
    let expected = [1, 2, 3].map(|part| Some(Control::MoreParts { part, parts: 3 }));
    assert_eq!(parts, expected);
    assert!(sent[1].files[0].contains("+first"));
    let files = sent[1..].iter().flat_map(|one| &one.files);
    let delivered: String = files.skip(1).cloned().collect();
    assert_eq!(delivered, data);
    drop(sent);

    let fixture = Fixture::new();
    let path = fixture.workspace.repository().join("measured.json");
    fs::write(path, &data).unwrap();
    let mut fixture = fixture;
    fixture.config.limits.max_message_bytes = data.len() as u64 + 1_000;
    fixture.start(&[]);
    let uninspected = Script::Answer(Answer {
        uninspected: vec![ArtifactKind::Data],
        ..Answer::default()
    });
    let (run, _) = fixture.drive(&[uninspected.clone(), uninspected, approve(&[])]);
    assert_eq!(run.outcome, Some(RunOutcome::Completed));
    assert_eq!((run.round, run.format_corrections), (1, 2));
    let sent = fixture.provider.sent.borrow();
    let controls: Vec<_> = sent[1..].iter().map(|one| control(&one.document)).collect();
    let error = "APPROVED_WITHOUT_INSPECTION".to_owned();
    let correction = Some(Control::FormatCorrection { error });
    assert_eq!(controls, [None, correction.clone(), correction]);
}

#[test]
fn each_limit_ends_the_run_with_its_counter() {
    if !isolated("each_limit_ends_the_run_with_its_counter") {
        return;
    }
    let mut fixture = Fixture::new();
    fixture.start(&[]);
    fixture.config.limits.max_format_corrections = 1;
    let (run, _) = fixture.drive(&[Script::Invalid, Script::Invalid]);
    assert_eq!(limit(&run), "max_format_corrections");
    let sends = fixture.sends();
    let (again, _) = fixture.drive(&[]);
    assert_eq!(limit(&again), "max_format_corrections");
    assert_eq!((again.run_id, fixture.sends()), (run.run_id, sends));

    fixture.config.limits.max_format_corrections = 2;
    fixture.config.limits.max_context_requests = 1;
    let request = ask(&[(ContextKind::File, "code.txt")]);
    let (run, _) = fixture.drive(&[request.clone(), request]);
    assert_eq!(limit(&run), "max_context_requests");
    assert_eq!((run.format_corrections, run.context_requests), (2, 1));

    fixture.config.limits.max_context_requests = 2;
    let (run, action) = fixture.drive(&[find(&["R01"])]);
    assert!(matches!(action, Some(Action::VerifyFindings { .. })));
    fixture.resolve(&run, "R01", "DISPUTED", "근거");
    let (run, _) = fixture.drive(&[find(&["R01"])]);
    assert_eq!(run.outcome, None);
    let sends = fixture.sends();

    fixture.resolve(&run, "R01", "DISPUTED", "근거, 2차 판정과 같다");
    let (run, action) = fixture.drive(&[]);
    assert!(matches!(action, Some(Action::VerifyFindings { .. })));
    assert_eq!((run.no_progress_rounds, run.round), (1, 2));
    let (run, _) = fixture.drive(&[]);
    assert_eq!(limit(&run), "max_no_progress_rounds");
    assert_eq!(fixture.sends(), sends);

    fixture.edit("second\n");
    let (next, _) = fixture.drive(&[find(&["R01"])]);
    assert_eq!(next.run_id, run.run_id);
    assert_eq!((next.round, next.no_progress_rounds), (3, 0));

    let fixture = Fixture::new();
    fixture.start(&[]);
    let (run, _) = fixture.drive(&[Script::Late, Script::Outcome(EffectOutcome::Done, None)]);
    assert_eq!(limit(&run), "max_reply_minutes");
    let sends = fixture.sends();
    let (again, _) = fixture.drive(&[]);
    assert_eq!((again.run_id, fixture.sends()), (run.run_id, sends));
}

#[test]
fn a_reply_collected_after_the_reply_limit_completes_without_a_second_send() {
    if !isolated("a_reply_collected_after_the_reply_limit_completes_without_a_second_send") {
        return;
    }
    let fixture = Fixture::new();
    fixture.start(&[]);
    let (run, _) = fixture.drive(&[Script::Late, Script::Outcome(EffectOutcome::Done, None)]);
    assert_eq!(limit(&run), "max_reply_minutes");
    let journal = fixture.workflow().journal().unwrap().value;
    let request_id = journal.entries.last().unwrap().id.clone();
    let message = &run.stop.as_ref().unwrap().message;
    assert!(message.contains(&format!("--sent {request_id}")));
    let sends = fixture.sends();

    state_delivery(fixture.workflow(), 1, &request_id, true).unwrap();
    let (done, _) = fixture.drive(&[approve(&[])]);
    assert_eq!(done.outcome, Some(RunOutcome::Completed));
    assert_eq!((done.run_id, fixture.sends()), (run.run_id, sends));
}

#[test]
fn the_gate_refuses_changed_code_replayed_approvals_and_failed_checks() {
    if !isolated("the_gate_refuses_changed_code_replayed_approvals_and_failed_checks") {
        return;
    }
    let fixture = Fixture::new();
    let git = fixture.git_state();
    fixture.start(&["unit"]);
    fixture.check();
    let file = fixture.workspace.repository().join("code.txt");
    *fixture.provider.meanwhile.borrow_mut() =
        Box::new(move || fs::write(&file, "broken\n").unwrap());
    let (run, action) = fixture.drive(&[Script::Meanwhile]);
    assert!(matches!(action, Some(Action::RunChecks { .. })));
    assert_eq!((run.outcome, run.phase), (None, Phase::Testing));
    fixture.succeed(&["check", "unit", "--run", &run.run_id], &Value::Null);

    let (run, _) = fixture.drive(&[Script::Replay, approve(&[]), approve(&[])]);
    assert_eq!(limit(&run), "max_format_corrections");
    let request = &fixture.requests()[1];
    let kinds: Vec<_> = request.artifacts.iter().map(|one| one.kind).collect();
    assert_eq!(kinds, [ArtifactKind::DeltaPatch, ArtifactKind::TestLog]);
    let sent = fixture.provider.sent.borrow();
    let corrections = sent.iter().filter(|one| {
        matches!(&one.document, Document::ContextResponse(answer) if answer.artifacts.is_empty())
    });
    assert_eq!(corrections.count(), 2);
    assert_eq!(fixture.git_state(), git);
}

#[test]
fn a_check_that_fails_after_the_approval_keeps_the_run_open() {
    if !isolated("a_check_that_fails_after_the_approval_keeps_the_run_open") {
        return;
    }
    let fixture = Fixture::new();
    let run = fixture.start(&["unit"]);
    fixture.check();
    let mut command = fixture.workspace.command(env!("CARGO_BIN_EXE_couch-toss"));
    command
        .env("CLAUDE_CODE_SESSION_ID", "a")
        .args(["check", "unit", "--run", &run.run_id]);
    let command = RefCell::new(command);
    let program = fixture.workspace.path("bin/unit");
    *fixture.provider.meanwhile.borrow_mut() = Box::new(move || {
        fs::write(&program, "#!/bin/sh\necho flaky; exit 1\n").unwrap();
        assert!(command.borrow_mut().status().unwrap().success());
    });
    let (run, _) = fixture.drive(&[Script::Meanwhile, find(&["R01"])]);
    assert_eq!((run.outcome, run.round), (None, 2));
}

#[test]
fn a_new_run_reuses_the_chat_and_an_independent_session_gets_its_own() {
    if !isolated("a_new_run_reuses_the_chat_and_an_independent_session_gets_its_own") {
        return;
    }
    let fixture = Fixture::new();
    fixture.start(&[]);
    let (run, _) = fixture.drive(&[find(&["R01"])]);
    fixture.edit("second\n");
    fixture.resolve(&run, "R01", "FIXED", "code.txt:1");
    let (run, _) = fixture.drive(&[find(&["R01"])]);
    fixture.edit("third\n");
    fixture.resolve(&run, "R01", "FIXED", "code.txt:1");
    let (first, _) = fixture.drive(&[approve(&[("R01", ResolvedStatus::Resolved)])]);
    assert_eq!(
        (first.outcome, first.round),
        (Some(RunOutcome::Completed), 3)
    );
    let chat = fixture.chat();

    fixture.provider.artifacts.borrow_mut().clear();
    fixture.start(&[]);
    let (second, _) = fixture.drive(&[approve(&[])]);
    assert_eq!(second.outcome, Some(RunOutcome::Completed));
    assert_ne!(second.run_id, first.run_id);
    assert_eq!(fixture.chat(), chat);
    let sent = fixture.provider.sent.borrow();
    let inits = sent
        .iter()
        .filter(|one| matches!(one.document, Document::SessionInit(_)));
    assert_eq!(inits.count(), 1);
    assert_eq!(sent.last().unwrap().chat.as_ref(), Some(&chat));
    drop(sent);

    let workflow = fixture.workflow().id().to_owned();
    let other = Fixture::with(fixture.workspace, fixture.store, "b");
    other.start(&[]);
    other.drive(&[approve(&[])]);
    assert_ne!(other.workflow().id(), workflow);
    assert_ne!(other.chat(), chat);
}

#[test]
fn an_unknown_send_blocks_until_the_user_states_its_outcome() {
    if !isolated("an_unknown_send_blocks_until_the_user_states_its_outcome") {
        return;
    }
    let unknown = Script::Outcome(EffectOutcome::Unknown, Some("SEND_UNKNOWN"));
    for was_sent in [true, false] {
        let fixture = Fixture::new();
        fixture.start(&[]);
        let (run, _) = fixture.drive(&[unknown.clone(), unknown.clone()]);
        assert_eq!(stop_code(&run), (RunOutcome::Blocked, "SEND_UNKNOWN"));
        let sends = fixture.sends();
        let (again, _) = fixture.drive(&[]);
        assert_eq!(stop_code(&again), (RunOutcome::Blocked, "SEND_UNKNOWN"));
        assert_eq!((&again.run_id, fixture.sends()), (&run.run_id, sends));

        let request_id = run.request_id.unwrap();
        state_delivery(fixture.workflow(), 1, &request_id, was_sent).unwrap();
        let error = state_delivery(fixture.workflow(), 1, &request_id, false).unwrap_err();
        assert_eq!(error.code, "DELIVERY_KNOWN");
        let (done, _) = fixture.drive(&[approve(&[])]);
        assert_eq!(done.outcome, Some(RunOutcome::Completed));
        assert_eq!(done.run_id, again.run_id);
        assert_eq!(fixture.sends() - sends, usize::from(!was_sent));
        assert_eq!(done.request_id, Some(request_id));
    }
}

#[test]
fn a_browser_process_that_may_still_run_is_named_in_the_report() {
    if !isolated("a_browser_process_that_may_still_run_is_named_in_the_report") {
        return;
    }
    let fixture = Fixture::new();
    fixture.start(&[]);
    let (run, _) = fixture.drive(&[Script::Running]);
    assert_eq!(stop_code(&run), (RunOutcome::Blocked, "SEND_UNKNOWN"));
    assert_eq!(fixture.provider.collected.get(), 0);
    let report = fixture.succeed(&["status"], &Value::Null);
    assert!(
        report.contains("4711") && report.contains("메시지 미측정"),
        "{report}"
    );
}

#[test]
fn a_run_ends_only_when_nothing_is_left_to_correct() {
    if !isolated("a_run_ends_only_when_nothing_is_left_to_correct") {
        return;
    }
    let fixture = Fixture::new();
    fixture.start(&[]);
    let names: Vec<&'static str> = (1..=11).map(|round| &*format!("R{round}").leak()).collect();
    let mut resolved = Vec::new();
    for (index, name) in names.iter().enumerate() {
        let request = ask(&[(ContextKind::File, "other.txt")]);
        let found = Script::Answer(Answer {
            verdict: Some(Verdict::ChangesRequested),
            findings: vec![name],
            resolved: std::mem::take(&mut resolved),
            ..Answer::default()
        });
        let (run, action) = fixture.drive(&[request, found]);
        assert!(matches!(action, Some(Action::VerifyFindings { .. })));
        assert_eq!((run.round, run.context_requests), (index as u32 + 1, 1));
        fixture.edit(&format!("version {index}\n"));
        fixture.resolve(&run, name, "FIXED", "code.txt:1");
        resolved.push((*name, ResolvedStatus::Resolved));
        let mut journal = fixture.workflow().journal().unwrap();
        for entry in &mut journal.value.entries {
            entry.intended_at -= 13 * 60 * 60;
        }
        fixture
            .workflow()
            .write(JOURNAL_FILE, 1, journal.version, journal.value)
            .unwrap();
    }
    let (run, _) = fixture.drive(&[approve(&resolved)]);
    assert_eq!(run.outcome, Some(RunOutcome::Completed));
    assert_eq!((run.round, run.context_requests), (12, 0));
}

#[test]
fn an_old_interrupted_run_continues_without_its_large_files() {
    if !isolated("an_old_interrupted_run_continues_without_its_large_files") {
        return;
    }
    let fixture = Fixture::new();
    fixture.start(&[]);
    let (run, _) = fixture.drive(&[find(&["R01"])]);
    fixture.succeed(&["stop"], &Value::Null);
    fixture.lose_material(&run);
    let (again, action) = fixture.drive(&[]);
    assert_eq!((&again.run_id, again.round), (&run.run_id, 1));
    assert!(matches!(action, Some(Action::VerifyFindings { findings, .. }) if findings == ["R01"]));
    fixture.edit("second\n");
    fixture.resolve(&run, "R01", "FIXED", "code.txt:1");
    let (done, _) = fixture.drive(&[approve(&[("R01", ResolvedStatus::Resolved)])]);
    assert_eq!((done.outcome, done.round), (Some(RunOutcome::Completed), 2));
    let second = &fixture.requests()[1];
    assert_eq!(second.artifacts[0].kind, ArtifactKind::FullPatch);
    assert_eq!(second.resolutions[0].id, "R01");

    let blocked = Script::Outcome(EffectOutcome::NotDone, Some("BLOCKED_TRANSPORT"));
    let fixture = Fixture::new();
    fixture.start(&[]);
    let (run, _) = fixture.drive(&[blocked]);
    fixture.lose_material(&run);
    let (done, _) = fixture.drive(&[approve(&[])]);
    assert_eq!(done.run_id, run.run_id);
    assert_eq!((done.outcome, done.round), (Some(RunOutcome::Completed), 1));
}

#[test]
fn a_request_that_was_not_sent_is_rebuilt_when_the_code_changed() {
    if !isolated("a_request_that_was_not_sent_is_rebuilt_when_the_code_changed") {
        return;
    }
    let fixture = Fixture::new();
    fixture.start(&[]);
    let blocked = Script::Outcome(EffectOutcome::NotDone, Some("BLOCKED_TRANSPORT"));
    let (run, _) = fixture.drive(&[blocked]);
    assert_eq!(stop_code(&run), (RunOutcome::Blocked, "BLOCKED_TRANSPORT"));
    fixture.edit("second\n");
    let (run, _) = fixture.drive(&[approve(&[])]);
    assert_eq!((run.outcome, run.round), (Some(RunOutcome::Completed), 1));
    let sent = fixture.provider.sent.borrow();
    assert!(sent.last().unwrap().files[0].contains("+second"));
}

#[test]
fn a_rejected_label_ends_the_run_and_the_next_call_starts_a_new_one() {
    if !isolated("a_rejected_label_ends_the_run_and_the_next_call_starts_a_new_one") {
        return;
    }
    let fixture = Fixture::new();
    fixture.start(&[]);
    let changed = Script::Outcome(EffectOutcome::Done, Some("MODEL_NOT_VERIFIED"));
    let (run, _) = fixture.drive(&[changed]);
    assert_eq!(stop_code(&run), (RunOutcome::Failed, "MODEL_NOT_VERIFIED"));
    let chat = fixture.chat();
    let next = fixture.start(&[]);
    assert_ne!(next.run_id, run.run_id);
    assert_eq!(fixture.chat(), chat);
}

#[test]
fn a_stop_during_the_wait_pauses_the_run_and_keeps_the_reply() {
    if !isolated("a_stop_during_the_wait_pauses_the_run_and_keeps_the_reply") {
        return;
    }
    let fixture = Fixture::new();
    fixture.start(&[]);
    let mut command = fixture.workspace.command(env!("CARGO_BIN_EXE_couch-toss"));
    command.env("CLAUDE_CODE_SESSION_ID", "a").arg("stop");
    let command = RefCell::new(command);
    *fixture.provider.meanwhile.borrow_mut() = Box::new(move || {
        assert!(command.borrow_mut().status().unwrap().success());
    });
    let (run, _) = fixture.drive(&[Script::Meanwhile]);
    assert_eq!(stop_code(&run), (RunOutcome::Paused, "STOPPED_BY_USER"));
    let sends = fixture.sends();
    let (next, _) = fixture.drive(&[]);
    assert_eq!(next.run_id, run.run_id);
    assert_eq!(next.outcome, Some(RunOutcome::Completed));
    assert_eq!(fixture.sends(), sends);
    assert_eq!(fixture.provider.collected.get(), 0);
}

#[test]
fn the_run_command_prints_one_action_or_the_report() {
    let fixture = Fixture::new();
    let code = |arguments: &[&str]| {
        let output = fixture.command(arguments, &Value::Null);
        assert!(output.stdout.is_empty());
        stderr(&output).split(':').next().unwrap().to_owned()
    };
    assert_eq!(code(&["run", "codex"]), "error[PROVIDER_NOT_IMPLEMENTED]");
    assert_eq!(code(&["run", "chatgpt"]), "error[CONFIG_NOT_FOUND]");
    let project = ["--project-url", &fixture.config.project_url];
    let name = ["--project-name", "Reviews"];
    let setup = [&["setup", "chatgpt"][..], &project, &name].concat();
    fixture.succeed(&setup, &Value::Null);
    assert_eq!(code(&["run", "chatgpt"]), "error[TERMS_RISK_NOT_ACCEPTED]");
    assert_eq!(code(&["status"]), "error[RUN_NOT_FOUND]");
    fixture.succeed(&["setup", "chatgpt", "--accept-terms-risk"], &Value::Null);

    let action = fixture.run_after_hook();
    assert_eq!(action.lines().count(), 1);
    let action: Value = serde_json::from_str(&action).unwrap();
    assert_eq!(action["action"], "DEFINE_SCOPE");
    let run = action["run"].as_str().unwrap().to_owned();
    let status = fixture.succeed(&["status"], &Value::Null);
    assert!(status.starts_with("결과: 진행 중 (ENTRY_READY)\n"));
    let report = fixture.succeed(&["stop"], &Value::Null);
    assert!(report.starts_with("결과: PAUSED\n"), "{report}");
    assert_eq!(report, fixture.succeed(&["status"], &Value::Null));
    assert_eq!(code(&["stop"]), "error[RUN_NOT_FOUND]");

    let again = fixture.run_after_hook();
    assert!(again.contains(&run));
    let invalid = ["resolve", "R01", "DONE", "--run", &run, "--evidence", "x"];
    assert!(code(&invalid).starts_with("error[USAGE]"));
    let early = ["resolve", "R01", "FIXED", "--run", &run, "--evidence", "x"];
    assert_eq!(code(&early), "error[NO_FINDING_DUE]");
    assert_eq!(fixture.workspace.started_programs(), "");

    let scope = json!({"goal": "검토", "criteria": ["정확성"], "paths": ["."], "checks": []});
    fixture.succeed(&["scope", "--confirm", "--run", &run], &scope);
    let report = fixture.run_after_hook();
    assert!(report.starts_with("결과: BLOCKED\n"), "{report}");
    assert!(report.contains("SEND_UNKNOWN"), "{report}");
    let saved: PathBuf = fixture.workflow().directory().join("runs").join(&run);
    let saved = fs::read_to_string(saved.join("report.txt")).unwrap();
    assert_eq!(saved, report);
}

fn inits(fixture: &Fixture) -> usize {
    let sent = fixture.provider.sent.borrow();
    let inits = sent
        .iter()
        .filter(|one| matches!(one.document, Document::SessionInit(_)));
    inits.count()
}

#[test]
fn a_sent_first_message_without_a_recorded_chat_continues_in_the_chat_the_user_names() {
    if !isolated(
        "a_sent_first_message_without_a_recorded_chat_continues_in_the_chat_the_user_names",
    ) {
        return;
    }
    let fixture = Fixture::new();
    fixture.start(&[]);
    fixture.provider.unbound_init.set(true);
    let (run, _) = fixture.drive(&[]);
    assert_eq!(stop_code(&run), (RunOutcome::Blocked, "PROJECT_MISMATCH"));
    fixture.provider.unbound_init.set(false);
    let (again, _) = fixture.drive(&[]);
    assert_eq!(
        stop_code(&again),
        (RunOutcome::Blocked, "CHAT_NOT_RECORDED")
    );
    assert_eq!(again.run_id, run.run_id);
    let init = fixture.workflow().journal().unwrap().value.entries[0]
        .id
        .clone();
    let error = state_delivery(fixture.workflow(), 1, &init, true).unwrap_err();
    assert_eq!(error.code, "CHAT_NOT_RECORDED");
    assert!(
        error.message.contains(&format!("--sent {init} --chat")),
        "{error}"
    );

    let named = "https://chatgpt.com/g/g-p-1/c/named";
    state_sent_chat(fixture.workflow(), 1, &init, named).unwrap();
    let (done, _) = fixture.drive(&[Script::Replay, approve(&[])]);
    assert_eq!(done.outcome, Some(RunOutcome::Completed));
    assert_eq!(done.run_id, run.run_id);
    assert_eq!(fixture.chat(), named);
    assert_eq!(inits(&fixture), 1);
    assert_eq!(fixture.provider.collected.get(), 1);
    let sent = fixture.provider.sent.borrow();
    assert_eq!(sent.last().unwrap().chat.as_deref(), Some(named));
}

#[test]
fn a_discarded_run_lets_the_next_run_start_a_new_review() {
    if !isolated("a_discarded_run_lets_the_next_run_start_a_new_review") {
        return;
    }
    let code = |fixture: &Fixture, arguments: &[&str]| {
        let output = fixture.command(arguments, &Value::Null);
        assert!(!output.status.success());
        stderr(&output).split(':').next().unwrap().to_owned()
    };
    let discard = |fixture: &Fixture| {
        assert_eq!(code(fixture, &["stop"]), "error[RUN_NOT_FOUND]");
        let report = fixture.succeed(&["stop", "--discard"], &Value::Null);
        assert!(report.starts_with("결과: DISCARDED\n"), "{report}");
        assert!(report.contains("DISCARDED_BY_USER"), "{report}");
        assert_eq!(
            code(fixture, &["stop", "--discard"]),
            "error[RUN_NOT_FOUND]"
        );
    };

    let fixture = Fixture::new();
    fixture.start(&[]);
    fixture.provider.unbound_init.set(true);
    let (first, _) = fixture.drive(&[]);
    assert_eq!(stop_code(&first), (RunOutcome::Blocked, "PROJECT_MISMATCH"));
    fixture.provider.unbound_init.set(false);
    let (first, _) = fixture.drive(&[]);
    assert_eq!(
        stop_code(&first),
        (RunOutcome::Blocked, "CHAT_NOT_RECORDED")
    );
    discard(&fixture);
    let next = fixture.start(&[]);
    assert_ne!(next.run_id, first.run_id);
    let (done, _) = fixture.drive(&[approve(&[])]);
    assert_eq!(
        (&done.run_id, done.outcome),
        (&next.run_id, Some(RunOutcome::Completed))
    );
    assert_eq!(inits(&fixture), 2);
    let chat = fixture.chat();
    let sends = fixture.sends();

    let unknown = Script::Outcome(EffectOutcome::Unknown, Some("SEND_UNKNOWN"));
    assert_ne!(fixture.start(&[]).run_id, done.run_id);
    let (blocked, _) = fixture.drive(&[unknown.clone(), unknown]);
    assert_eq!(stop_code(&blocked), (RunOutcome::Blocked, "SEND_UNKNOWN"));
    discard(&fixture);
    fixture.start(&[]);
    let (done, _) = fixture.drive(&[approve(&[])]);
    assert_eq!(done.outcome, Some(RunOutcome::Completed));
    assert_eq!(fixture.chat(), chat);
    assert_eq!((fixture.sends(), inits(&fixture)), (sends + 2, 2));

    fixture.start(&[]);
    let (running, _) = fixture.drive(&[Script::Running]);
    assert_eq!(stop_code(&running), (RunOutcome::Blocked, "SEND_UNKNOWN"));
    let output = fixture.command(&["stop", "--discard"], &Value::Null);
    assert!(stderr(&output).contains("4711"), "{}", stderr(&output));
    let request_id = running.request_id.unwrap();
    state_delivery(fixture.workflow(), 1, &request_id, false).unwrap();
    discard(&fixture);
}
