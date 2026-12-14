use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use couch_handover::model::Error;
use couch_toss::ledger::Ledger;
use couch_toss::protocol::{
    Artifact, ArtifactKind, Budget, Check, CheckStatus, ContextItem, ContextKind, ContextResponse,
    ContextStatus, Continuation, Control, Expected, FileReference, Finding, Message, Resolution,
    Resolved, ResolvedStatus, ReviewRequest, ReviewResponse, RotationReason, SessionInit,
    SessionReady, Severity, Split, UserMessage, Verdict, WorkStatus, check_reply_size, parse_ready,
    parse_response,
};

fn fixtures(kind: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/protocol")
        .join(kind)
}

fn fixture(kind: &str, name: &str) -> String {
    fs::read_to_string(fixtures(kind).join(format!("{name}.toon"))).unwrap()
}

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

fn finding(id: &str) -> Finding {
    Finding {
        id: id.to_owned(),
        severity: Severity::P2,
        path: "src/lib.rs".to_owned(),
        line: 7,
        issue: format!("문제 {id}"),
        fix: "수정".to_owned(),
    }
}

fn ledger() -> Ledger {
    let mut response = ReviewResponse {
        run_id: "run-01".to_owned(),
        round: 1,
        request_id: "req-01".to_owned(),
        snapshot_id: "snap-1".to_owned(),
        verdict: Verdict::ChangesRequested,
        findings: vec![finding("R01"), finding("R02")],
        resolved: Vec::new(),
        requests: Vec::new(),
        verification: Vec::new(),
    };
    let mut ledger = Ledger::default();
    ledger.apply(&response);
    response.findings.clear();
    response.resolved.push(Resolved {
        id: "R02".to_owned(),
        status: ResolvedStatus::Resolved,
    });
    ledger.apply(&response);
    ledger
}

fn expected(ledger: &Ledger) -> Expected<'_> {
    Expected {
        run_id: "run-01",
        round: 2,
        request_id: "req-02",
        snapshot_id: "snap-2",
        ledger,
        artifacts: set(&["a1", "e1"]),
        uninspected_artifacts: set(&["a1"]),
        unpassed_checks: BTreeSet::new(),
    }
}

fn parse(text: &str) -> Result<ReviewResponse, Error> {
    let ledger = ledger();
    parse_response(text, &expected(&ledger))
}

#[test]
fn a_valid_response_keeps_every_value() {
    let changes = parse(&fixture("valid", "changes")).unwrap();
    assert_eq!(changes.verdict, Verdict::ChangesRequested);
    assert_eq!(changes.findings.len(), 2);
    let first = &changes.findings[0];
    assert_eq!(first.issue, "오류 반환 누락, 호출자가 \"성공\"으로 처리");
    assert_eq!(first.fix, "실패 상태를 전달\n그리고 테스트 추가");
    assert_eq!(changes.findings[1].path, "문서/사용법.md");
    assert_eq!(changes.findings[1].issue, "null");
    assert_eq!(changes.findings[1].fix, "C:\\temp 예시를 수정: 상대 경로");
    assert!(changes.requests.is_empty());

    let context = parse(&fixture("valid", "need_context")).unwrap();
    assert_eq!(context.requests[0].kind, ContextKind::FileRange);
    assert_eq!(context.requests[1].target, "../outside.rs");

    let approval = parse(&fixture("valid", "approve")).unwrap();
    assert_eq!(approval.resolved[0].status, ResolvedStatus::Withdrawn);

    for response in [changes, context, approval] {
        let text = Message::ReviewResponse(response.clone()).encode().unwrap();
        assert_eq!(parse(&text).unwrap(), response);
    }
}

#[test]
fn each_broken_rule_rejects_the_response_with_its_code() {
    let cases = [
        ("json", "MESSAGE_NOT_TOON"),
        ("hybrid", "MESSAGE_NOT_TOON"),
        ("truncated", "INVALID_TOON"),
        ("text_around", "INVALID_TOON"),
        ("wrong_length", "INVALID_TOON"),
        ("duplicate_field", "INVALID_TOON"),
        ("wrong_version", "UNKNOWN_VERSION"),
        ("missing_version", "UNKNOWN_VERSION"),
        ("wrong_type", "WRONG_TYPE"),
        ("cut_field", "MISSING_FIELD"),
        ("missing_field", "MISSING_FIELD"),
        ("missing_column", "MISSING_FIELD"),
        ("unknown_field", "UNKNOWN_FIELD"),
        ("resolved_with_another_field", "UNKNOWN_FIELD"),
        ("wrong_verdict", "INVALID_VALUE"),
        ("wrong_severity", "INVALID_VALUE"),
        ("wrong_resolved_status", "INVALID_VALUE"),
        ("wrong_value_type", "INVALID_VALUE"),
        ("line_zero", "INVALID_VALUE"),
        ("empty_text", "EMPTY_FIELD"),
        ("wrong_run", "MESSAGE_MISMATCH"),
        ("wrong_round", "MESSAGE_MISMATCH"),
        ("wrong_request", "MESSAGE_MISMATCH"),
        ("wrong_snapshot", "MESSAGE_MISMATCH"),
        ("parent_path", "INVALID_PATH"),
        ("absolute_path", "INVALID_PATH"),
        ("duplicate_finding", "DUPLICATE_ID"),
        ("finding_also_resolved", "DUPLICATE_ID"),
        ("finding_with_closed_id", "DUPLICATE_ID"),
        ("duplicate_request", "DUPLICATE_ID"),
        ("duplicate_verification", "DUPLICATE_ID"),
        ("unknown_resolved", "UNKNOWN_REFERENCE"),
        ("unknown_artifact", "UNKNOWN_REFERENCE"),
        ("context_without_request", "VERDICT_MISMATCH"),
        ("request_without_context", "VERDICT_MISMATCH"),
        ("changes_without_finding", "VERDICT_MISMATCH"),
        ("approve_with_new_finding", "APPROVED_WITH_OPEN_FINDING"),
        ("approve_with_open_finding", "APPROVED_WITH_OPEN_FINDING"),
        ("approve_without_inspection", "APPROVED_WITHOUT_INSPECTION"),
    ];
    for (name, code) in cases {
        let error = parse(&fixture("invalid", name)).unwrap_err();
        assert_eq!((error.code, error.exit_code), (code, 6), "{name}: {error}");
    }
    let files = fs::read_dir(fixtures("invalid")).unwrap().count();
    assert_eq!(files, cases.len());
}

#[test]
fn an_oversized_reply_and_an_approval_without_a_check_are_rejected() {
    let text = fixture("valid", "approve");
    let size = text.len() as u64;
    check_reply_size(&text, size).unwrap();
    check_reply_size(&text, size + 1).unwrap();
    let error = check_reply_size(&text, size - 1).unwrap_err();
    assert_eq!(error.code, "MESSAGE_TOO_LARGE");

    let ledger = ledger();
    let mut expected = expected(&ledger);
    expected.unpassed_checks = set(&["unit"]);
    let error = parse_response(&text, &expected).unwrap_err();
    assert_eq!(error.code, "APPROVED_WITHOUT_CHECK");
}

#[test]
fn an_error_does_not_repeat_text_of_the_reply() {
    for (old, new) in [
        ("verdict: APPROVE", "verdict: \"secret, expected secret\""),
        ("requests[0]:", "requests[0]:\nsecret: 1"),
        ("round: 2", "round: secret"),
        ("run-01", "secret"),
    ] {
        let error = parse(&fixture("valid", "approve").replace(old, new)).unwrap_err();
        assert!(!error.message.contains("secret"), "{error}");
    }
}

#[test]
fn a_ready_message_must_answer_its_request() {
    let ledger = Ledger::default();
    let expected = expected(&ledger);
    let ready = SessionReady {
        run_id: "run-01".to_owned(),
        round: 2,
        request_id: "req-02".to_owned(),
        snapshot_id: "snap-2".to_owned(),
    };
    let text = Message::SessionReady(ready.clone()).encode().unwrap();
    assert_eq!(parse_ready(&text, &expected).unwrap(), ready);
    let other = text.replace("req-02", "req-01");
    let error = parse_ready(&other, &expected).unwrap_err();
    assert_eq!(error.code, "MESSAGE_MISMATCH");
    let response = fixture("valid", "approve");
    let error = parse_ready(&response, &expected).unwrap_err();
    assert_eq!(error.code, "WRONG_TYPE");
}

#[test]
fn every_message_of_the_runtime_round_trips() {
    let artifact = Artifact {
        id: "a1".to_owned(),
        kind: ArtifactKind::DeltaPatch,
        path: "delta.patch".to_owned(),
        file: "req-02-delta.patch".to_owned(),
        bytes: 12,
        sha256: "00".to_owned(),
        required: true,
    };
    let split = Split {
        artifact_id: "a1".to_owned(),
        path: "data/측정.json".to_owned(),
        sha256: "01".to_owned(),
        part: 1,
        parts: 2,
    };
    let request = ReviewRequest {
        run_id: "run-01".to_owned(),
        round: 2,
        request_id: "req-02".to_owned(),
        snapshot_id: "snap-2".to_owned(),
        control: None,
        previous_snapshot_id: Some("snap-1".to_owned()),
        base: "123e4".to_owned(),
        code_state: "0042".to_owned(),
        goal: Some("정확성 검토, \"오류\" 포함\n둘째 줄".to_owned()),
        criteria: vec!["a, b".to_owned(), String::new()],
        scope: vec!["src/lib.rs".to_owned()],
        out_of_scope: Vec::new(),
        resolutions: vec![Resolution {
            id: "R01".to_owned(),
            status: WorkStatus::Disputed,
            evidence: "src/lib.rs:7".to_owned(),
        }],
        checks: vec![Check {
            name: "unit".to_owned(),
            status: CheckStatus::NotRun,
            evidence_id: None,
            code_state: "0042".to_owned(),
            source: "couch-toss check".to_owned(),
        }],
        artifacts: vec![artifact.clone()],
        splits: vec![split],
    };
    let context = ContextResponse {
        run_id: "run-01".to_owned(),
        round: 2,
        request_id: "req-03".to_owned(),
        previous_request_id: "req-02".to_owned(),
        snapshot_id: "snap-2".to_owned(),
        control: None,
        items: vec![
            ContextItem {
                id: "C01".to_owned(),
                status: ContextStatus::Provided,
                artifact_id: Some("a1".to_owned()),
                sha256: Some("00".to_owned()),
                reason: None,
            },
            ContextItem {
                id: "C02".to_owned(),
                status: ContextStatus::Refused,
                artifact_id: None,
                sha256: None,
                reason: Some("outside the repository".to_owned()),
            },
        ],
        artifacts: vec![artifact],
        splits: Vec::new(),
        base: None,
        findings: vec![finding("R01")],
    };
    let continuation = Continuation {
        workflow_id: "wf-01".to_owned(),
        rotation_id: "rot-01".to_owned(),
        root_session_id: "a".to_owned(),
        source_session_id: "b".to_owned(),
        source_generation: 1,
        reason: RotationReason::EntryContext,
        observed_context_tokens: None,
        worktree: "/repository".to_owned(),
        code_state: None,
        run_id: None,
        provider: "chatgpt".to_owned(),
        project_url: None,
        chat_url: None,
        round: None,
        phase: "PREFLIGHT".to_owned(),
        snapshot_id: None,
        request_id: None,
        request_state: None,
        next_action: "DEFINE_SCOPE".to_owned(),
        goal: None,
        scope: Vec::new(),
        constraints: Vec::new(),
        findings: ledger().open().cloned().collect(),
        checks_to_repeat: vec!["unit".to_owned()],
        budgets: vec![Budget {
            name: "max_context_requests".to_owned(),
            used: 0,
            limit: 5,
        }],
        messages: vec![UserMessage {
            turn: 1,
            text: "수정해 줘\n- 첫째".to_owned(),
        }],
        omitted_turns: vec![2, 3],
        references: vec![FileReference {
            name: "handover".to_owned(),
            path: "handover.toon".to_owned(),
            sha256: "02".to_owned(),
        }],
    };
    let init = SessionInit {
        run_id: "run-01".to_owned(),
        round: 1,
        request_id: "req-01".to_owned(),
        snapshot_id: "snap-1".to_owned(),
    };
    let parts = Control::MoreParts { part: 2, parts: 3 };
    let correction = Control::FormatCorrection {
        error: "INVALID_TOON".to_owned(),
    };
    let first_part = ReviewRequest {
        control: Some(parts.clone()),
        ..request.clone()
    };
    let controlled = [parts, correction].map(|control| {
        Message::ContextResponse(ContextResponse {
            control: Some(control),
            ..context.clone()
        })
    });
    let text = controlled[1].encode().unwrap();
    let broken = text.replace("error: INVALID_TOON", "part: 1");
    assert_ne!(broken, text);
    assert!(Message::decode(&broken).is_err());
    let [next_part, correction] = controlled;
    for message in [
        Message::ReviewRequest(first_part),
        next_part,
        correction,
        Message::SessionInit(init),
        Message::ReviewRequest(request),
        Message::ContextResponse(context),
        Message::Continuation(Box::new(continuation)),
    ] {
        let text = message.encode().unwrap();
        assert!(text.starts_with("v: 1\ntype: "), "{text}");
        assert_eq!(Message::decode(&text).unwrap(), message);
    }
}
