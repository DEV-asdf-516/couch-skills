use std::collections::BTreeSet;

use couch_handover::model::Error;
use couch_toss::ledger::{Ledger, ReviewerStatus};
use couch_toss::protocol::{Expected, ReviewResponse, WorkStatus, parse_response};

const NONE: &str = ": []";

fn response(
    ledger: &Ledger,
    round: u32,
    verdict: &str,
    findings: &str,
    resolved: &str,
) -> Result<ReviewResponse, Error> {
    let text = format!(
        "v: 1\ntype: REVIEW_RESPONSE\nrun_id: run-1\nround: {round}\nrequest_id: req-{round}\nsnapshot_id: snap-{round}\nverdict: {verdict}\nfindings{findings}\nresolved{resolved}\nrequests: []\nverification: []\n"
    );
    let expected = Expected {
        run_id: "run-1",
        round,
        request_id: &format!("req-{round}"),
        snapshot_id: &format!("snap-{round}"),
        ledger,
        artifacts: BTreeSet::new(),
        uninspected_artifacts: BTreeSet::new(),
        unpassed_checks: BTreeSet::new(),
    };
    parse_response(&text, &expected)
}

fn findings(rows: &[&str]) -> String {
    let count = rows.len();
    let rows = rows.join("\n  ");
    format!("[{count}]{{id,severity,path,line,issue,fix}}:\n  {rows}")
}

fn resolved(row: &str) -> String {
    format!("[1]{{id,status}}:\n  {row}")
}

fn report(ledger: &mut Ledger, round: u32, rows: &[&str]) {
    let response = response(ledger, round, "CHANGES_REQUESTED", &findings(rows), NONE).unwrap();
    ledger.apply(&response);
}

fn status(ledger: &Ledger, id: &str) -> ReviewerStatus {
    ledger.find(id).unwrap().status
}

#[test]
fn a_disputed_finding_closes_only_with_the_withdrawal_of_the_reviewer() {
    let mut ledger = Ledger::default();
    report(&mut ledger, 1, &["R01,P1,src/a.rs,3,누락,추가"]);
    assert!(ledger.find("R01").unwrap().needs_work());
    ledger
        .resolve("R01", WorkStatus::Disputed, "src/a.rs:9, 이미 처리됨", 1)
        .unwrap();
    let finding = ledger.find("R01").unwrap();
    assert_eq!(finding.status, ReviewerStatus::Open);
    assert_eq!(finding.work_status, Some(WorkStatus::Disputed));
    assert_eq!(finding.evidence.as_deref(), Some("src/a.rs:9, 이미 처리됨"));
    assert!(!finding.needs_work());

    let before = ledger.clone();
    let error = response(&ledger, 2, "APPROVE", NONE, NONE).unwrap_err();
    assert_eq!(error.code, "APPROVED_WITH_OPEN_FINDING");
    let error = response(&ledger, 2, "APPROVE", NONE, &resolved("R01,FIXED")).unwrap_err();
    assert_eq!(error.code, "INVALID_VALUE");
    assert_eq!(ledger, before);

    let withdrawal = response(&ledger, 2, "APPROVE", NONE, &resolved("R01,WITHDRAWN")).unwrap();
    assert_eq!(status(&ledger, "R01"), ReviewerStatus::Open);
    ledger.apply(&withdrawal);
    assert_eq!(status(&ledger, "R01"), ReviewerStatus::Withdrawn);
    assert_eq!(ledger.open().count(), 0);

    let after = ledger.clone();
    ledger.apply(&withdrawal);
    assert_eq!(ledger, after);
    let error = ledger
        .resolve("R01", WorkStatus::Fixed, "x", 2)
        .unwrap_err();
    assert_eq!(error.code, "FINDING_CLOSED");
}

#[test]
fn a_repeated_finding_keeps_its_first_id() {
    let mut ledger = Ledger::default();
    report(&mut ledger, 1, &["R01,P1,src/a.rs,3,누락,추가"]);
    ledger
        .resolve("R01", WorkStatus::Fixed, "src/a.rs:3", 1)
        .unwrap();
    report(&mut ledger, 2, &["R05,P2,src/a.rs,8,\" 누락 \",다시 추가"]);
    assert_eq!(ledger.findings().len(), 1);
    let finding = ledger.find("R05").unwrap();
    assert_eq!((finding.id.as_str(), finding.line), ("R01", 8));
    assert_eq!(finding.work_status, Some(WorkStatus::Fixed));
    assert!(finding.needs_work());

    report(&mut ledger, 3, &["R01,P2,src/b.rs,1,설명 변경,수정"]);
    assert_eq!(ledger.findings().len(), 1);
    assert_eq!(ledger.find("R01").unwrap().path, "src/b.rs");

    let closed = response(&ledger, 4, "APPROVE", NONE, &resolved("R05,RESOLVED")).unwrap();
    ledger.apply(&closed);
    assert_eq!(status(&ledger, "R01"), ReviewerStatus::Resolved);
}

#[test]
fn a_finding_that_is_not_a_repeat_stays_separate() {
    let mut ledger = Ledger::default();
    let first = "R01,P1,src/a.rs,3,누락,추가";
    report(&mut ledger, 1, &[first, "R02,P1,src/a.rs,50,누락,추가"]);
    assert_eq!(ledger.findings().len(), 2);

    report(
        &mut ledger,
        2,
        &[
            first,
            "R02,P1,src/a.rs,50,누락,추가",
            "R03,P1,src/a.rs,90,누락,추가",
            "R04,P1,src/b.rs,3,누락,추가",
            "R05,P1,src/a.rs,3,누락됨,추가",
        ],
    );
    assert_eq!(ledger.findings().len(), 5);

    let closed = "[5]{id,status}:\n  R01,RESOLVED\n  R02,RESOLVED\n  R03,RESOLVED\n  R04,RESOLVED\n  R05,RESOLVED";
    let closed = response(&ledger, 3, "APPROVE", NONE, closed).unwrap();
    ledger.apply(&closed);
    report(&mut ledger, 4, &["R06,P1,src/a.rs,3,누락,추가"]);
    assert_eq!(ledger.find("R06").unwrap().id, "R06");
    assert_eq!(status(&ledger, "R01"), ReviewerStatus::Resolved);
}

#[test]
fn a_work_status_needs_a_known_finding_and_evidence() {
    let mut ledger = Ledger::default();
    report(&mut ledger, 1, &["R01,P1,src/a.rs,3,누락,추가"]);
    let before = ledger.clone();
    for (id, evidence, code) in [
        ("R09", "src/a.rs:3", "FINDING_NOT_FOUND"),
        ("R01", " ", "EVIDENCE_REQUIRED"),
    ] {
        let error = ledger
            .resolve(id, WorkStatus::Fixed, evidence, 1)
            .unwrap_err();
        assert_eq!(error.code, code);
    }
    assert_eq!(ledger, before);
}

#[test]
fn the_ledger_round_trips_as_toon() {
    let mut ledger = Ledger::default();
    let text = ledger.encode().unwrap();
    assert_eq!(Ledger::decode(&text).unwrap(), ledger);

    report(
        &mut ledger,
        1,
        &[
            "R01,P0,src/a.rs,3,\"쉼표, \\\"인용\\\"\\n개행\",추가",
            "R02,P3,b,1,x,y",
        ],
    );
    ledger
        .resolve("R02", WorkStatus::Blocked, "권한 없음", 1)
        .unwrap();
    report(&mut ledger, 2, &["R07,P3,b,1,x,y"]);
    let text = ledger.encode().unwrap();
    assert!(text.starts_with("v: 1\nfindings[2]{id,severity,"), "{text}");
    assert_eq!(Ledger::decode(&text).unwrap(), ledger);

    let broken = text.replacen("[2]", "[3]", 1);
    assert_eq!(Ledger::decode(&broken).unwrap_err().code, "INVALID_TOON");
}
