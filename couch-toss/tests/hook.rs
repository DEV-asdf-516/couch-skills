mod support;

#[path = "fixtures/sessions/guarded.rs"]
mod guarded;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use couch_toss::protocol::RotationReason;
use couch_toss::store::{
    ROTATION_FILE, ROTATIONS_FILE, Rotation, RotationRequest, RotationState, Rotations,
    SessionRecord, Store,
};
use guarded::{Guarded, RUN};
use serde_json::{Value, json};
use support::stderr;

const TOOLS: [&str; 5] = ["Edit", "Bash", "Read", "Grep", "Glob"];

fn started() -> Guarded {
    let guarded = Guarded::new();
    guarded.use_fixture("startup", "a");
    let output = guarded.run("a", &[]);
    let action = String::from_utf8(output.stdout.clone()).unwrap();
    assert!(
        action.contains("DEFINE_SCOPE"),
        "{action}{}",
        stderr(&output)
    );
    guarded
}

fn denied(guarded: &Guarded, session: &str) -> Vec<&'static str> {
    let is_denied = |tool: &&str| {
        let input = guarded.input(session, tool, json!({"command": "/bin/ls"}));
        let decision = guarded.hook(&input);
        if decision.is_empty() {
            return false;
        }
        let decision: Value = serde_json::from_str(&decision).unwrap();
        let output = &decision["hookSpecificOutput"];
        assert_eq!(output["hookEventName"], "PreToolUse");
        assert_eq!(output["permissionDecision"], "deny");
        assert!(
            !output["permissionDecisionReason"]
                .as_str()
                .unwrap()
                .is_empty()
        );
        true
    };
    TOOLS.into_iter().filter(|tool| is_denied(tool)).collect()
}

fn request_rotation(guarded: &Guarded, generation: u64) {
    let request = RotationRequest {
        run_id: guarded.latest_run().run_id,
        reason: RotationReason::ContextLimit,
        source_session: "a".to_owned(),
        tokens: Some(400_000),
        overshoot_tokens: Some(0),
        requested_at: 1,
    };
    guarded
        .workflow()
        .write(ROTATION_FILE, generation, 0, Some(request))
        .unwrap();
}

#[test]
fn only_the_active_owner_without_a_pending_rotation_may_work() {
    let guarded = started();
    assert!(denied(&guarded, "a").is_empty());
    request_rotation(&guarded, 1);
    assert_eq!(denied(&guarded, "a"), TOOLS);

    let guarded = started();
    guarded.change_owner("b", 2);
    assert_eq!(denied(&guarded, "a"), ["Edit", "Bash"]);
    guarded.call_hook("a");
    assert_eq!(denied(&guarded, "a"), ["Edit", "Bash"]);
    guarded.call_hook("b");
    assert!(denied(&guarded, "b").is_empty());
    request_rotation(&guarded, 2);
    assert_eq!(denied(&guarded, "a"), ["Edit", "Bash"]);
    assert_eq!(denied(&guarded, "b"), TOOLS);
}

#[test]
fn a_pending_rotation_leaves_only_run_status_and_stop_to_the_active_session() {
    let guarded = started();
    request_rotation(&guarded, 1);
    let is_denied = |command: &str| {
        let input = guarded.input("a", "Bash", json!({"command": command}));
        guarded.hook(&input).contains("deny")
    };
    for command in [RUN, "couch-toss status", "couch-toss stop"] {
        assert!(!is_denied(command), "{command}");
    }
    for command in [
        "couch-toss",
        "couch-toss setup chatgpt",
        "couch-toss scope --run run-1",
        "couch-toss check unit --run run-1",
        "couch-toss resolve R01 FIXED --run run-1 --evidence run",
        "couch-toss allow run 0",
        "couch-toss clip arm",
        "couch-toss hook",
        "couch-toss run chatgpt; /bin/ls",
    ] {
        assert!(is_denied(command), "{command}");
    }

    guarded.change_owner("a", 3);
    assert!(is_denied("couch-toss check unit --run run-1"));
    assert_eq!(denied(&guarded, "a"), TOOLS);
}

#[test]
fn an_old_generation_of_the_active_session_is_denied() {
    let guarded = started();
    guarded.call_hook("a");
    guarded.change_owner("a", 3);
    assert_eq!(denied(&guarded, "a"), ["Edit", "Bash"]);
    guarded.call_hook("a");
    assert!(denied(&guarded, "a").is_empty());
}

#[test]
fn a_retired_session_may_call_only_couch_toss_itself() {
    let guarded = started();
    guarded.change_owner("b", 2);
    let decide = |command: &str| {
        let input = guarded.input("a", "Bash", json!({"command": command}));
        guarded.hook(&input)
    };
    for command in [
        RUN,
        "couch-toss status",
        "/opt/bin/couch-toss stop",
        "couch-toss resolve R01 FIXED --run run-1 --evidence 'a; b && $(c)'",
    ] {
        assert_eq!(decide(command), "", "{command}");
    }
    for command in [
        "couch-toss status; /bin/rm -rf .",
        "couch-toss status && /bin/ls",
        "couch-toss status | /bin/cat",
        "couch-toss status > code.txt",
        "couch-toss status\n/bin/ls",
        "couch-toss \"$(/bin/ls)\"",
        "couch-toss `/bin/ls`",
        "couch-toss $HOMEX",
        "couch-toss 'open",
        "not-couch-toss status",
        "/bin/ls couch-toss",
    ] {
        assert!(decide(command).contains("deny"), "{command}");
    }
}

#[test]
fn other_sessions_worktrees_and_finished_workflows_see_no_effect() {
    let guarded = started();
    request_rotation(&guarded, 1);
    assert!(denied(&guarded, "unrelated").is_empty());
    let other = guarded.workspace.path("other");
    let path = other.to_str().unwrap();
    guarded.workspace.git(&["worktree", "add", "--quiet", path]);
    for directory in [other, guarded.workspace.path("home")] {
        let mut input = guarded.input("a", "Edit", json!({}));
        input["cwd"] = json!(directory);
        assert_eq!(guarded.hook(&input), "");
    }
    let output = guarded.couch_toss(&["stop"], "a", &[]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(denied(&guarded, "a").is_empty());
}

#[test]
fn unreadable_state_denies_only_registered_sessions() {
    for file in ["owner.json", "workflow.json", "rotation.json"] {
        let guarded = started();
        fs::write(guarded.workflow().directory().join(file), "{").unwrap();
        assert_eq!(denied(&guarded, "a"), TOOLS, "{file}");
        assert!(denied(&guarded, "unrelated").is_empty(), "{file}");
    }
    let guarded = started();
    for entry in fs::read_dir(guarded.workspace.state().join("sessions")).unwrap() {
        fs::write(entry.unwrap().path(), "{").unwrap();
    }
    assert_eq!(denied(&guarded, "a"), TOOLS);
}

#[test]
fn a_session_of_a_workflow_is_denied_when_its_state_is_missing() {
    let guarded = started();
    let sessions = guarded.workspace.state().join("sessions");
    let files: Vec<_> = fs::read_dir(&sessions).unwrap().collect();
    for entry in files {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    assert_eq!(denied(&guarded, "a"), TOOLS);
    assert!(denied(&guarded, "unrelated").is_empty());
    guarded.call_hook("a");
    assert!(denied(&guarded, "a").is_empty());

    let guarded = started();
    fs::remove_file(guarded.workflow().directory().join("workflow.json")).unwrap();
    assert_eq!(denied(&guarded, "a"), TOOLS);
    assert!(denied(&guarded, "unrelated").is_empty());
}

#[test]
fn only_the_call_of_run_can_admit_a_run() {
    let guarded = started();
    let record = || guarded.store().session("a").unwrap().unwrap();
    guarded.call_hook("a");
    assert_eq!(record().call.as_deref(), Some("toolu_run"));
    let input = guarded.input("a", "Bash", json!({"command": "couch-toss status"}));
    assert_eq!(guarded.hook(&input), "");
    assert_eq!(record().call, None);
}

#[test]
fn the_hook_records_the_call_and_the_end_of_the_turn() {
    let guarded = started();
    let record = || guarded.store().session("a").unwrap().unwrap();
    assert_eq!(record().permission_mode, "acceptEdits");
    assert_eq!(record().effort.as_deref(), Some("high"));
    assert_eq!(record().call, None);

    let run = json!({"id": "1", "type": "shell", "command": RUN});
    let other = json!({"id": "2", "type": "shell", "command": "/bin/sleep 9"});
    let agent = json!({"id": "3", "type": "subagent"});
    for (tasks, remains) in [
        (json!([]), false),
        (json!([run]), false),
        (json!([run, other]), true),
        (json!([agent]), true),
        (Value::Null, true),
    ] {
        let mut input = guarded.input("a", "", json!({}));
        input["hook_event_name"] = json!("Stop");
        input["background_tasks"] = tasks;
        assert_eq!(guarded.hook(&input), "");
        assert_eq!(record().stopped.unwrap().has_background_tasks, remains);
        input["session_id"] = json!("unrelated");
        assert_eq!(guarded.hook(&input), "");
    }
    assert!(!guarded.store().has_session("unrelated"));
    assert!(denied(&guarded, "a").is_empty());
    assert_eq!(record().stopped, None);
}

#[test]
fn the_original_session_can_approve_only_a_reported_block_after_rotation() {
    use couch_toss::outbound::{APPROVALS_FILE, Approvals, scan, sha256};
    use couch_toss::store::{RunOutcome, StopReason};

    let guarded = started();
    let workflow = guarded.workflow();
    let mut run = guarded.latest_run();
    let bytes = b"person@company.com";
    let hash = sha256(bytes);
    let allow = |session: &str, path: &str, hash: &str| {
        guarded.couch_toss(&["allow", path, hash], session, &[])
    };
    guarded.change_owner("b", 2);
    guarded.change_owner("c", 3);
    assert!(stderr(&allow("a", "file one", &hash)).contains("SESSION_RETIRED"));
    let error = scan("file one", bytes, &Approvals::default()).unwrap_err();
    let stop = StopReason {
        code: error.code.into(),
        message: error.message,
    };
    couch_toss::run::end(&workflow, 3, &mut run, RunOutcome::Blocked, Some(stop)).unwrap();
    for output in [
        allow("b", "file one", &hash),
        allow("a", "one", &hash),
        allow("a", "file one", &sha256(b"different")),
    ] {
        assert!(!output.status.success());
    }
    assert!(
        workflow
            .read::<Approvals>(APPROVALS_FILE)
            .unwrap()
            .is_none()
    );
    let output = allow("a", "file one", &hash);
    assert!(output.status.success(), "{}", stderr(&output));
    let approvals = workflow
        .read::<Approvals>(APPROVALS_FILE)
        .unwrap()
        .unwrap()
        .value;
    scan("file one", bytes, &approvals).unwrap();
    assert!(scan("file one", b"new@company.com", &approvals).is_err());
    assert_eq!(guarded.latest_run(), run);
    let resolve = guarded.couch_toss(
        &[
            "resolve",
            "R25",
            "FIXED",
            "--run",
            &run.run_id,
            "--evidence",
            "checked",
        ],
        "c",
        &[],
    );
    assert!(
        stderr(&resolve).contains("RUN_STOPPED"),
        "{}",
        stderr(&resolve)
    );
    assert!(stderr(&resolve).contains("original session"));
}

#[test]
fn cleanup_accepts_only_a_full_successor_uuid() {
    for id in ["", "a", "not-a-session", "12345678901234567890123456789012"] {
        assert_eq!(
            couch_toss::session::end_session(id).unwrap_err().code,
            "RECOVERY_REQUIRED"
        );
    }
}

#[test]
fn a_session_that_never_got_the_work_is_ended_by_its_start_hook() {
    let cases = [
        ("blocked", false),
        ("replaced", false),
        ("transferred", true),
    ];
    for (case, starts) in cases {
        let guarded = started();
        let workflow = guarded.workflow();
        let successor = uuid::Uuid::new_v4().to_string();
        guarded.change_owner(&successor, 2);
        let record = guarded.store().session("a").unwrap().unwrap();
        let record = SessionRecord {
            session: successor.clone(),
            ..record
        };
        let register = |_| Some(record);
        guarded
            .store()
            .change_session_of(&workflow, &successor, register)
            .unwrap();
        let mut rotation = Rotation {
            rotation_id: "rot-1".to_owned(),
            run_id: guarded.latest_run().run_id,
            request: RotationRequest {
                run_id: guarded.latest_run().run_id,
                reason: RotationReason::ContextLimit,
                source_session: "a".to_owned(),
                tokens: None,
                overshoot_tokens: None,
                requested_at: 1,
            },
            source_generation: 2,
            model: "claude-opus-5-5".to_owned(),
            starts: 0,
            successor: None,
            code_state: None,
            manifest_sha256: None,
            tokens_after: None,
            states: Vec::new(),
        };
        rotation.start(&successor);
        match case {
            "blocked" => rotation.enter(RotationState::RotationBlocked),
            "replaced" => rotation.start("another"),
            _ => rotation.enter(RotationState::OwnershipTransferred),
        }
        let rotations = Rotations {
            entries: vec![rotation],
        };
        workflow.write(ROTATIONS_FILE, 2, 0, rotations).unwrap();
        guarded.change_owner("c", 3);

        let mut input = guarded.input(&successor, "", json!({}));
        input["hook_event_name"] = json!("SessionStart");
        let workspace = &guarded.workspace;
        fs::write(workspace.path("input.json"), input.to_string()).unwrap();
        let session = workspace.path("session.sh");
        let script = "\"$1\" hook < \"$2\"\n/usr/bin/touch \"$2.turn\"\n";
        fs::write(&session, script).unwrap();
        let status = workspace
            .command("/bin/sh")
            .arg(session)
            .arg(env!("CARGO_BIN_EXE_couch-toss"))
            .arg(workspace.path("input.json"))
            .args(["--session-id", &successor])
            .status()
            .unwrap();
        assert_eq!(status.success(), starts, "{case}: {status}");
        assert_eq!(workspace.path("input.json.turn").exists(), starts, "{case}");
    }
}

fn state_files(directory: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut directories = vec![directory.to_owned()];
    while let Some(next) = directories.pop() {
        for entry in fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => directories.push(path),
                false => {
                    let bytes = fs::read(&path).unwrap();
                    files.insert(path, bytes);
                }
            }
        }
    }
    files
}

#[test]
fn hooks_in_another_worktree_write_nothing_except_the_call_of_run() {
    let guarded = started();
    let other = guarded.workspace.path("other");
    let path = other.to_str().unwrap();
    guarded.workspace.git(&["worktree", "add", "--quiet", path]);
    let before = state_files(&guarded.workspace.state());
    for (event, tool, command) in [
        ("Stop", "", ""),
        ("PreToolUse", "Edit", ""),
        ("PreToolUse", "Bash", "couch-toss status"),
    ] {
        let mut input = guarded.input("a", tool, json!({"command": command}));
        input["hook_event_name"] = json!(event);
        input["cwd"] = json!(other);
        assert_eq!(guarded.hook(&input), "", "{event} {tool}");
        assert_eq!(
            state_files(&guarded.workspace.state()),
            before,
            "{event} {tool}"
        );
    }
    let elsewhere = Store::open(&other).unwrap();
    assert!(elsewhere.find("a").unwrap().is_none());

    let mut input = guarded.input("fresh", "Bash", json!({"command": RUN}));
    input["cwd"] = json!(other);
    assert_eq!(guarded.hook(&input), "");
    let record = elsewhere.session("fresh").unwrap().unwrap();
    assert_eq!(record.call.as_deref(), Some("toolu_run"));
    assert_eq!(record.generation, None);
    assert!(elsewhere.find("fresh").unwrap().is_none());
    let workflows = fs::read_dir(guarded.workspace.state().join("workflows"));
    assert_eq!(workflows.unwrap().count(), 1);
    assert!(
        !guarded
            .workspace
            .state()
            .join("sessions/write.lock")
            .exists()
    );

    let owned = elsewhere.session("a").unwrap();
    let before = state_files(&guarded.workspace.state());
    let mut input = guarded.input("a", "Bash", json!({"command": RUN}));
    input["cwd"] = json!(other);
    assert_eq!(guarded.hook(&input), "");
    assert_eq!(elsewhere.session("a").unwrap(), owned);
    assert_eq!(state_files(&guarded.workspace.state()), before);
}

#[test]
fn a_run_needs_a_hook_record_of_its_own_call() {
    let guarded = started();
    for session in ["a", "new"] {
        let output = guarded.couch_toss(&["run", "chatgpt"], session, &[]);
        assert!(stderr(&output).starts_with("error[HOOK_NOT_ACTIVE]"));
    }
    assert!(guarded.store().find("new").unwrap().is_none());
}
