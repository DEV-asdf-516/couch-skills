use super::*;

#[test]
fn a_run_recovers_after_its_process_died_around_the_transfer() {
    for (problem, starts) in [("kill before transfer", 2), ("kill after transfer", 1)] {
        let fixture = Fixture::new();
        fixture.queue("starts", &[json!({"problem": problem})]);
        fixture.queue("work", &[json!({"deny": true})]);
        let output = fixture.run_with_tasks(json!([]));
        assert!(!output.status.success() && output.stdout.is_empty());
        let killed = fixture.owner();
        assert_eq!(killed.0 == "a", starts == 2, "{problem}");
        assert!(fixture.seen("turns").is_empty());

        fixture.run();
        assert_eq!(
            fixture.guarded.stop_code(),
            "BLOCKED_PERMISSION",
            "{problem}"
        );
        let rotations = fixture.rotations();
        assert_eq!((rotations.len(), rotations[0].starts), (1, starts));
        assert_eq!(states(&rotations[0]), complete_states());
        assert_eq!(attempts(&rotations[0]).len(), starts as usize);
        let turns = fixture.seen("turns");
        assert_eq!(turns.len(), 1);
        assert!(turns[0]["attachment"].is_string());
        assert_eq!(fixture.guarded.latest_run().rotations.len(), 1);
        assert_eq!(starts == 1, fixture.owner() == killed);
        fixture.assert_one_owner();
    }
}

#[test]
fn a_context_request_counts_for_its_round_also_after_a_rotation() {
    let fixture = Fixture::new();
    let findings = ["R1", "R2"];
    let full = json!({"tokens": FULL, "most": 1});
    fixture.queue("work", &[json!({}), json!({}), full]);
    let reviews = [
        json!({"asks": ["C1"]}),
        json!({"findings": findings}),
        approve(&findings),
    ];
    fixture.queue("reviews", &reviews);
    let report = fixture.run();
    assert!(report.contains("결과: COMPLETED"), "{report}");
    let rotations = fixture.rotations();
    assert_eq!(rotations.len(), 2);
    let budgets = fixture.continuation(&rotations[1]).budgets;
    assert_eq!(used(&budgets, "max_context_requests"), 1);
    let (run, _) = fixture.state();
    assert_eq!((run.round, run.context_requests), (2, 0));
}

#[test]
fn the_configuration_file_stays_left_out_after_a_rotation() {
    let fixture = Fixture::new();
    let transcript = fs::read_to_string(fixture.guarded.transcript()).unwrap();
    let without_work: String = transcript
        .lines()
        .filter(|line| !line.contains("\"uuid\":\"w"))
        .map(|line| format!("{}\n", line.replace("\"w3\"", "\"s3\"")))
        .collect();
    fs::write(fixture.guarded.transcript(), without_work).unwrap();
    let action: Value = serde_json::from_str(&fixture.run()).unwrap();
    assert_eq!(action["action"], "DEFINE_SCOPE");
    let run = text(&action["run"]);
    let script = Script {
        directory: fixture.workspace().path(""),
        arguments: Vec::new(),
    };
    let listed = script.run_couch_toss("a", &["scope", "--run", &run]);
    assert_eq!(listed["changed"], json!(["code.txt"]));
    let scope = json!({"goal": "검토", "criteria": ["정확성"], "paths": ["."], "checks": []});
    let input = fixture.workspace().path("scope.json");
    fs::write(&input, scope.to_string()).unwrap();
    let output = fixture
        .workspace()
        .command(env!("CARGO_BIN_EXE_couch-toss"))
        .env("CLAUDE_CODE_SESSION_ID", "a")
        .args(["scope", "--confirm", "--run", &run])
        .stdin(File::open(input).unwrap())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));

    request_rotation(&fixture.guarded.workflow());
    let reviews = [json!({"findings": ["R1"]}), approve(&["R1"])];
    fixture.queue("reviews", &reviews);
    let report = fixture.run();
    assert!(report.contains("결과: COMPLETED"), "{report}");
    assert!(!report.contains("config.yml"), "{report}");
    assert_eq!(fixture.owner().1, 2);
    let workflow = fixture.guarded.workflow();
    for number in [1, 2] {
        let round = workflow.read::<Round>(&round_file(&run, number));
        let manifest = &round.unwrap().unwrap().value.manifests[0];
        assert!(manifest.out_of_scope.is_empty());
        let directory = workflow
            .directory()
            .join(format!("runs/{run}/rounds/{number}"));
        let patch = fs::read_to_string(directory.join(&manifest.artifacts[0].file)).unwrap();
        assert!(patch.contains("code.txt") && !patch.contains("config.yml"));
    }
}

#[test]
fn the_root_session_widens_the_scope_only_while_the_run_is_stopped() {
    let fixture = Fixture::new();
    let late = json!({"nothing": true, "late_kill": true, "late_tokens": FULL});
    fixture.queue("work", &[late, json!({"deny": true})]);
    let output = fixture.run_with_tasks(json!([]));
    assert!(!output.status.success());
    assert_ne!(fixture.owner().0, "a");
    let run = fixture.guarded.latest_run().run_id;
    let scope = json!({"goal": "검토", "criteria": ["정확성"], "paths": ["."], "checks": []});
    let input = fixture.workspace().path("scope.json");
    fs::write(&input, scope.to_string()).unwrap();
    let confirm = || {
        fixture
            .workspace()
            .command(env!("CARGO_BIN_EXE_couch-toss"))
            .env("CLAUDE_CODE_SESSION_ID", "a")
            .args(["scope", "--confirm", "--run", &run])
            .stdin(File::open(&input).unwrap())
            .output()
            .unwrap()
    };
    let open = confirm();
    assert!(!open.status.success());
    assert!(
        stderr(&open).contains("SESSION_RETIRED"),
        "{}",
        stderr(&open)
    );

    fixture.run();
    assert_eq!(fixture.guarded.stop_code(), "BLOCKED_PERMISSION");
    let stopped = confirm();
    assert!(stopped.status.success(), "{}", stderr(&stopped));
    let workflow = fixture.guarded.workflow();
    let file = format!("runs/{run}/scope.json");
    let stored = workflow.read::<Value>(&file).unwrap().unwrap().value;
    assert_eq!(stored["paths"], json!(["."]));
    assert_eq!(stored["leaves_out_config"], json!(false));
}

#[test]
fn a_call_a_hook_refused_with_its_reason_leaves_the_work_to_the_session() {
    const HOOK: &str = "PreToolUse:Bash hook error: [.claude/hooks/guard.sh]: blocked: ask the user before deleting files";
    const PERMISSION: &str =
        "Claude requested permissions to use Bash, but you haven't granted it yet.";
    let fixture = Fixture::new();
    fixture.queue("work", &[json!({"refused": HOOK})]);
    fixture.queue("reviews", &[approve(&[])]);
    let report = fixture.run();
    assert!(report.contains("결과: COMPLETED"), "{report}");

    for step in [
        json!({"refused": PERMISSION}),
        json!({"refused": HOOK, "deny": true}),
    ] {
        let fixture = Fixture::new();
        fixture.queue("work", &[step]);
        let report = fixture.run();
        assert_eq!(
            fixture.guarded.stop_code(),
            "BLOCKED_PERMISSION",
            "{report}"
        );
        assert!(report.contains(DENIED), "{report}");
        assert_eq!(fixture.seen("turns").len(), 1);
    }
}

#[test]
fn a_session_that_continues_work_sees_the_configuration_file() {
    let fixture = Fixture::new();
    fixture.queue("reviews", &[approve(&[])]);
    let report = fixture.run();
    assert!(report.contains("결과: COMPLETED"), "{report}");
    assert!(
        report.contains("범위 밖 변경 .couch/config.yml"),
        "{report}"
    );
    let listed = &fixture.seen("listed")[0]["changed"];
    assert_eq!(*listed, json!([".couch/config.yml", "code.txt"]));
}

#[test]
fn a_rotation_continues_at_its_stored_state() {
    for stored in 1..=5 {
        let fixture = Fixture::new();
        fixture.queue("starts", &[json!({"problem": "kill before transfer"})]);
        fixture.queue("work", &[json!({"deny": true})]);
        fixture.run_with_tasks(json!([]));
        let workflow = fixture.guarded.workflow();
        let file = workflow.read::<Rotations>(ROTATIONS_FILE).unwrap().unwrap();
        let mut rotations = file.value;
        let rotation = &mut rotations.entries[0];
        rotation.states.truncate(stored);
        rotation.states.iter_mut().for_each(|step| step.at = 1);
        if stored < 5 {
            (rotation.starts, rotation.successor) = (0, None);
        }
        if stored < 4 {
            rotation.manifest_sha256 = None;
        }
        let handover = rotation.manifest_sha256.clone();
        workflow
            .write(ROTATIONS_FILE, 1, file.version, rotations)
            .unwrap();

        fixture.run();
        let rotation = fixture.rotations().pop().unwrap();
        assert_eq!(states(&rotation), complete_states(), "{stored}");
        assert!(rotation.states[..stored].iter().all(|step| step.at == 1));
        assert!(rotation.states[stored..].iter().all(|step| step.at > 1));
        assert!(handover.is_none() || rotation.manifest_sha256 == handover);
        assert_eq!(fixture.seen("turns").len(), 1);
        fixture.assert_one_owner();
    }
}

#[test]
fn a_run_after_a_dead_supervisor_counts_the_turn_that_ended_meanwhile() {
    let fixture = Fixture::new();
    let late = json!({"nothing": true, "late_kill": true});
    fixture.queue("work", &[late, json!({"nothing": true})]);
    let output = fixture.run_with_tasks(json!([]));
    assert!(!output.status.success() && output.stdout.is_empty());
    assert_eq!(fixture.guarded.latest_run().turns_without_progress, 0);

    fixture.run();
    let run = fixture.guarded.latest_run();
    assert_eq!(run.outcome, Some(RunOutcome::LimitReached));
    assert_eq!(run.stop.unwrap().code, "max_no_progress_rounds");
    assert_eq!(run.turns_without_progress, 2);
    assert_eq!(fixture.seen("turns").len(), 2);

    let fixture = Fixture::new();
    let late = json!({"nothing": true, "late_kill": true, "late_tokens": FULL});
    fixture.queue("work", &[late, json!({"deny": true})]);
    let output = fixture.run_with_tasks(json!([]));
    assert!(!output.status.success() && output.stdout.is_empty());
    let successor = fixture.owner().0;
    assert_eq!(fixture.rotations().len(), 1);

    fixture.run();
    assert_eq!(fixture.guarded.stop_code(), "BLOCKED_PERMISSION");
    let rotations = fixture.rotations();
    assert_eq!(rotations.len(), 2);
    assert_eq!(rotations[1].request.source_session, successor);
    assert_eq!(rotations[1].request.tokens, Some(FULL));
    assert_eq!(fixture.guarded.latest_run().turns_without_progress, 0);
    fixture.assert_one_owner();
}

#[test]
fn a_run_from_the_retired_session_supervises_the_recorded_successor() {
    let fixture = Fixture::new();
    fixture.queue(
        "work",
        &[json!({"kill": true}), json!({}), json!({"deny": true})],
    );
    let output = fixture.run_with_tasks(json!([]));
    assert!(!output.status.success() && output.stdout.is_empty());
    let successor = fixture.owner();
    assert_eq!(fixture.guarded.latest_run().phase, Phase::Init);

    let report = fixture.run();
    assert_eq!(fixture.guarded.stop_code(), "BLOCKED_PERMISSION");
    assert_eq!(fixture.owner(), successor);
    assert!(report.contains(&successor.0));
    let turns = fixture.seen("turns");
    assert!(
        turns
            .iter()
            .all(|turn| turn["session"] == json!(successor.0))
    );
    let resumed = turns[1]["arguments"].as_array().unwrap();
    assert!(resumed.contains(&json!("--resume")));
    let actions: Vec<_> = turns
        .iter()
        .map(|turn| text(&turn["action"]["action"]))
        .collect();
    assert_eq!(actions, ["DEFINE_SCOPE", "DEFINE_SCOPE", "RUN_CHECKS"]);
    fixture.assert_one_owner();
    let edit = fixture.guarded.input("a", "Edit", json!({}));
    assert_eq!(fixture.guarded.hook(&edit), "");
    let owner = fixture.guarded.workflow().read::<Owner>(OWNER_FILE);
    assert_eq!(owner.unwrap().unwrap().value.active_session, successor.0);
}
