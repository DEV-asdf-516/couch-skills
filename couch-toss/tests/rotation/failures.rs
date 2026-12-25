use super::*;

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
