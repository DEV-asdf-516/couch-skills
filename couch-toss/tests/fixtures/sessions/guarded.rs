#![allow(dead_code)]

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Output;

use couch_toss::store::{
    OWNER_FILE, Owner, Run, RunOutcome, Store, WORKFLOW_FILE, Workflow, WorkflowRecord,
};
use serde_json::{Value, json};

use crate::support::{Workspace, stderr};

pub const RUN: &str = "\"$HOME/.claude/skills/couch-toss/bin/couch-toss\" run chatgpt";

pub struct Guarded {
    pub workspace: Workspace,
}

impl Guarded {
    pub fn new() -> Self {
        let workspace = Workspace::new();
        fs::write(workspace.repository().join("code.txt"), "old\n").unwrap();
        workspace.git(&["add", "--all"]);
        workspace.git(&["commit", "--quiet", "--message", "base"]);
        fs::create_dir(workspace.path("home/.claude")).unwrap();
        let guarded = Self { workspace };
        guarded.set_user_window(&json!(1_000_000));
        let output = guarded.couch_toss(
            &[
                "setup",
                "chatgpt",
                "--accept-terms-risk",
                "--project-url",
                "https://chatgpt.com/g/g-p-1/project",
                "--project-name",
                "Reviews",
            ],
            "a",
            &[],
        );
        assert!(output.status.success(), "{}", stderr(&output));
        guarded
    }

    pub fn user_settings(&self) -> PathBuf {
        self.workspace.path("home/.claude/settings.json")
    }

    pub fn set_user_window(&self, window: &Value) {
        let settings = json!({"modelSettings": {"claude-opus-5-5": {"autoCompactWindow": window}}});
        fs::write(self.user_settings(), settings.to_string()).unwrap();
    }

    pub fn fixture(name: &str) -> PathBuf {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sessions");
        directory.join(format!("{name}.jsonl"))
    }

    pub fn transcript(&self) -> PathBuf {
        self.workspace.path("transcript.jsonl")
    }

    pub fn use_fixture(&self, name: &str, session: &str) {
        let text = fs::read_to_string(Self::fixture(name)).unwrap();
        let named = text.replace(
            "\"sessionId\":\"a\"",
            &format!("\"sessionId\":\"{session}\""),
        );
        fs::write(self.transcript(), named).unwrap();
    }

    pub fn couch_toss(
        &self,
        arguments: &[&str],
        session: &str,
        variables: &[(&str, &str)],
    ) -> Output {
        let mut command = self.workspace.command(env!("CARGO_BIN_EXE_couch-toss"));
        command
            .env("CLAUDE_CODE_SESSION_ID", session)
            .envs(variables.iter().copied())
            .args(arguments)
            .output()
            .unwrap()
    }

    pub fn input(&self, session: &str, tool: &str, tool_input: Value) -> Value {
        json!({
            "session_id": session,
            "transcript_path": self.transcript(),
            "cwd": self.workspace.repository(),
            "permission_mode": "acceptEdits",
            "effort": {"level": "high"},
            "hook_event_name": "PreToolUse",
            "tool_name": tool,
            "tool_input": tool_input,
            "tool_use_id": "toolu_run",
        })
    }

    pub fn hook(&self, input: &Value) -> String {
        let path = self.workspace.path("input.json");
        fs::write(&path, input.to_string()).unwrap();
        let output = self
            .workspace
            .command(env!("CARGO_BIN_EXE_couch-toss"))
            .arg("hook")
            .stdin(File::open(path).unwrap())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(stderr(&output), "");
        String::from_utf8(output.stdout).unwrap()
    }

    pub fn call_hook(&self, session: &str) {
        let decision = self.hook(&self.input(session, "Bash", json!({"command": RUN})));
        assert_eq!(decision, "");
    }

    pub fn run(&self, session: &str, variables: &[(&str, &str)]) -> Output {
        self.call_hook(session);
        self.couch_toss(&["run", "chatgpt"], session, variables)
    }

    pub fn store(&self) -> Store {
        Store::open(&self.workspace.repository()).unwrap()
    }

    pub fn workflow(&self) -> Workflow {
        self.store().find("a").unwrap().unwrap()
    }

    pub fn record(&self) -> WorkflowRecord {
        let record = self.workflow().read(WORKFLOW_FILE).unwrap();
        record.unwrap().value
    }

    pub fn latest_run(&self) -> Run {
        self.workflow().latest_run().unwrap().unwrap().value
    }

    pub fn stop_code(&self) -> String {
        let run = self.latest_run();
        assert_eq!(run.outcome, Some(RunOutcome::Blocked));
        run.stop.unwrap().code
    }

    pub fn change_owner(&self, session: &str, generation: u64) {
        let workflow = self.workflow();
        let record = workflow.read::<WorkflowRecord>(WORKFLOW_FILE).unwrap();
        let record = record.unwrap();
        let mut value = record.value;
        if !value.sessions.iter().any(|known| known == session) {
            value.sessions.push(session.to_owned());
        }
        let owner = workflow.read::<Owner>(OWNER_FILE).unwrap().unwrap();
        let known = owner.value.generation;
        workflow
            .write(WORKFLOW_FILE, known, record.version, value)
            .unwrap();
        let next = Owner {
            active_session: session.to_owned(),
            generation,
        };
        workflow
            .write(OWNER_FILE, known, owner.version, next)
            .unwrap();
    }
}
