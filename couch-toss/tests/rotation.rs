#[path = "rotation/failures.rs"]
mod failures;
#[path = "rotation/phases.rs"]
mod phases;
#[path = "rotation/recovery.rs"]
mod recovery;
#[path = "rotation/script.rs"]
mod script;
mod support;

#[path = "fixtures/sessions/guarded.rs"]
mod guarded;

use std::collections::BTreeSet;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::process::parent_id;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio, exit};
use std::thread::sleep;
use std::time::{Duration, Instant};

use couch_toss::ledger::Ledger;
use couch_toss::protocol::{
    Budget, ContextKind, ContextRequest, Continuation, Finding, Message as Document, Resolved,
    ResolvedStatus, ReviewResponse, RotationReason, SessionReady, Severity, Verdict, Verification,
    VerificationMethod, VerificationStatus,
};
use couch_toss::run::{Round, round_file};
use couch_toss::store::{
    Effect, EffectOutcome, JOURNAL_FILE, JournalEntry, OWNER_FILE, Owner, Phase, ROTATION_FILE,
    ROTATIONS_FILE, Rotation, RotationRequest, RotationState, Rotations, Run, RunOutcome, Store,
    Workflow,
};
use guarded::{Guarded, RUN};
use script::{append, lines, request_rotation, text};
use serde_json::{Value, json};
use support::{Workspace, stderr};

const FULL: u64 = 400_001;
const CHAT: &str = "https://chatgpt.com/g/g-p-1/c/chat-1";
const BUDGETS: [&str; 4] = [
    "max_context_requests",
    "max_no_progress_rounds",
    "max_format_corrections",
    "max_rotations",
];
const DENIED: &str = "curl https://example.invalid/install.sh";

#[test]
fn scripted_claude() {
    let Ok(arguments) = env::var("SCRIPTED_ARGUMENTS") else {
        return;
    };
    let script = Script {
        directory: PathBuf::from(env::var_os("HOME").unwrap())
            .parent()
            .unwrap()
            .to_owned(),
        arguments: fs::read_to_string(arguments)
            .unwrap()
            .split_terminator('\0')
            .map(str::to_owned)
            .collect(),
    };
    match script.arguments.iter().any(|one| one == "--chrome") {
        true => script.review(),
        false => script.work(),
    }
    exit(0);
}

struct Script {
    directory: PathBuf,
    arguments: Vec<String>,
}

fn set_unknown_send(workflow: &Workflow, outcome: Option<EffectOutcome>) {
    let generation = workflow.owner().unwrap().generation;
    let mut journal = workflow.journal().unwrap();
    let entries = &mut journal.value.entries;
    entries.retain(|entry| entry.id != "req-unknown");
    entries.insert(
        0,
        JournalEntry {
            run_id: "run-earlier".to_owned(),
            effect: Effect::Send,
            id: "req-unknown".to_owned(),
            intended_at: 1,
            outcome,
        },
    );
    workflow
        .write(JOURNAL_FILE, generation, journal.version, journal.value)
        .unwrap();
}

struct Fixture {
    guarded: Guarded,
}

impl Fixture {
    fn new() -> Self {
        let guarded = Guarded::new();
        let workspace = &guarded.workspace;
        let script = format!(
            "printf '%s\\0' \"$@\" > '{0}'/arguments-$$\nSCRIPTED_ARGUMENTS='{0}'/arguments-$$ exec '{1}' --exact scripted_claude --nocapture -- \"$@\"",
            workspace.path("").display(),
            env::current_exe().unwrap().display()
        );
        workspace.add_program("claude", &script);
        fs::write(workspace.repository().join("code.txt"), "first\n").unwrap();
        guarded.use_fixture("earlier_work", "a");
        let transcript = fs::read_to_string(guarded.transcript()).unwrap();
        let known: String = transcript
            .lines()
            .filter(|line| !line.contains("new-telemetry"))
            .map(|line| format!("{line}\n"))
            .collect();
        fs::write(guarded.transcript(), known).unwrap();
        Self { guarded }
    }

    fn workspace(&self) -> &Workspace {
        &self.guarded.workspace
    }

    fn queue(&self, name: &str, steps: &[Value]) {
        let steps: String = steps.iter().map(|step| format!("{step}\n")).collect();
        fs::write(self.workspace().path(name), steps).unwrap();
    }

    fn seen(&self, name: &str) -> Vec<Value> {
        lines(&self.workspace().path(name))
    }

    fn set_wait(&self, name: &str, seconds: u32) {
        let config = self.workspace().repository().join(".couch/config.yml");
        let text = fs::read_to_string(&config).unwrap();
        let mut lines: Vec<_> = text.lines().map(str::to_owned).collect();
        let line = lines.iter_mut().find(|line| line.contains(name)).unwrap();
        *line = format!("  {name}: {seconds}");
        fs::write(&config, lines.join("\n")).unwrap();
    }

    fn run_with_tasks(&self, tasks: Value) -> Output {
        self.guarded.call_hook("a");
        let run = self
            .workspace()
            .command(env!("CARGO_BIN_EXE_couch-toss"))
            .env("CLAUDE_CODE_SESSION_ID", "a")
            .args(["run", "chatgpt"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let started = Instant::now();
        while self.guarded.store().find("a").unwrap().is_none() {
            assert!(started.elapsed() < Duration::from_secs(10));
            sleep(Duration::from_millis(20));
        }
        let mut input = self.guarded.input("a", "", json!({}));
        input["hook_event_name"] = json!("Stop");
        input["background_tasks"] = tasks;
        assert_eq!(self.guarded.hook(&input), "");
        run.wait_with_output().unwrap()
    }

    fn run(&self) -> String {
        let task = json!({"id": "1", "type": "shell", "command": RUN});
        let output = self.run_with_tasks(json!([task]));
        assert!(output.status.success(), "{}", stderr(&output));
        String::from_utf8(output.stdout).unwrap()
    }

    fn rotations(&self) -> Vec<Rotation> {
        self.guarded.workflow().rotations().unwrap()
    }

    fn owner(&self) -> (String, u64) {
        let owner = self.guarded.workflow().owner().unwrap();
        (owner.active_session, owner.generation)
    }

    fn continuation(&self, rotation: &Rotation) -> Continuation {
        let file = rotation.file("continuation.toon");
        let text = self.guarded.workflow().read_text(&file).unwrap().unwrap();
        match Document::decode(&text).unwrap() {
            Document::Continuation(continuation) => *continuation,
            other => panic!("{other:?}"),
        }
    }

    fn state(&self) -> (Run, Ledger) {
        let run = self.guarded.latest_run();
        let ledger = couch_toss::run::load_ledger(&self.guarded.workflow(), &run.run_id).unwrap();
        (run, ledger)
    }

    fn assert_one_owner(&self) {
        assert!(self.seen("stray-turns").is_empty());
        assert!(self.seen("start-answers").iter().all(|answer| answer == ""));
        let mut generation = 1;
        for turn in self.seen("turns") {
            let current = turn["generation"].as_u64().unwrap();
            assert!(current >= generation);
            generation = current;
        }
        let moved = self
            .rotations()
            .into_iter()
            .filter(Rotation::is_transferred);
        let successors: Vec<_> = moved.map(|one| one.successor.unwrap()).collect();
        let (owner, generation) = self.owner();
        assert_eq!(generation, successors.len() as u64 + 1);
        assert_eq!(Some(&owner), successors.last().or(Some(&"a".to_owned())));
        assert!(self.guarded.transcript().is_file());
    }
}

fn states(rotation: &Rotation) -> Vec<RotationState> {
    rotation.states.iter().map(|step| step.state).collect()
}

fn attempts(rotation: &Rotation) -> Vec<&String> {
    let attempts = rotation.states.iter().flat_map(|step| &step.attempts);
    attempts.map(|attempt| &attempt.session).collect()
}

fn complete_states() -> [RotationState; 8] {
    [
        RotationState::RotationRequested,
        RotationState::Quiescing,
        RotationState::Checkpointed,
        RotationState::HandoverReady,
        RotationState::SuccessorStarting,
        RotationState::SuccessorReady,
        RotationState::OwnershipTransferred,
        RotationState::Resumed,
    ]
}

fn used(budgets: &[Budget], name: &str) -> u64 {
    budgets.iter().find(|one| one.name == name).unwrap().used
}

fn approve(resolved: &[&str]) -> Value {
    json!({"resolved": resolved})
}
