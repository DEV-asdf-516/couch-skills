mod support;

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use couch_toss::context::{Answer, Reviewed, resolve};
use couch_toss::evidence::{Manifest, Package, Submission};
use couch_toss::ledger::Ledger;
use couch_toss::outbound::Approvals;
use couch_toss::protocol::{
    ArtifactKind, ContextItem, ContextKind, ContextRequest, ContextStatus, Message, Verdict,
};
use couch_toss::protocol::{Finding, ReviewResponse, Severity};
use couch_toss::snapshot::{CodeState, Scope, ScopeInput, capture, objects_directory};
use support::Workspace;

struct Fixture {
    workspace: Workspace,
    scope: Scope,
    state: CodeState,
    manifest: Manifest,
    ledger: Ledger,
}

impl Fixture {
    fn new() -> Self {
        let workspace = Workspace::new();
        let root = workspace.repository();
        let lines: String = (1..=20).map(|line| format!("line {line}\n")).collect();
        fs::write(root.join("unchanged.txt"), &lines).unwrap();
        fs::write(root.join("code.txt"), "old\n").unwrap();
        fs::write(root.join("people.txt"), "x@company.com\n").unwrap();
        fs::write(workspace.path("outside.txt"), "outside\n").unwrap();
        symlink(workspace.path("outside.txt"), root.join("link.txt")).unwrap();
        symlink(workspace.path(""), root.join("linked")).unwrap();
        workspace.git(&["add", "--all"]);
        workspace.git(&["commit", "--quiet", "--message", "base"]);
        fs::write(root.join("code.txt"), "reviewed\n").unwrap();
        let input = ScopeInput {
            goal: "검토".to_owned(),
            criteria: vec!["정확성".to_owned()],
            paths: vec![".".to_owned()],
            checks: Vec::new(),
            base: None,
        };
        let scope = Scope::confirm(&root, input, false).unwrap();
        let run = workspace.path("run");
        let state = capture(&scope, &objects_directory(&run)).unwrap();
        let submission = Submission {
            scope: &scope,
            state: &state,
            reviewed_tree: None,
            checks: &[],
            run_directory: &run,
        };
        let package = Package {
            request_id: "req-1",
            directory: &run.join("1"),
            max_message_bytes: 1_000_000,
            approvals: &Approvals::default(),
        };
        let manifest = Manifest::build(&submission, &package).unwrap();
        let mut ledger = Ledger::default();
        ledger.apply(&ReviewResponse {
            run_id: "run-1".to_owned(),
            round: 1,
            request_id: "req-1".to_owned(),
            snapshot_id: manifest.snapshot_id.clone(),
            verdict: Verdict::ChangesRequested,
            findings: vec![Finding {
                id: "R01".to_owned(),
                severity: Severity::P1,
                path: "code.txt".to_owned(),
                line: 1,
                issue: "문제".to_owned(),
                fix: "수정".to_owned(),
            }],
            resolved: Vec::new(),
            requests: Vec::new(),
            verification: Vec::new(),
        });
        fs::write(root.join("code.txt"), "edited later\n").unwrap();
        Self {
            workspace,
            scope,
            state,
            manifest,
            ledger,
        }
    }

    fn directory(&self, request_id: &str) -> PathBuf {
        self.workspace.path("run").join(request_id)
    }

    fn resolve(
        &self,
        request_id: &str,
        delivered: &BTreeSet<String>,
        requests: &[(ContextKind, &str)],
    ) -> Answer {
        let requests: Vec<_> = requests
            .iter()
            .enumerate()
            .map(|(index, (kind, target))| ContextRequest {
                id: format!("C{index}"),
                kind: *kind,
                target: target.to_string(),
                reason: "확인".to_owned(),
            })
            .collect();
        let reviewed = Reviewed {
            run_id: "run-1",
            round: 1,
            request_id: "req-1",
            submission: Submission {
                scope: &self.scope,
                state: &self.state,
                reviewed_tree: None,
                checks: &[],
                run_directory: &self.workspace.path("run"),
            },
            manifest: &self.manifest,
            manifest_directory: &self.workspace.path("run/1"),
            delivered,
            ledger: &self.ledger,
        };
        let package = Package {
            request_id,
            directory: &self.directory(request_id),
            max_message_bytes: 1_000_000,
            approvals: &Approvals::default(),
        };
        let answer = resolve(&requests, &reviewed, &package).unwrap();
        Message::ContextResponse(answer.response.clone())
            .encode()
            .unwrap();
        answer
    }

    fn content(&self, answer: &Answer, item: &ContextItem) -> String {
        let id = item.artifact_id.as_deref().unwrap();
        let artifacts = &answer.response.artifacts;
        let artifact = artifacts.iter().find(|artifact| artifact.id == id).unwrap();
        let directory = self.directory(&answer.response.request_id);
        fs::read_to_string(directory.join(&artifact.file)).unwrap()
    }
}

#[test]
fn content_comes_from_the_reviewed_state_and_unsafe_targets_are_refused() {
    let fixture = Fixture::new();
    let answer = fixture.resolve(
        "req-2",
        &fixture.manifest.content_hashes(),
        &[
            (ContextKind::FileRange, "unchanged.txt:3-4"),
            (ContextKind::File, "code.txt"),
            (ContextKind::File, "../outside.txt"),
            (ContextKind::FileRange, "src/../../outside.txt:1-2"),
            (ContextKind::File, "/etc/passwd"),
            (ContextKind::File, "link.txt"),
            (ContextKind::File, "linked/outside.txt"),
            (ContextKind::File, "people.txt"),
            (ContextKind::File, "*.txt"),
            (ContextKind::FileRange, "unchanged.txt:4-3"),
            (ContextKind::FileRange, "unchanged.txt:90-99"),
            (ContextKind::Evidence, "e-unknown"),
        ],
    );
    let response = &answer.response;
    assert_eq!(response.request_id, "req-2");
    assert_eq!(response.previous_request_id, "req-1");
    assert_eq!(
        (response.round, &response.snapshot_id),
        (1, &fixture.manifest.snapshot_id)
    );
    assert_eq!(
        fixture.content(&answer, &response.items[0]),
        "line 3\nline 4\n"
    );
    assert_eq!(fixture.content(&answer, &response.items[1]), "reviewed\n");
    for item in &response.items[2..] {
        assert_eq!(item.status, ContextStatus::Refused, "{}", item.id);
        assert!(item.reason.is_some() && item.artifact_id.is_none());
    }
    assert_eq!(response.items[7].reason.as_deref(), Some("BLOCKED_SECRET"));
    assert_eq!(response.artifacts.len(), 2);
    assert!(response.findings.is_empty());
}

#[test]
fn delivered_content_is_answered_by_hash_until_the_full_patch_is_requested() {
    let fixture = Fixture::new();
    let range = (ContextKind::FileRange, "unchanged.txt:3-4");
    let mut delivered = fixture.manifest.content_hashes();
    let first = fixture.resolve("req-2", &delivered, &[range]);
    delivered.extend(first.manifest.content_hashes());

    let repeated = fixture.resolve("req-3", &delivered, &[range]);
    let item = &repeated.response.items[0];
    assert_eq!(item.status, ContextStatus::AlreadyDelivered);
    assert_eq!(item.sha256, first.response.items[0].sha256);
    assert!(repeated.response.artifacts.is_empty());

    let full = fixture.resolve(
        "req-4",
        &delivered,
        &[(ContextKind::FullPatch, "all"), range],
    );
    let response = &full.response;
    assert_eq!(response.artifacts[0].kind, ArtifactKind::FullPatch);
    assert_eq!(response.artifacts[0].id, fixture.manifest.artifacts[0].id);
    let patch = fixture.content(&full, &response.items[0]);
    assert!(patch.contains("+reviewed") && !patch.contains("edited later"));
    assert_eq!(response.items[1].status, ContextStatus::Provided);
    assert_eq!(response.base.as_deref(), Some(fixture.scope.base.as_str()));
    assert_eq!(response.findings[0].id, "R01");

    let patch_id = fixture.manifest.artifacts[0].id.as_str();
    let explicit = fixture.resolve("req-5", &delivered, &[(ContextKind::Evidence, patch_id)]);
    assert_eq!(explicit.response.items[0].status, ContextStatus::Provided);
}
