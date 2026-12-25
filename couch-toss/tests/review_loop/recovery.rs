use super::*;

#[test]
fn a_new_run_reuses_the_chat_and_an_independent_session_gets_its_own() {
    if !isolated() {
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
    if !isolated() {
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
    if !isolated() {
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
fn an_old_interrupted_run_continues_without_its_large_files() {
    if !isolated() {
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
    if !isolated() {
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
    if !isolated() {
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
    if !isolated() {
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
    if !isolated() {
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
    if !isolated() {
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
