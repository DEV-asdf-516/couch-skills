mod support;

use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Stdio};
use std::thread;
use std::time::Duration;

use couch_toss::store::{
    self, Admission, Effect, EffectOutcome, Entry, JOURNAL_FILE, Journal, JournalEntry, Mapping,
    OWNER_FILE, Owner, Run, RunOutcome, Store, Stored, WORKFLOW_FILE, Workflow, WorkflowRecord,
};
use support::{Workspace, mode};

const ROLE: &str = "COUCH_TOSS_TEST_ROLE";
const SESSION: &str = "COUCH_TOSS_TEST_SESSION";

struct Process {
    child: Child,
    stderr: BufReader<ChildStderr>,
}

impl Process {
    fn start(workspace: &Workspace, directory: &Path, role: &str, session: &str) -> Self {
        let mut child = workspace
            .command(env::current_exe().unwrap())
            .args(["--exact", "other_process", "--nocapture"])
            .env(ROLE, role)
            .env(SESSION, session)
            .current_dir(directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stderr = BufReader::new(child.stderr.take().unwrap());
        Self { child, stderr }
    }

    fn result(&mut self) -> String {
        let mut line = String::new();
        while self.stderr.read_line(&mut line).unwrap() > 0 {
            if let Some(result) = line.strip_prefix("result: ") {
                return result.trim_end().to_owned();
            }
            line.clear();
        }
        panic!("the process ended without a result");
    }

    fn finish(mut self) {
        drop(self.child.stdin.take());
        assert!(self.child.wait().unwrap().success());
    }

    fn kill(mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }
}

#[test]
fn other_process() {
    let Ok(role) = env::var(ROLE) else {
        return;
    };
    let session = env::var(SESSION).unwrap();
    let store = Store::open(Path::new(".")).unwrap();
    let workflow = store.find_or_create(&session).unwrap();
    if role == "write" {
        let record = read::<WorkflowRecord>(&workflow, WORKFLOW_FILE);
        let value = WorkflowRecord {
            entry: Some(Entry::Empty),
            ..record.value
        };
        workflow
            .write(WORKFLOW_FILE, 1, record.version, value)
            .unwrap();
        eprintln!("result: written");
        return;
    }
    let admission = store.admit(&workflow, "chatgpt", 1);
    match &admission {
        Ok(admission) => eprintln!("result: {}", admission.run.value.run_id),
        Err(error) => eprintln!("result: {}", error.code),
    }
    std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
}

fn read<T: serde::de::DeserializeOwned>(workflow: &Workflow, file: &str) -> Stored<T> {
    workflow.read(file).unwrap().unwrap()
}

fn open(workspace: &Workspace) -> Store {
    Store::open(&workspace.repository()).unwrap()
}

fn end_run(workflow: &Workflow, run: &Stored<Run>) {
    let ended = Run {
        outcome: Some(RunOutcome::Completed),
        ..run.value.clone()
    };
    let file = store::run_file(&run.value.run_id);
    workflow.write(&file, 1, run.version, ended).unwrap();
}

fn admit_again(store: &Store, workflow: &Workflow) -> Admission {
    let mut attempts = 0;
    loop {
        match store.admit(workflow, "chatgpt", 1) {
            Err(error)
                if matches!(error.code, "WORKFLOW_BUSY" | "WORKTREE_BUSY") && attempts < 100 =>
            {
                attempts += 1;
                thread::sleep(Duration::from_millis(10));
            }
            result => return result.unwrap(),
        }
    }
}

fn add_worktree(workspace: &Workspace) -> PathBuf {
    let path = workspace.path("other");
    workspace.git(&["commit", "--quiet", "--allow-empty", "-m", "base"]);
    workspace.git(&["worktree", "add", "--quiet", path.to_str().unwrap()]);
    path
}

#[test]
fn one_of_two_processes_runs_a_workflow_or_a_worktree() {
    for (second_session, code) in [("a", "WORKFLOW_BUSY"), ("b", "WORKTREE_BUSY")] {
        let workspace = Workspace::new();
        let repository = workspace.repository();
        let mut first = Process::start(&workspace, &repository, "run", "a");
        let run = first.result();
        assert!(run.starts_with("run-"), "{run}");
        let mut second = Process::start(&workspace, &repository, "run", second_session);
        assert_eq!(second.result(), code);
        second.finish();
        first.kill();

        let mut other = Process::start(&workspace, &repository, "run", "b");
        assert_eq!(other.result(), "WORKTREE_BUSY");
        other.finish();
        let mut again = Process::start(&workspace, &repository, "run", "a");
        assert_eq!(again.result(), run);
        again.finish();
    }
}

#[test]
fn processes_that_start_together_share_one_workflow_and_one_run() {
    let workspace = Workspace::new();
    let repository = workspace.repository();
    let mut processes: Vec<_> = (0..6)
        .map(|_| Process::start(&workspace, &repository, "run", "a"))
        .collect();
    let results: Vec<_> = processes.iter_mut().map(Process::result).collect();
    processes.into_iter().for_each(Process::finish);
    let admitted = results.iter().filter(|result| result.starts_with("run-"));
    assert_eq!(admitted.count(), 1, "{results:?}");
    let workflows = fs::read_dir(workspace.state().join("workflows")).unwrap();
    assert_eq!(workflows.count(), 1);
}

#[test]
fn runs_in_two_worktrees_proceed_together() {
    let workspace = Workspace::new();
    let other = add_worktree(&workspace);
    let mut first = Process::start(&workspace, &workspace.repository(), "run", "a");
    let mut second = Process::start(&workspace, &other, "run", "b");
    let results = [first.result(), second.result()];
    assert!(
        results.iter().all(|result| result.starts_with("run-")),
        "{results:?}"
    );
    first.finish();
    second.finish();
}

#[test]
fn a_session_continues_its_workflow_only_in_its_worktree() {
    let workspace = Workspace::new();
    let other = Store::open(&add_worktree(&workspace)).unwrap();
    let store = open(&workspace);
    assert!(store.find("a").unwrap().is_none());
    assert!(!workspace.state().exists());

    let first = store.find_or_create("a").unwrap();
    assert_eq!(store.find_or_create("a").unwrap().id(), first.id());
    let independent = store.find_or_create("b").unwrap();
    assert_ne!(independent.id(), first.id());
    assert!(other.find("a").unwrap().is_none());

    let record = read::<WorkflowRecord>(&first, WORKFLOW_FILE);
    let independent_record = read::<WorkflowRecord>(&independent, WORKFLOW_FILE);
    assert_eq!(
        record.value.repository_id,
        independent_record.value.repository_id
    );
    let mut value = record.value;
    value.sessions.push("successor".to_owned());
    first
        .write(WORKFLOW_FILE, 1, record.version, value)
        .unwrap();
    let found = store.find_or_create("successor").unwrap();
    assert_eq!(found.id(), first.id());

    let state = workspace.state();
    assert_eq!(mode(&state), 0o700);
    assert_eq!(mode(first.directory()), 0o700);
    for file in [WORKFLOW_FILE, OWNER_FILE, "write.lock"] {
        assert_eq!(mode(&first.directory().join(file)), 0o600, "{file}");
    }
}

#[test]
fn a_new_run_after_the_end_keeps_the_chat_and_the_journal() {
    let workspace = Workspace::new();
    let store = open(&workspace);
    let workflow = store.find_or_create("a").unwrap();
    let first = store.admit(&workflow, "chatgpt", 1).unwrap();
    let mapping = Mapping {
        repository_id: read::<WorkflowRecord>(&workflow, WORKFLOW_FILE)
            .value
            .repository_id,
        workflow_id: workflow.id().to_owned(),
        provider: "chatgpt".to_owned(),
        project_url: "https://chatgpt.com/g/g-p-1/project".to_owned(),
        project_name: "Reviews".to_owned(),
        account_label: "Test Pro".to_owned(),
        chat_url: "https://chatgpt.com/g/g-p-1/c/1".to_owned(),
        created_at: 1,
    };
    let journal = Journal {
        entries: vec![JournalEntry {
            run_id: first.run.value.run_id.clone(),
            effect: Effect::Send,
            id: "req-1".to_owned(),
            intended_at: 1,
            outcome: Some(EffectOutcome::Done),
        }],
    };
    let mapping_file = store::mapping_file("chatgpt");
    workflow
        .write(&mapping_file, 1, 0, mapping.clone())
        .unwrap();
    workflow.write(JOURNAL_FILE, 1, 0, journal.clone()).unwrap();
    end_run(&workflow, &first.run);
    let first_run = first.run.value.run_id.clone();
    drop(first);

    let same = store.find_or_create("a").unwrap();
    let second = admit_again(&store, &same);
    assert_ne!(second.run.value.run_id, first_run);
    assert_eq!(read::<Mapping>(&same, &mapping_file).value, mapping);
    assert_eq!(read::<Journal>(&same, JOURNAL_FILE).value, journal);
    let error = same.write(&mapping_file, 1, 0, mapping).unwrap_err();
    assert_eq!(error.code, "STALE_VERSION");
    end_run(&same, &second.run);
    drop(second);

    let independent = store.find_or_create("b").unwrap();
    admit_again(&store, &independent);
    assert!(
        independent
            .read::<Mapping>(&mapping_file)
            .unwrap()
            .is_none()
    );
}

#[test]
fn an_interrupted_run_continues_at_any_age() {
    for (outcome, continues) in [
        (RunOutcome::Blocked, true),
        (RunOutcome::Paused, true),
        (RunOutcome::LimitReached, true),
        (RunOutcome::Completed, false),
        (RunOutcome::Failed, false),
    ] {
        let workspace = Workspace::new();
        let store = open(&workspace);
        let workflow = store.find_or_create("a").unwrap();
        let first = store.admit(&workflow, "chatgpt", 1).unwrap().run;
        let month = 31 * 24 * 60 * 60;
        let old = Run {
            ended_at: Some(store::unix_time() - month),
            context_requests: 2,
            outcome: Some(outcome),
            ..first.value.clone()
        };
        let file = store::run_file(&old.run_id);
        workflow.write(&file, 1, first.version, old).unwrap();
        let next = admit_again(&store, &workflow).run.value;
        assert_eq!(next.run_id == first.value.run_id, continues, "{outcome:?}");
        if continues {
            assert_eq!((next.context_requests, next.outcome), (2, None));
        }
    }
}

#[test]
fn a_write_with_a_stale_version_or_generation_changes_nothing() {
    let workspace = Workspace::new();
    let workflow = open(&workspace).find_or_create("a").unwrap();
    let record = read::<WorkflowRecord>(&workflow, WORKFLOW_FILE);
    let owner = read::<Owner>(&workflow, OWNER_FILE);
    assert_eq!(workflow.owner().unwrap(), owner.value);
    let changed = WorkflowRecord {
        entry: Some(Entry::Existing),
        ..record.value.clone()
    };
    workflow
        .write(WORKFLOW_FILE, 1, record.version, changed.clone())
        .unwrap();
    let path = workflow.directory().join(WORKFLOW_FILE);
    let before = fs::read(&path).unwrap();
    let error = workflow
        .write(WORKFLOW_FILE, 1, record.version, record.value.clone())
        .unwrap_err();
    assert_eq!(error.code, "STALE_VERSION");
    assert_eq!(fs::read(&path).unwrap(), before);

    let next = Owner {
        active_session: "successor".to_owned(),
        generation: 2,
    };
    workflow
        .write(OWNER_FILE, 1, owner.version, next.clone())
        .unwrap();
    let error = workflow
        .write(WORKFLOW_FILE, 1, record.version + 1, record.value)
        .unwrap_err();
    assert_eq!(error.code, "STALE_GENERATION");
    assert_eq!(fs::read(&path).unwrap(), before);
    let error = workflow
        .write(OWNER_FILE, 1, owner.version, owner.value)
        .unwrap_err();
    assert_eq!(error.code, "STALE_GENERATION");
    assert_eq!(workflow.owner().unwrap(), next);
}

#[test]
fn a_second_process_writes_while_the_first_holds_the_run_lock() {
    let workspace = Workspace::new();
    let repository = workspace.repository();
    let mut runner = Process::start(&workspace, &repository, "run", "a");
    assert!(runner.result().starts_with("run-"));
    let mut writer = Process::start(&workspace, &repository, "write", "a");
    assert_eq!(writer.result(), "written");
    writer.finish();

    let workflow = open(&workspace).find("a").unwrap().unwrap();
    let record = read::<WorkflowRecord>(&workflow, WORKFLOW_FILE);
    assert_eq!(record.value.entry, Some(Entry::Empty));
    assert_eq!(record.version, 2);
    runner.finish();
}

#[test]
fn damaged_state_is_reported_and_not_replaced() {
    let workspace = Workspace::new();
    let store = open(&workspace);
    let damaged = store.find_or_create("a").unwrap();
    let healthy = store.find_or_create("b").unwrap();
    let path = damaged.directory().join(WORKFLOW_FILE);
    fs::write(&path, "{").unwrap();

    for error in [
        store.find("a").unwrap_err(),
        store.find_or_create("a").unwrap_err(),
        store.admit(&healthy, "chatgpt", 1).unwrap_err(),
    ] {
        assert_eq!(error.code, "STATE_UNREADABLE");
    }
    assert_eq!(store.find("b").unwrap().unwrap().id(), healthy.id());
    assert_eq!(fs::read(&path).unwrap(), b"{");
}
