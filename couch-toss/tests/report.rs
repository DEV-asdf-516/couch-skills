mod support;

use std::fs;

use couch_toss::ledger::Ledger;
use couch_toss::protocol::{
    Check, CheckStatus, Finding, ReviewResponse, RotationReason, Severity, Verdict, Verification,
    VerificationMethod, VerificationStatus, WorkStatus,
};
use couch_toss::provider::{Label, Labels};
use couch_toss::report::render;
use couch_toss::run::{Round, RoundMessage, round_file};
use couch_toss::snapshot::CodeState;
use couch_toss::store::{
    self, Effect, EffectOutcome, JOURNAL_FILE, Journal, JournalEntry, Mapping, Phase, Run,
    RunOutcome, RunRotation, SendRecord, StopReason, Store, Workflow, mapping_file, run_file,
    send_file,
};
use couch_toss::{evidence::Manifest, protocol::Artifact, protocol::ArtifactKind};
use support::Workspace;

const FIELDS: [&str; 13] = [
    "결과",
    "리뷰어",
    "리뷰 횟수",
    "지적",
    "변경 사항",
    "검증",
    "최종 스냅샷",
    "채팅",
    "비용/전송량",
    "Claude 세션 교체",
    "Claude 컨텍스트",
    "활성 Claude 세션",
    "잔여 작업 / 중단 사유",
];
const CHAT: &str = "https://chatgpt.com/g/g-p-1/c/1";
const DAY: u64 = 24 * 60 * 60;

struct Fixture {
    workspace: Workspace,
    store: Store,
    workflow: Workflow,
}

impl Fixture {
    fn new() -> Self {
        let workspace = Workspace::new();
        let store = Store::open(&workspace.repository()).unwrap();
        let workflow = store.find_or_create("a").unwrap();
        Self {
            workspace,
            store,
            workflow,
        }
    }

    fn run(&self, change: impl FnOnce(&mut Run)) -> Run {
        let admission = self.store.admit(&self.workflow, "chatgpt", 1).unwrap();
        let mut run = admission.run.value.clone();
        change(&mut run);
        let file = run_file(&run.run_id);
        self.workflow
            .write(&file, 1, admission.run.version, run.clone())
            .unwrap();
        run
    }

    fn map_chat(&self) {
        let mapping = Mapping {
            repository_id: "repository".to_owned(),
            workflow_id: self.workflow.id().to_owned(),
            provider: "chatgpt".to_owned(),
            project_url: "https://chatgpt.com/g/g-p-1/project".to_owned(),
            project_name: "Reviews".to_owned(),
            account_label: "Test Pro".to_owned(),
            chat_url: CHAT.to_owned(),
            created_at: 1,
        };
        let file = mapping_file("chatgpt");
        self.workflow.write(&file, 1, 0, mapping).unwrap();
    }

    fn add_round(&self, run: &Run) {
        let artifact = Artifact {
            id: "a-1".to_owned(),
            kind: ArtifactKind::FullPatch,
            path: "changes.patch".to_owned(),
            file: "changes.patch".to_owned(),
            bytes: 100,
            sha256: "0".repeat(64),
            required: true,
        };
        let check = |name: &str, status| Check {
            name: name.to_owned(),
            status,
            evidence_id: None,
            code_state: "tree".to_owned(),
            source: "couch-toss check".to_owned(),
        };
        let finding = |id: &str| Finding {
            id: id.to_owned(),
            severity: Severity::P1,
            path: "src/code.rs".to_owned(),
            line: 1,
            issue: format!("문제 {id}"),
            fix: "수정".to_owned(),
        };
        let response = ReviewResponse {
            run_id: run.run_id.clone(),
            round: 1,
            request_id: "req-1".to_owned(),
            snapshot_id: "snap-1".to_owned(),
            verdict: Verdict::ChangesRequested,
            findings: vec![finding("R01"), finding("R02")],
            resolved: Vec::new(),
            requests: Vec::new(),
            verification: vec![Verification {
                artifact_id: "a-1".to_owned(),
                status: VerificationStatus::Inspected,
                method: VerificationMethod::PatchReview,
            }],
        };
        let mut ledger = Ledger::default();
        ledger.apply(&response);
        ledger
            .resolve(
                "R01",
                WorkStatus::Fixed,
                "빈 입력을\n거른다 token = \"hunter2hunter2\" dev@company.co.kr",
                1,
            )
            .unwrap();
        let file = format!("runs/{}/findings.toon", run.run_id);
        let ledger = ledger.encode().unwrap();
        self.workflow.write_text(&file, 1, None, &ledger).unwrap();
        let round = Round {
            run_id: run.run_id.clone(),
            number: 1,
            state: CodeState {
                tree: "tree".to_owned(),
                out_of_scope: Vec::new(),
            },
            submission: "submission".to_owned(),
            manifests: vec![Manifest {
                request_id: "req-1".to_owned(),
                snapshot_id: "snap-1".to_owned(),
                base: "base".to_owned(),
                code_state: "tree".to_owned(),
                checks: vec![
                    check("unit", CheckStatus::Pass),
                    check("lint", CheckStatus::Fail),
                ],
                artifacts: vec![artifact],
                splits: Vec::new(),
                withheld: Vec::new(),
                out_of_scope: vec!["notes.txt".to_owned()],
                not_scanned: vec!["image.png".to_owned()],
            }],
            messages: vec![RoundMessage {
                request_id: "req-1".to_owned(),
                manifest: 0,
                artifacts: vec!["a-1".to_owned()],
                is_whole: true,
                text: "0123456789".to_owned(),
                response: Some(response),
            }],
        };
        self.workflow
            .write(&round_file(&run.run_id, 1), 1, 0, round)
            .unwrap();

        let label = || {
            Label::compare(
                Some("6.3 Astra Extra High".to_owned()),
                "6.3 Astra Extra High",
            )
        };
        let send = SendRecord {
            run_id: run.run_id.clone(),
            request_id: "req-1".to_owned(),
            is_session_init: false,
            labels: Labels {
                model: Label::compare(Some("GPT-6.3 Astra".to_owned()), "GPT-6.3 Astra"),
                before_send: label(),
                after_send: label(),
                after_reply: label(),
            },
            is_rejected: false,
            running_process: None,
            collected: None,
            claimed_chat: None,
            reply: None,
            is_accepted: true,
        };
        self.workflow
            .write(&send_file("req-1"), 1, 0, send)
            .unwrap();
        let journal = Journal {
            entries: vec![JournalEntry {
                run_id: run.run_id.clone(),
                effect: Effect::Send,
                id: "req-1".to_owned(),
                intended_at: 1,
                outcome: Some(EffectOutcome::Done),
            }],
        };
        self.workflow.write(JOURNAL_FILE, 1, 0, journal).unwrap();
    }
}

fn fields(report: &str) -> Vec<(&str, String)> {
    let mut rest = report;
    let mut fields = Vec::new();
    for (index, name) in FIELDS.iter().enumerate() {
        rest = rest.strip_prefix(&format!("{name}: ")).unwrap();
        let next = FIELDS.get(index + 1).map(|next| format!("\n{next}: "));
        let end = next.map_or(rest.len(), |next| rest.find(&next).unwrap() + 1);
        fields.push((*name, rest[..end].trim_end().to_owned()));
        rest = &rest[end..];
    }
    fields
}

fn field(report: &str, name: &str) -> String {
    let mut fields = fields(report).into_iter();
    fields.find(|field| field.0 == name).unwrap().1
}

#[test]
fn every_terminal_state_shows_all_fields() {
    for (outcome, name) in [
        (RunOutcome::Completed, "COMPLETED"),
        (RunOutcome::Blocked, "BLOCKED"),
        (RunOutcome::Paused, "PAUSED"),
        (RunOutcome::Failed, "FAILED"),
        (RunOutcome::LimitReached, "LIMIT_REACHED"),
    ] {
        let fixture = Fixture::new();
        let stop = (outcome != RunOutcome::Completed).then(|| StopReason {
            code: "REASON".to_owned(),
            message: "why".to_owned(),
        });
        let run = fixture.run(|run| {
            run.outcome = Some(outcome);
            run.stop = stop;
        });
        let report = render(&fixture.workflow, &run).unwrap();
        assert_eq!(field(&report, "결과"), name);
        assert!(field(&report, "리뷰어").contains("UNVERIFIABLE"));
        for name in ["리뷰어", "검증", "비용/전송량", "Claude 컨텍스트"] {
            assert!(field(&report, name).contains("미측정"), "{report}");
        }
        let reason = field(&report, "잔여 작업 / 중단 사유");
        let is_completed = outcome == RunOutcome::Completed;
        assert_eq!(reason.starts_with("REASON: why"), !is_completed, "{report}");
        assert!(field(&report, "활성 Claude 세션").contains("claude --resume a"));
    }
}

#[test]
fn stored_values_are_shown_in_the_report_and_by_status() {
    let fixture = Fixture::new();
    fixture.map_chat();
    let run = fixture.run(|run| {
        run.round = 1;
        run.phase = Phase::VerifyFindings;
        run.request_id = Some("req-1".to_owned());
        run.context_tokens = Some(120_000);
        run.rotations = vec![
            RunRotation {
                reason: RotationReason::EntryContext,
                tokens_before: Some(200_000),
                tokens_after: None,
            },
            RunRotation {
                reason: RotationReason::ContextLimit,
                tokens_before: Some(400_001),
                tokens_after: Some(15_000),
            },
        ];
        run.outcome = Some(RunOutcome::Paused);
    });
    fixture.add_round(&run);
    let report = render(&fixture.workflow, &run).unwrap();
    for (name, expected) in [
        ("리뷰어", "chatgpt / GPT-6.3 Astra / Extra High"),
        ("리뷰어", "GPT-6.3 Astra, 6.3 Astra Extra High"),
        ("리뷰 횟수", "1"),
        ("지적", "발견 2건 / 해결 0건 / 철회 0건 / 잔여 2건"),
        ("변경 사항", "R01 src/code.rs: 빈 입력을 거른다"),
        ("검증", "필수 테스트 unit PASS, lint FAIL"),
        ("검증", "독립 검증 PATCH_REVIEW 1건"),
        (
            "검증",
            "미검증 항목 범위 밖 변경 notes.txt, 비밀 검사 image.png, 테스트 lint",
        ),
        ("최종 스냅샷", "snap-1"),
        ("채팅", CHAT),
        ("비용/전송량", "메시지 1건 전송, 리뷰 자료 110바이트"),
        ("비용/전송량", "ChatGPT 토큰 미측정"),
        ("Claude 세션 교체", "최초 진입 1회 / 400k 기준 1회"),
        (
            "Claude 컨텍스트",
            "200000토큰 → 미측정, 400001토큰 → 15000토큰",
        ),
        ("Claude 컨텍스트", "최종 세션 120000토큰"),
        ("잔여 작업 / 중단 사유", "미해결 지적 R01, R02"),
    ] {
        let value = field(&report, name);
        assert!(value.contains(expected), "{name}: {value}");
    }

    let output = fixture
        .workspace
        .command(env!("CARGO_BIN_EXE_couch-toss"))
        .env("CLAUDE_CODE_SESSION_ID", "a")
        .arg("status")
        .output()
        .unwrap();
    assert_eq!(String::from_utf8(output.stdout).unwrap(), report);
}

#[test]
fn secrets_and_personal_data_are_not_shown_in_the_report() {
    let fixture = Fixture::new();
    fixture.map_chat();
    let run = fixture.run(|run| {
        run.round = 1;
        run.outcome = Some(RunOutcome::Blocked);
        run.stop = Some(StopReason {
            code: "BLOCKED_PERMISSION".to_owned(),
            message: "Bash: curl -H 'Authorization: Bearer abcdefghijklmnop' --user me@company.co.kr -d 010-1234-5678 in session s-1".to_owned(),
        });
    });
    fixture.add_round(&run);
    let report = render(&fixture.workflow, &run).unwrap();
    for hidden in [
        "hunter2hunter2",
        "dev@company.co.kr",
        "abcdefghijklmnop",
        "me@company.co.kr",
        "010-1234-5678",
    ] {
        assert!(!report.contains(hidden), "{hidden}: {report}");
    }
    let changes = field(&report, "변경 사항");
    assert!(
        changes.contains("R01 src/code.rs: 빈 입력을 거른다"),
        "{changes}"
    );
    let remaining = field(&report, "잔여 작업 / 중단 사유");
    assert!(
        remaining.contains("BLOCKED_PERMISSION: Bash: curl"),
        "{remaining}"
    );
    assert!(
        remaining.contains("[REDACTED:phone-number] in session s-1"),
        "{remaining}"
    );
}

#[test]
fn a_round_without_a_response_is_not_counted_as_a_review() {
    let fixture = Fixture::new();
    let run = fixture.run(|run| {
        run.round = 1;
        run.phase = Phase::RequestPending;
        run.request_id = Some("req-1".to_owned());
        run.outcome = Some(RunOutcome::Blocked);
    });
    fixture.add_round(&run);
    let report = render(&fixture.workflow, &run).unwrap();
    assert_eq!(field(&report, "리뷰 횟수"), "1");

    let file = round_file(&run.run_id, 1);
    let stored = fixture.workflow.read::<Round>(&file).unwrap().unwrap();
    let mut round = stored.value;
    round.messages[0].response = None;
    fixture
        .workflow
        .write(&file, 1, stored.version, round)
        .unwrap();
    let journal = Journal {
        entries: Vec::new(),
    };
    fixture.workflow.write(JOURNAL_FILE, 1, 1, journal).unwrap();
    let report = render(&fixture.workflow, &run).unwrap();
    assert_eq!(field(&report, "리뷰 횟수"), "0");
    assert!(field(&report, "비용/전송량").contains("메시지 0건 전송"));
}

#[test]
fn an_unknown_send_leaves_the_transfer_unmeasured() {
    let fixture = Fixture::new();
    let run = fixture.run(|run| {
        run.round = 1;
        run.request_id = Some("req-1".to_owned());
        run.outcome = Some(RunOutcome::Blocked);
    });
    fixture.add_round(&run);
    for (version, outcome) in [(1, Some(EffectOutcome::Unknown)), (2, None)] {
        let mut journal = fixture.workflow.journal().unwrap().value;
        journal.entries[0].outcome = outcome;
        fixture
            .workflow
            .write(JOURNAL_FILE, 1, version, journal)
            .unwrap();
        let file = send_file("req-1");
        let stored = fixture.workflow.read::<SendRecord>(&file).unwrap().unwrap();
        let send = SendRecord {
            running_process: Some(4711),
            ..stored.value
        };
        fixture
            .workflow
            .write(&file, 1, stored.version, send)
            .unwrap();
        let report = render(&fixture.workflow, &run).unwrap();
        let transfer = field(&report, "비용/전송량");
        assert!(
            transfer.starts_with("메시지 미측정, 리뷰 자료 미측정"),
            "{transfer}"
        );
        assert!(field(&report, "잔여 작업 / 중단 사유").contains("4711"));
    }
}

#[test]
fn only_the_large_files_of_old_terminal_runs_are_removed() {
    let fixture = Fixture::new();
    fixture.map_chat();
    let mut runs = Vec::new();
    for days in [31, 29] {
        let run = fixture.run(|run| {
            let directory = format!("runs/{}", run.run_id);
            run.material = ["objects", "checks", "rounds/1"]
                .map(|name| format!("{directory}/{name}"))
                .to_vec();
            run.outcome = Some(RunOutcome::Completed);
            run.ended_at = Some(store::unix_time() - days * DAY);
        });
        let directory = fixture.workflow.directory().join("runs").join(&run.run_id);
        for path in ["objects/aa", "checks", "rounds/1"] {
            fs::create_dir_all(directory.join(path)).unwrap();
            fs::write(directory.join(path).join("large"), "large").unwrap();
        }
        for path in ["findings.toon", "report.txt", "rounds/1.json"] {
            fs::write(directory.join(path), "kept").unwrap();
        }
        runs.push(directory);
    }
    fixture.store.remove_old_material().unwrap();
    fixture.store.remove_old_material().unwrap();

    for (directory, is_removed) in runs.iter().zip([true, false]) {
        for path in ["objects", "checks", "rounds/1"] {
            assert_eq!(directory.join(path).exists(), !is_removed, "{path}");
        }
        for path in ["state.json", "findings.toon", "report.txt", "rounds/1.json"] {
            assert!(directory.join(path).exists(), "{path}");
        }
    }
    let same = fixture.store.find_or_create("a").unwrap();
    let mapping = same.read::<Mapping>(&mapping_file("chatgpt"));
    assert_eq!(mapping.unwrap().unwrap().value.chat_url, CHAT);
}

#[test]
fn a_recorded_path_outside_the_run_is_not_removed() {
    for path in [
        "workflow.json",
        "runs/other",
        "runs/{run}/../..",
        "runs/{run}",
    ] {
        let fixture = Fixture::new();
        let run = fixture.run(|run| {
            run.material = vec![path.replace("{run}", &run.run_id)];
            run.outcome = Some(RunOutcome::Failed);
            run.ended_at = Some(store::unix_time() - 31 * DAY);
        });
        assert!(fixture.store.remove_old_material().is_err());
        let file = fixture.workflow.directory().join(run_file(&run.run_id));
        assert!(file.exists());
        let next = fixture
            .store
            .admit(&fixture.workflow, "chatgpt", 1)
            .unwrap();
        assert_ne!(next.run.value.run_id, run.run_id);
    }
}
