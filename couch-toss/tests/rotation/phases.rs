use super::*;

struct Case {
    phase: &'static str,
    work: Vec<Value>,
    reviews: Vec<Value>,
    runs: u32,
    rounds: [Option<u32>; 2],
    sends: usize,
    checks: usize,
}

fn cases() -> Vec<Case> {
    let full = |most: u64| json!({"tokens": FULL, "most": most});
    let findings = ["R1", "R2", "R3"];
    vec![
        Case {
            phase: "VERIFY_FINDINGS",
            work: vec![json!({}), json!({}), full(1), full(1)],
            reviews: vec![json!({"findings": findings}), approve(&findings)],
            runs: 1,
            rounds: [Some(1), Some(1)],
            sends: 3,
            checks: 6,
        },
        Case {
            phase: "TESTING",
            work: vec![json!({}), full(1), full(1)],
            reviews: vec![json!({"findings": findings}), approve(&findings)],
            runs: 1,
            rounds: [None, None],
            sends: 3,
            checks: 6,
        },
        Case {
            phase: "WAITING_REVIEW",
            work: Vec::new(),
            reviews: vec![
                json!({"blocked": true}),
                json!({"findings": findings}),
                json!({"blocked": true}),
                approve(&findings),
            ],
            runs: 3,
            rounds: [Some(1), Some(2)],
            sends: 3,
            checks: 6,
        },
        Case {
            phase: "REVIEW_VALIDATED",
            work: Vec::new(),
            reviews: vec![
                json!({"asks": ["C1"], "rotate": true}),
                json!({"findings": findings}),
                json!({"asks": ["C2"], "rotate": true}),
                approve(&findings),
            ],
            runs: 1,
            rounds: [Some(1), Some(2)],
            sends: 5,
            checks: 6,
        },
        Case {
            phase: "FINAL_GATE",
            work: Vec::new(),
            reviews: vec![
                json!({"findings": findings}),
                json!({"resolved": findings, "unknown": true}),
                json!({"unknown": true}),
            ],
            runs: 3,
            rounds: [Some(2), Some(3)],
            sends: 4,
            checks: 9,
        },
    ]
}

#[test]
fn the_review_continues_through_one_entry_and_two_limit_rotations_in_each_phase() {
    for case in cases() {
        let phase = case.phase;
        let fixture = Fixture::new();
        fixture.queue("work", &case.work);
        fixture.queue("reviews", &case.reviews);
        let mut report = fixture.run();
        let mut interrupted = Vec::new();
        for run in 1..case.runs {
            let (before, _) = fixture.state();
            assert_eq!(
                before.outcome,
                Some(RunOutcome::Blocked),
                "{phase}: {report}"
            );
            assert_eq!(json!(before.phase), phase);
            let workflow = fixture.guarded.workflow();
            if phase == "FINAL_GATE" {
                set_unknown_send(&workflow, Some(EffectOutcome::NotDone));
            }
            if phase == "FINAL_GATE" && run == 1 {
                let code = fixture.workspace().repository().join("code.txt");
                append(&code, &json!("edited after the approval"));
            }
            interrupted.push(before);
            request_rotation(&workflow);
            report = fixture.run();
        }
        assert!(report.contains("결과: COMPLETED"), "{phase}: {report}");
        assert!(report.contains("최초 진입 1회 / 400k 기준 2회"), "{report}");

        let rotations = fixture.rotations();
        assert_eq!(rotations.len(), 3, "{phase}");
        let mut sessions = BTreeSet::from(["a".to_owned()]);
        for rotation in &rotations {
            assert_eq!(states(rotation), complete_states(), "{phase}");
            assert!(sessions.insert(rotation.successor.clone().unwrap()));
        }
        fixture.assert_one_owner();
        assert!(report.contains(&fixture.owner().0));

        let (run, ledger) = fixture.state();
        assert_eq!(run.outcome, Some(RunOutcome::Completed));
        let last_round = case.rounds[1].unwrap_or(0).max(2);
        assert_eq!((run.rotations.len(), run.round), (3, last_round));
        let documents: Vec<_> = rotations
            .iter()
            .map(|one| fixture.continuation(one))
            .collect();
        let [entry, first, second] = &documents[..] else {
            panic!("{phase}");
        };
        assert_eq!(
            (entry.reason, &*entry.phase),
            (RotationReason::EntryContext, "INIT")
        );
        assert_eq!(
            (&entry.chat_url, entry.round, &entry.request_id),
            (&None, None, &None)
        );
        assert!(
            entry
                .messages
                .iter()
                .any(|one| one.text == "인증 모듈을 고쳐 주세요")
        );
        for (index, document) in [first, second].into_iter().enumerate() {
            assert_eq!(document.phase, phase);
            assert_eq!(document.reason, RotationReason::ContextLimit);
            assert_eq!(document.workflow_id, entry.workflow_id);
            assert_eq!(document.run_id.as_ref(), Some(&run.run_id));
            let names: Vec<_> = document.budgets.iter().map(|one| &*one.name).collect();
            assert_eq!(names, BUDGETS);
            assert_eq!(used(&document.budgets, "max_rotations"), index as u64 + 1);
            assert_eq!(used(&document.budgets, "max_format_corrections"), 0);
            assert!(document.messages.is_empty());
        }
        assert_eq!([first.round, second.round], case.rounds, "{phase}");
        for (before, document) in interrupted.iter().zip([first, second]) {
            assert_eq!(document.request_id, before.request_id, "{phase}");
            for (name, count) in [
                ("max_context_requests", before.context_requests),
                ("max_no_progress_rounds", before.no_progress_rounds),
            ] {
                assert_eq!(used(&document.budgets, name), u64::from(count), "{phase}");
            }
        }
        if first.round == second.round {
            assert_eq!(first.request_id, second.request_id, "{phase}");
            assert_eq!(first.snapshot_id, second.snapshot_id, "{phase}");
            let name = "max_no_progress_rounds";
            assert_eq!(used(&first.budgets, name), used(&second.budgets, name));
        }
        if phase == "VERIFY_FINDINGS" {
            assert_eq!((first.findings.len(), second.findings.len()), (3, 3));
            assert_eq!(second.findings[0].evidence.as_deref(), Some("code.txt"));
            assert_eq!(first.chat_url.as_deref(), Some(CHAT));
        }
        assert_eq!(ledger.findings().len(), 3);

        let mut commands = fixture.seen("commands");
        let count = |name: &str| commands.iter().filter(|one| one[0] == name).count();
        let counts = [count("scope"), count("resolve"), count("check")];
        assert_eq!(counts, [1, 3, case.checks], "{phase}: {commands:?}");
        commands.sort_by_key(Value::to_string);
        commands.dedup();
        assert_eq!(commands.len(), 1 + 3 + 3);

        let browser = fixture.seen("browser");
        let sends = browser.iter().filter(|one| one["is_send"] == true);
        let sends: Vec<_> = sends.map(|one| text(&one["request"])).collect();
        let distinct: BTreeSet<_> = sends.iter().collect();
        assert_eq!(sends.len(), distinct.len(), "{phase}");
        assert_eq!(sends.len(), case.sends, "{phase}");
        for document in [first, second] {
            let request = document.request_id.as_ref();
            assert!(request.is_none_or(|request| sends.contains(request)));
        }
        assert!(browser[1..].iter().all(|one| one["chat"] == CHAT));

        for turn in fixture.seen("turns") {
            let arguments: Vec<_> = turn["arguments"]
                .as_array()
                .unwrap()
                .iter()
                .map(text)
                .collect();
            let value = |name: &str| {
                let position = arguments.iter().position(|one| one == name).unwrap();
                arguments[position + 1].as_str()
            };
            assert_eq!(value("--model"), "claude-opus-5-5");
            assert_eq!(value("--effort"), "high");
            assert_eq!(value("--permission-mode"), "acceptEdits");
            assert!(
                !arguments
                    .iter()
                    .any(|one| one == "--fork-session" || one == "a")
            );
            assert_eq!(value("--output-format"), "stream-json");
            let prompt = text(&turn["prompt"]);
            assert!(
                prompt.contains("Nobody reads or answers questions in this session"),
                "{prompt}"
            );
        }
        let first_turns = fixture.seen("turns");
        let first_turns = first_turns
            .iter()
            .filter(|one| one["attachment"].is_string());
        let with_turns: BTreeSet<_> = fixture
            .seen("turns")
            .iter()
            .map(|one| text(&one["session"]))
            .collect();
        assert_eq!(first_turns.count(), with_turns.len(), "{phase}");
    }
}

#[test]
fn the_first_prompt_of_a_successor_attaches_its_continuation() {
    for directory in [".git", "git directory"] {
        let fixture = Fixture::new();
        let repository = fixture.workspace().repository();
        if directory != ".git" {
            let moved = fixture.workspace().path(directory);
            fs::rename(repository.join(".git"), &moved).unwrap();
            fs::write(
                repository.join(".git"),
                format!("gitdir: {}\n", moved.display()),
            )
            .unwrap();
        }
        fixture.queue(
            "work",
            &[json!({}), json!({"tokens": FULL}), json!({"deny": true})],
        );
        fixture.queue("reviews", &[json!({"findings": ["R1"]})]);
        fixture.run();
        assert_eq!(fixture.guarded.stop_code(), "BLOCKED_PERMISSION");
        fixture.assert_one_owner();
        assert_eq!(fixture.seen("start-answers").len(), 3);

        let rotations = fixture.rotations();
        let turns = fixture.seen("turns");
        assert_eq!((rotations.len(), turns.len()), (2, 3));
        for (rotation, turn) in rotations.iter().zip([&turns[0], &turns[2]]) {
            let workflow = fixture.guarded.workflow();
            let file = rotation.file("continuation.toon");
            let path = workflow.directory().join(&file);
            assert!(path.is_absolute() && path.to_string_lossy().contains(directory));
            let prompt = text(&turn["prompt"]);
            assert!(prompt.starts_with(&format!("@\"{}\"\n", path.display())));
            assert!(prompt.contains("If the attachment is cut, read the rest of that file"));
            let continuation = workflow.read_text(&file).unwrap().unwrap();
            assert_eq!(turn["attachment"], continuation);
            assert!(!prompt.contains(&continuation));
        }
        assert!(turns[1]["attachment"].is_null());
        assert!(!text(&turns[1]["prompt"]).contains("CONTINUATION"));
    }
}
