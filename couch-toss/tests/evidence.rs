mod support;

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Output, Stdio};

use couch_toss::evidence::{CheckResult, Manifest, Package, Submission, check_file};
use couch_toss::ledger::Ledger;
use couch_toss::outbound::{Approvals, sha256};
use couch_toss::protocol::{ArtifactKind, CheckStatus, Expected, parse_response};
use couch_toss::snapshot::{CodeState, Scope, capture, objects_directory, scope_file};
use couch_toss::store::{Store, Workflow, run_file};
use support::{Workspace, mode, stderr};

struct Fixture {
    workspace: Workspace,
    workflow: Workflow,
    run_id: String,
}

impl Fixture {
    fn new() -> Self {
        let workspace = Workspace::new();
        let root = workspace.repository();
        fs::write(root.join("code.txt"), "old\n").unwrap();
        workspace.git(&["add", "--all"]);
        workspace.git(&["commit", "--quiet", "--message", "base"]);
        fs::write(root.join("code.txt"), "new\n").unwrap();
        workspace.add_program("good", "echo fine");
        workspace.add_program("bad", "echo broken; echo details >&2; exit 3");
        workspace.add_program("edit", "echo edited >> code.txt");
        let store = Store::open(&root).unwrap();
        let workflow = store.find_or_create("a").unwrap();
        let admission = store.admit(&workflow, "chatgpt", 1).unwrap();
        let run_id = admission.run.value.run_id.clone();
        Self {
            workspace,
            workflow,
            run_id,
        }
    }

    fn command(&self, arguments: &[&str], input: &str) -> Output {
        let mut child = self
            .workspace
            .command(env!("CARGO_BIN_EXE_couch-toss"))
            .env("CLAUDE_CODE_SESSION_ID", "a")
            .args(arguments)
            .args(["--run", &self.run_id])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(input.as_bytes()).unwrap();
        drop(stdin);
        child.wait_with_output().unwrap()
    }

    fn json(&self, arguments: &[&str], input: &str) -> serde_json::Value {
        let output = self.command(arguments, input);
        assert!(output.status.success(), "{}", stderr(&output));
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn confirm(&self, paths: &[&str]) -> Scope {
        let input = serde_json::json!({
            "goal": "검토",
            "criteria": ["정확성"],
            "paths": paths,
            "checks": [
                {"name": "good", "command": ["good"]},
                {"name": "bad", "command": ["bad", "; good"]},
                {"name": "edit", "command": ["edit"]},
            ],
        });
        self.json(&["scope", "--confirm"], &input.to_string());
        let scope = self.workflow.read::<Scope>(&scope_file(&self.run_id));
        scope.unwrap().unwrap().value
    }

    fn run_directory(&self) -> PathBuf {
        let path = self.workflow.directory().join(run_file(&self.run_id));
        path.parent().unwrap().to_owned()
    }

    fn result(&self, name: &str) -> CheckResult {
        let file = check_file(&self.run_id, name);
        self.workflow.read(&file).unwrap().unwrap().value
    }

    fn state(&self, scope: &Scope) -> CodeState {
        capture(scope, &objects_directory(&self.run_directory())).unwrap()
    }

    fn manifest(&self, scope: &Scope, checks: &[CheckResult], most: u64) -> (Manifest, PathBuf) {
        let directory = self.run_directory().join("round");
        let submission = Submission {
            scope,
            state: &self.state(scope),
            reviewed_tree: None,
            checks,
            run_directory: &self.run_directory(),
        };
        let package = Package {
            request_id: "req-1",
            directory: &directory,
            max_message_bytes: most,
            approvals: &Approvals::default(),
        };
        (Manifest::build(&submission, &package).unwrap(), directory)
    }
}

#[test]
fn a_check_passes_only_with_exit_code_zero_and_an_unchanged_code_state() {
    let fixture = Fixture::new();
    let listed = fixture.json(&["scope"], "");
    assert_eq!(listed["changed"], serde_json::json!(["code.txt"]));
    let output = fixture.command(&["check", "good"], "");
    assert!(stderr(&output).starts_with("error[SCOPE_NOT_FOUND]"));
    let scope = fixture.confirm(&["code.txt"]);

    let report = fixture.json(&["check", "good"], "");
    assert_eq!(report["status"], "PASS");
    let log = PathBuf::from(report["log"].as_str().unwrap());
    assert_eq!(fs::read_to_string(&log).unwrap(), "fine\n");
    assert_eq!(mode(&log), 0o600);
    let report = fixture.json(&["check", "bad"], "");
    assert_eq!(
        (&report["status"], &report["exit_code"]),
        (&"FAIL".into(), &3.into())
    );
    let log = report["log"].as_str().unwrap();
    assert_eq!(fs::read_to_string(log).unwrap(), "broken\ndetails\n");

    let results = [fixture.result("good"), fixture.result("bad")];
    let (manifest, directory) = fixture.manifest(&scope, &results, 1_000_000);
    let statuses: Vec<_> = manifest.checks.iter().map(|check| check.status).collect();
    assert_eq!(
        statuses,
        [CheckStatus::Pass, CheckStatus::Fail, CheckStatus::NotRun]
    );
    let kinds: Vec<_> = manifest.artifacts.iter().map(|one| one.kind).collect();
    assert_eq!(kinds, [ArtifactKind::FullPatch, ArtifactKind::TestLog]);
    let passed = manifest.checks[0].evidence_id.as_deref().unwrap();
    assert_eq!(manifest.withheld[0].id, passed);
    let log = manifest.find(&directory, passed).unwrap().unwrap();
    assert_eq!(log.bytes, b"fine\n");

    let report = fixture.json(&["check", "edit"], "");
    assert_eq!(report["exit_code"], 0);
    assert_eq!(report["code_changed"], true);
    assert_eq!(report["status"], "FAIL");
    let results = [fixture.result("good"), fixture.result("edit")];
    let (changed, _) = fixture.manifest(&scope, &results, 1_000_000);
    assert_eq!(changed.checks[0].status, CheckStatus::NotRun);
    assert_eq!(changed.checks[2].status, CheckStatus::Fail);
    assert_ne!(changed.snapshot_id, manifest.snapshot_id);
}

#[test]
fn a_command_outside_the_scope_is_refused() {
    let fixture = Fixture::new();
    fixture.confirm(&["code.txt"]);
    for name in ["claude", "open", "../good"] {
        let output = fixture.command(&["check", name], "");
        assert!(stderr(&output).starts_with("error[CHECK_NOT_IN_SCOPE]"));
    }
    assert_eq!(fixture.workspace.started_programs(), "");
}

#[test]
fn oversized_data_becomes_required_artifacts_beside_the_code_patch() {
    let fixture = Fixture::new();
    let root = fixture.workspace.repository();
    let data: String = (0..3000)
        .map(|index| format!("{{\"run\":{index},\"값\":{}}}\n", index * 7))
        .collect();
    fs::write(root.join("measured.json"), &data).unwrap();
    let scope = fixture.confirm(&["."]);
    let (small, _) = fixture.manifest(&scope, &[], 1_000_000);
    assert_eq!(small.artifacts.len(), 1);

    let most = 20_000;
    let (manifest, directory) = fixture.manifest(&scope, &[], most);
    let code = &manifest.artifacts[0];
    assert_eq!(code.kind, ArtifactKind::CodePatch);
    let patch = fs::read_to_string(directory.join(&code.file)).unwrap();
    assert!(patch.contains("+new") && !patch.contains("measured.json"));
    let parts = &manifest.artifacts[1..];
    assert!(parts.len() > 1);
    let mut joined = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        assert_eq!((part.kind, part.required), (ArtifactKind::Data, true));
        assert!(part.bytes <= most && part.file.starts_with("req-1-"));
        let bytes = fs::read(directory.join(&part.file)).unwrap();
        assert_eq!(sha256(&bytes), part.sha256);
        joined.extend(bytes);
        let split = &manifest.splits[index];
        assert_eq!(split.artifact_id, part.id);
        assert_eq!(
            (split.part as usize, split.parts as usize),
            (index + 1, parts.len())
        );
        assert_eq!(split.sha256, sha256(data.as_bytes()));
    }
    assert_eq!(joined, data.as_bytes());
    for message in manifest.messages(most) {
        assert!(message.iter().map(|artifact| artifact.bytes).sum::<u64>() <= most);
    }

    let ledger = Ledger::default();
    let ids: BTreeSet<_> = manifest
        .artifacts
        .iter()
        .map(|one| one.id.clone())
        .collect();
    let mut expected = Expected {
        run_id: "run-1",
        round: 1,
        request_id: "req-1",
        snapshot_id: &manifest.snapshot_id,
        ledger: &ledger,
        artifacts: ids.clone(),
        uninspected_artifacts: ids.clone(),
        unpassed_checks: BTreeSet::new(),
    };
    let approval = |ids: &BTreeSet<String>| {
        let rows: String = ids
            .iter()
            .map(|id| format!("\n  {id},INSPECTED,DATA_REVIEW"))
            .collect();
        format!(
            "v: 1\ntype: REVIEW_RESPONSE\nrun_id: run-1\nround: 1\nrequest_id: req-1\nsnapshot_id: {}\nverdict: APPROVE\nfindings: []\nresolved: []\nrequests: []\nverification[{}]{{artifact_id,status,method}}:{rows}\n",
            manifest.snapshot_id,
            ids.len()
        )
    };
    let only_code = BTreeSet::from([code.id.clone()]);
    let error = parse_response(&approval(&only_code), &expected).unwrap_err();
    assert_eq!(error.code, "APPROVED_WITHOUT_INSPECTION");
    expected.uninspected_artifacts.remove(&code.id);
    let data_ids = &ids - &only_code;
    parse_response(&approval(&data_ids), &expected).unwrap();

    manifest.verify(&directory, &Approvals::default()).unwrap();
    fs::write(directory.join(&parts[0].file), "damaged").unwrap();
    let error = manifest
        .verify(&directory, &Approvals::default())
        .unwrap_err();
    assert_eq!(error.code, "BLOCKED_EVIDENCE");
}

#[test]
fn separated_data_keeps_the_change_from_a_symlink_to_a_regular_file_in_the_code_patch() {
    let fixture = Fixture::new();
    let root = fixture.workspace.repository();
    std::os::unix::fs::symlink("code.txt", root.join("measured.json")).unwrap();
    fixture.workspace.git(&["add", "measured.json"]);
    fixture
        .workspace
        .git(&["commit", "--quiet", "--message", "link"]);
    fs::remove_file(root.join("measured.json")).unwrap();
    let data: String = (0..3000)
        .map(|index| format!("{{\"run\":{index},\"값\":{}}}\n", index * 7))
        .collect();
    fs::write(root.join("measured.json"), &data).unwrap();
    let scope = fixture.confirm(&["."]);

    let (manifest, directory) = fixture.manifest(&scope, &[], 20_000);
    let code = &manifest.artifacts[0];
    assert_eq!(code.kind, ArtifactKind::CodePatch);
    let patch = fs::read_to_string(directory.join(&code.file)).unwrap();
    assert!(patch.contains("measured.json"));
    assert!(patch.contains("120000") && patch.contains("100644"));
    assert!(
        manifest.artifacts[1..]
            .iter()
            .all(|part| part.kind == ArtifactKind::Data)
    );
}

#[test]
fn a_later_round_sends_only_the_delta() {
    let fixture = Fixture::new();
    let scope = fixture.confirm(&["."]);
    let first = fixture.state(&scope);
    fs::write(fixture.workspace.repository().join("added.txt"), "added\n").unwrap();
    let directory = fixture.run_directory().join("round");
    let build = |state: &CodeState, reviewed: &str| {
        let submission = Submission {
            scope: &scope,
            state,
            reviewed_tree: Some(reviewed),
            checks: &[],
            run_directory: &fixture.run_directory(),
        };
        let package = Package {
            request_id: "req-2",
            directory: &directory,
            max_message_bytes: 1_000_000,
            approvals: &Approvals::default(),
        };
        Manifest::build(&submission, &package).unwrap()
    };
    let second = fixture.state(&scope);
    let manifest = build(&second, &first.tree);
    assert_eq!(manifest.artifacts[0].kind, ArtifactKind::DeltaPatch);
    let patch = fs::read_to_string(directory.join(&manifest.artifacts[0].file)).unwrap();
    assert!(patch.contains("added.txt") && !patch.contains("code.txt"));
    assert!(build(&second, &second.tree).artifacts.is_empty());
}
