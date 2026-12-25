use super::*;

#[test]
fn two_findings_are_fixed_and_approved_with_a_delta() {
    if !isolated() {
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
    if !isolated() {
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
    if !isolated() {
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
    if !isolated() {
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
fn a_run_ends_only_when_nothing_is_left_to_correct() {
    if !isolated() {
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
