use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use couch_handover::encode::decode_document;
use couch_handover::tokens::Tokenizer;
use couch_toss::config::{Config, Limits, Rotation as RotationConfig};
use couch_toss::continuation::{Handover, continuation_path, prepare};
use couch_toss::evidence::{CheckResult, Manifest, Package, Submission};
use couch_toss::ledger::{Ledger, LedgerFinding};
use couch_toss::outbound::{Approvals, sha256};
use couch_toss::protocol::{
    Finding, Message, Resolution, Resolved, ResolvedStatus, ReviewRequest, ReviewResponse,
    RotationReason, SessionInit, Severity, Verdict, Verification, VerificationMethod,
    VerificationStatus, WorkStatus,
};
use couch_toss::run::{Action, Round, RoundMessage, round_file};
use couch_toss::session::prompt;
use couch_toss::snapshot::{Scope, ScopeCheck, ScopeInput, capture, objects_directory, scope_file};
use couch_toss::store::{
    Phase, Rotation, RotationRequest, Run, SessionRecord, Store, Workflow, run_file,
};
use serde_json::json;

const RUN_ID: &str = "run-5f0c7d52-8e1b-4c5e-9a43-2b7d6f1e8c90";
const PUBLIC_ROOT: &str = "/work/demo";
const SESSION: &str = "demo";
const CHECK: &str = "unit";
const FILES: usize = 8;
const FILE_LINES: usize = 120;
const CHANGED_FILES: usize = 6;
const CHANGED_LINE_STEP: usize = 8;
const ROUNDS: u32 = 4;
const FINDINGS_PER_ROUND: usize = 3;
const ENTRY_TURNS: usize = 40;
const LIMIT_TURNS: usize = 420;

const WORDS: [&str; 32] = [
    "session",
    "module",
    "the",
    "file",
    "returns",
    "a",
    "result",
    "when",
    "parser",
    "reads",
    "value",
    "and",
    "test",
    "fails",
    "with",
    "error",
    "세션을",
    "확인하고",
    "결과를",
    "저장합니다",
    "테스트가",
    "실패하면",
    "다시",
    "실행해",
    "주세요",
    "src/main.rs",
    "fn",
    "let",
    "0x1f",
    "42",
    "{}",
    "=>",
];

struct Words(u64);

impl Words {
    fn next(&mut self) -> &'static str {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005);
        self.0 = self.0.wrapping_add(1_442_695_040_888_963_407);
        WORDS[(self.0 >> 59) as usize]
    }

    fn line(&mut self) -> String {
        (0..10).map(|_| self.next()).collect::<Vec<_>>().join(" ")
    }

    fn text(&mut self, lines: usize) -> String {
        (0..lines)
            .map(|_| self.line())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Clone, Copy, Default)]
struct Size {
    bytes: usize,
    tokens: usize,
}

impl Size {
    fn of(text: &str) -> Self {
        Self {
            bytes: text.len(),
            tokens: Tokenizer::default().count(text),
        }
    }

    fn add(&mut self, other: Self) {
        self.bytes += other.bytes;
        self.tokens += other.tokens;
    }
}

struct Bench {
    directory: tempfile::TempDir,
    store: Store,
    workflow: Workflow,
    run: Run,
    words: Words,
}

struct Review {
    sizes: Vec<[Size; 2]>,
    documents: Vec<(&'static str, String)>,
    tree: String,
}

fn main() -> Result<(), Box<dyn Error>> {
    print!("{}", measure()?);
    Ok(())
}

fn measure() -> Result<String, Box<dyn Error>> {
    let mut bench = Bench::new()?;
    let entry = bench.rotate(RotationReason::EntryContext, ENTRY_TURNS, None)?;
    let review = bench.review()?;
    let limit = bench.rotate(RotationReason::ContextLimit, LIMIT_TURNS, Some(review.tree))?;

    let mut lines = vec![format!(
        "Token values are estimates by the tokenizer {}.",
        Tokenizer::default().name()
    )];
    let header = |first: &str, approaches: [&str; 2]| {
        let [one, other] = approaches;
        let columns = format!(
            "\n| {first} | {one}, bytes | {other}, bytes | {one}, estimated tokens | {other}, estimated tokens |"
        );
        format!("{columns}\n| --- | --- | --- | --- | --- |")
    };
    let row = |name: &str, [one, other]: [Size; 2]| {
        format!(
            "| {name} | {} | {} | {} | {} |",
            one.bytes, other.bytes, one.tokens, other.tokens
        )
    };

    lines.push(header("Round", ["Full patch", "Delta"]));
    let mut total = [Size::default(); 2];
    for (index, sizes) in review.sizes.iter().enumerate() {
        lines.push(row(&(index + 1).to_string(), *sizes));
        for (total, size) in total.iter_mut().zip(sizes) {
            total.add(*size);
        }
    }
    lines.push(row("All", total));

    lines.push(header("Document", ["TOON", "Compact JSON"]));
    let continuations = [
        ("CONTINUATION at entry", entry[1].clone()),
        ("CONTINUATION at the limit", limit[1].clone()),
    ];
    for (name, toon) in review.documents.into_iter().chain(continuations) {
        let json = decode_document(&toon)?.to_string();
        lines.push(row(name, [&toon, &json].map(|text| Size::of(text))));
    }

    lines.push(header("Rotation", ["Full handover", "Continuation"]));
    for (name, texts) in [("At entry", entry), ("At the limit", limit)] {
        lines.push(row(name, texts.each_ref().map(|text| Size::of(text))));
    }
    Ok(lines.join("\n") + "\n")
}

impl Bench {
    fn new() -> Result<Self, Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let repository = directory.path().join("repository");
        fs::create_dir_all(repository.join("src"))?;
        git(&repository, &["init", "--quiet", "--object-format=sha1"])?;
        let mut words = Words(1);
        for file in 0..FILES {
            fs::write(repository.join(path(file)), words.text(FILE_LINES) + "\n")?;
        }
        git(&repository, &["add", "--all"])?;
        git(&repository, &["commit", "--quiet", "--message", "base"])?;
        let store = Store::open(&repository)?;
        let workflow = store.find_or_create(SESSION)?;
        let mut run = store.admit(&workflow, "chatgpt", 1)?.run.value;
        run.run_id = RUN_ID.to_owned();
        Ok(Self {
            directory,
            store,
            workflow,
            run,
            words,
        })
    }

    fn run_directory(&self) -> PathBuf {
        let state = self.workflow.directory().join(run_file(RUN_ID));
        state.with_file_name("")
    }

    fn edit(&mut self, file: usize, lines: &[usize]) -> Result<(), Box<dyn Error>> {
        let path = self.store.root().join(path(file));
        let text = fs::read_to_string(&path)?;
        let mut content: Vec<_> = text.lines().map(str::to_owned).collect();
        for line in lines {
            content[*line] = self.words.line();
        }
        fs::write(path, content.join("\n") + "\n")?;
        Ok(())
    }

    fn scope(&mut self) -> Result<Scope, Box<dyn Error>> {
        let lines: Vec<_> = (0..FILE_LINES).step_by(CHANGED_LINE_STEP).collect();
        for file in 0..CHANGED_FILES {
            self.edit(file, &lines)?;
        }
        let added = self.store.root().join(path(FILES));
        fs::write(added, self.words.text(FILE_LINES) + "\n")?;
        let input = ScopeInput {
            goal: self.words.line(),
            criteria: (0..3).map(|_| self.words.line()).collect(),
            paths: vec!["src".to_owned()],
            checks: vec![ScopeCheck {
                name: CHECK.to_owned(),
                command: vec!["cargo".to_owned(), "test".to_owned()],
            }],
            base: Some("HEAD".to_owned()),
        };
        Ok(Scope::confirm(self.store.root(), input, true)?)
    }

    fn review(&mut self) -> Result<Review, Box<dyn Error>> {
        let scope = self.scope()?;
        let run_directory = self.run_directory();
        let log = self.words.text(20);
        fs::create_dir_all(run_directory.join("checks"))?;
        fs::write(run_directory.join("checks/unit.log"), &log)?;

        let mut ledger = Ledger::default();
        let mut sizes = Vec::new();
        let mut documents = Vec::new();
        let mut previous: Option<Round> = None;
        for number in 1..=ROUNDS {
            let open: Vec<_> = ledger.open().cloned().collect();
            for (index, finding) in open.iter().enumerate() {
                self.edit(index, &[finding.line as usize - 1, finding.line as usize])?;
                let evidence = self.words.line();
                ledger.resolve(&finding.id, WorkStatus::Fixed, &evidence, number - 1)?;
            }
            let state = capture(&scope, &objects_directory(&run_directory))?;
            let check = CheckResult {
                name: CHECK.to_owned(),
                command: scope.checks[0].command.clone(),
                exit_code: Some(0),
                before: state.tree.clone(),
                after: state.tree.clone(),
                log: "checks/unit.log".to_owned(),
                sha256: sha256(log.as_bytes()),
                finished_at: 1,
            };
            let request_id = format!("req-9d41c6b7-3a5f-4e28-b0d4-7c1f5e92a68{number}");
            let reviewed_tree = previous.as_ref().map(|round| round.state.tree.as_str());
            let mut row = [Size::default(); 2];
            let mut sent = None;
            for (size, (name, reviewed_tree)) in row
                .iter_mut()
                .zip([("full", None), ("delta", reviewed_tree)])
            {
                let directory = run_directory.join(name).join(number.to_string());
                let submission = Submission {
                    scope: &scope,
                    state: &state,
                    reviewed_tree,
                    checks: std::slice::from_ref(&check),
                    run_directory: &run_directory,
                };
                let package = Package {
                    request_id: &request_id,
                    directory: &directory,
                    max_message_bytes: Limits::default().max_message_bytes,
                    approvals: &Approvals::default(),
                };
                let manifest = Manifest::build(&submission, &package)?;
                let request = request(&manifest, &scope, &ledger, previous.as_ref(), number);
                let text = request.encode()?;
                size.add(Size::of(&text));
                for artifact in &manifest.artifacts {
                    size.add(Size::of(&fs::read_to_string(
                        directory.join(&artifact.file),
                    )?));
                }
                sent = Some((manifest, text));
            }
            sizes.push(row);
            let (manifest, text) = sent.ok_or("no request was built")?;

            let response = self.response(&manifest, &ledger, number);
            ledger.apply(&response);
            let reply = Message::ReviewResponse(response.clone()).encode()?;
            if number == 1 {
                let init = Message::SessionInit(SessionInit {
                    run_id: RUN_ID.to_owned(),
                    round: number,
                    request_id: request_id.clone(),
                    snapshot_id: manifest.snapshot_id.clone(),
                });
                documents.push(("SESSION_INIT", init.encode()?));
                documents.push(("REVIEW_REQUEST, round 1", text.clone()));
                documents.push(("REVIEW_RESPONSE, round 1", reply));
            } else if number == ROUNDS {
                documents.push(("REVIEW_REQUEST, round 4", text.clone()));
                documents.push(("REVIEW_RESPONSE, round 4", reply));
            }
            previous = Some(Round {
                run_id: RUN_ID.to_owned(),
                number,
                state,
                submission: String::new(),
                messages: vec![RoundMessage {
                    request_id,
                    manifest: 0,
                    artifacts: Vec::new(),
                    is_whole: number == 1,
                    text,
                    response: Some(response),
                }],
                manifests: vec![manifest],
            });
        }

        let last = previous.ok_or("no round was built")?;
        let tree = last.state.tree.clone();
        self.run.round = ROUNDS;
        self.run.phase = Phase::VerifyFindings;
        self.run.request_id = Some(last.messages[0].request_id.clone());
        let ledger = ledger.encode()?;
        let file = format!("runs/{RUN_ID}/findings.toon");
        self.workflow.write_text(&file, 1, None, &ledger)?;
        self.workflow.write(&scope_file(RUN_ID), 1, 0, scope)?;
        self.workflow
            .write(&round_file(RUN_ID, ROUNDS), 1, 0, last)?;
        documents.push(("Ledger of findings", ledger));
        Ok(Review {
            sizes,
            documents,
            tree,
        })
    }

    fn response(&mut self, manifest: &Manifest, ledger: &Ledger, number: u32) -> ReviewResponse {
        let finding = |index: usize| Finding {
            id: format!("R{number}-{}", index + 1),
            severity: Severity::P1,
            path: path(index),
            line: number * 20 + index as u32,
            issue: self.words.line(),
            fix: self.words.line(),
        };
        let resolved = ledger.open().map(|finding| Resolved {
            id: finding.id.clone(),
            status: ResolvedStatus::Resolved,
        });
        let verification = manifest.artifacts.iter().map(|artifact| Verification {
            artifact_id: artifact.id.clone(),
            status: VerificationStatus::Inspected,
            method: VerificationMethod::PatchReview,
        });
        ReviewResponse {
            run_id: RUN_ID.to_owned(),
            round: number,
            request_id: manifest.request_id.clone(),
            snapshot_id: manifest.snapshot_id.clone(),
            verdict: Verdict::ChangesRequested,
            findings: (0..FINDINGS_PER_ROUND).map(finding).collect(),
            resolved: resolved.collect(),
            requests: Vec::new(),
            verification: verification.collect(),
        }
    }

    fn rotate(
        &mut self,
        reason: RotationReason,
        turns: usize,
        code_state: Option<String>,
    ) -> Result<[String; 2], Box<dyn Error>> {
        let transcript = self.directory.path().join("demo.jsonl");
        fs::write(&transcript, self.transcript(turns))?;
        let rotation = Rotation {
            rotation_id: format!("rot-c27e90ab-61d8-4f3c-8b15-0e9a4d73f5{turns:03}"),
            run_id: RUN_ID.to_owned(),
            request: RotationRequest {
                run_id: RUN_ID.to_owned(),
                reason,
                source_session: SESSION.to_owned(),
                tokens: None,
                overshoot_tokens: None,
                requested_at: 1,
            },
            source_generation: 1,
            model: "claude-opus-5-5".to_owned(),
            starts: 0,
            successor: None,
            code_state,
            manifest_sha256: None,
            tokens_after: None,
            states: Vec::new(),
        };
        let action = match reason {
            RotationReason::EntryContext => Action::DefineScope {
                run: RUN_ID.to_owned(),
            },
            RotationReason::ContextLimit => Action::VerifyFindings {
                run: RUN_ID.to_owned(),
                round: ROUNDS,
                findings: Vec::new(),
                ledger: PathBuf::new(),
                due: Vec::new(),
            },
        };
        let path = continuation_path(&self.workflow, &rotation);
        prepare(&Handover {
            workflow: &self.workflow,
            config: &config(),
            run: &self.run,
            rotation: &rotation,
            source: &SessionRecord {
                session: SESSION.to_owned(),
                transcript: transcript.to_string_lossy().into_owned(),
                permission_mode: "acceptEdits".to_owned(),
                effort: None,
                generation: Some(1),
                call: None,
                stopped: None,
            },
            worktree: self.store.root(),
            action: Some(&action),
            checks_to_repeat: &[],
            prompt: &prompt(Some(&action), Some(&path))?,
        })?;
        let root = self.store.root().to_string_lossy();
        let continuation = fs::read_to_string(&path)?.replace(&*root, PUBLIC_ROOT);
        let handover = fs::read_to_string(path.with_file_name("handover.toon"))?;
        Ok([handover, continuation])
    }

    fn transcript(&mut self, turns: usize) -> String {
        let mut text = String::new();
        for turn in 0..turns {
            let call = format!("toolu_{turn}");
            let words = &mut self.words;
            let messages = [
                json!({"role": "user", "content": words.text(3)}),
                json!({"role": "assistant", "id": format!("a-{turn}"), "content": [
                    {"type": "tool_use", "id": call, "name": "Bash", "input": {"command": words.line()}}]}),
                json!({"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": call, "content": words.text(20), "is_error": false}]}),
                json!({"role": "assistant", "id": format!("b-{turn}"), "content": [
                    {"type": "text", "text": words.text(6)}]}),
            ];
            for (step, message) in messages.into_iter().enumerate() {
                let number = turn * 4 + step;
                let row = json!({
                    "type": message["role"],
                    "uuid": format!("row-{number}"),
                    "parentUuid": number.checked_sub(1).map(|parent| format!("row-{parent}")),
                    "sessionId": SESSION,
                    "timestamp": "2026-01-05T09:00:00.000Z",
                    "version": "2.1.345",
                    "cwd": PUBLIC_ROOT,
                    "isSidechain": false,
                    "turnOrigin": (step == 0).then_some("human"),
                    "message": message,
                });
                text.push_str(&format!("{row}\n"));
            }
        }
        text
    }
}

fn request(
    manifest: &Manifest,
    scope: &Scope,
    ledger: &Ledger,
    previous: Option<&Round>,
    number: u32,
) -> Message {
    let is_first = previous.is_none();
    let resolution = |finding: &LedgerFinding| {
        Some(Resolution {
            id: finding.id.clone(),
            status: finding.work_status?,
            evidence: finding.evidence.clone()?,
        })
    };
    Message::ReviewRequest(ReviewRequest {
        run_id: RUN_ID.to_owned(),
        round: number,
        request_id: manifest.request_id.clone(),
        snapshot_id: manifest.snapshot_id.clone(),
        control: None,
        previous_snapshot_id: previous.map(|round| round.manifests[0].snapshot_id.clone()),
        base: manifest.base.clone(),
        code_state: manifest.code_state.clone(),
        goal: is_first.then(|| scope.goal.clone()),
        criteria: scope
            .criteria
            .iter()
            .filter(|_| is_first)
            .cloned()
            .collect(),
        scope: scope.paths.iter().filter(|_| is_first).cloned().collect(),
        out_of_scope: Vec::new(),
        resolutions: ledger.open().filter_map(resolution).collect(),
        checks: manifest.checks.clone(),
        artifacts: manifest.artifacts.clone(),
        splits: Vec::new(),
    })
}

fn config() -> Config {
    Config {
        version: 1,
        project_url: "https://chatgpt.com/g/g-p-1/project".to_owned(),
        project_name: "Reviews".to_owned(),
        model: "GPT-6.3 Astra".to_owned(),
        effort: "Extra High".to_owned(),
        transport: "browser".to_owned(),
        limits: Limits::default(),
        rotation: RotationConfig::default(),
    }
}

fn path(file: usize) -> String {
    format!("src/module_{file}.rs")
}

fn git(repository: &Path, arguments: &[&str]) -> Result<(), Box<dyn Error>> {
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=demo",
            "-c",
            "user.email=demo@example.invalid",
        ])
        .args([
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(arguments)
        .env("GIT_AUTHOR_DATE", "2026-01-05T09:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-05T09:00:00Z")
        .current_dir(repository)
        .status()?;
    match status.success() {
        true => Ok(()),
        false => Err(format!("git {} failed", arguments[0]).into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_runs_give_the_same_numbers_and_label_every_token_value() {
        let report = measure().unwrap();
        assert_eq!(report, measure().unwrap());

        for table in [
            "| Round | Full patch",
            "| Document | TOON",
            "| Rotation | Full handover",
        ] {
            assert!(report.contains(table), "{report}");
        }
        let headers: Vec<_> = report
            .lines()
            .filter(|line| line.contains("tokens |"))
            .collect();
        assert_eq!(headers.len(), 3);
        for header in headers {
            let columns = header.matches("tokens").count();
            assert_eq!(columns, 2);
            assert_eq!(header.matches("estimated tokens").count(), columns);
        }
    }
}
