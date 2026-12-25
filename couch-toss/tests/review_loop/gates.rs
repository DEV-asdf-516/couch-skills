use super::*;

#[test]
fn approval_needs_the_inspection_of_all_required_data() {
    if !isolated() {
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
    if !isolated() {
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
    if !isolated() {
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
    if !isolated() {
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
    if !isolated() {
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
