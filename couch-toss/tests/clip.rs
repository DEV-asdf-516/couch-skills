mod support;

use std::fs::{self, File};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, SystemTime};

use support::{Workspace, mode};

fn workspace() -> Workspace {
    let workspace = Workspace::new();
    let clipboard = workspace.path("clipboard");
    for name in ["pbpaste", "wl-paste", "xclip"] {
        workspace.add_program(name, &format!("exec /bin/cat '{}'", clipboard.display()));
    }
    for name in ["first", "second"] {
        fs::create_dir(workspace.path(name)).unwrap();
    }
    workspace
}

fn clip(workspace: &Workspace, run: &str, arguments: &[&str]) -> Command {
    let mut command = workspace.command(env!("CARGO_BIN_EXE_couch-toss"));
    command
        .arg("clip")
        .args(arguments)
        .env("COUCH_TOSS_REPLIES", workspace.path(run));
    command
}

fn print(workspace: &Workspace, run: &str, arguments: &[&str]) -> String {
    let output = clip(workspace, run, arguments).output().unwrap();
    assert!(output.status.success(), "{}", support::stderr(&output));
    String::from_utf8(output.stdout).unwrap()
}

fn start_arm(workspace: &Workspace, run: &str) -> Child {
    let mut command = clip(workspace, run, &["arm"]);
    command.stdout(Stdio::piped()).spawn().unwrap()
}

fn is_waiting(child: &mut Child) -> bool {
    sleep(Duration::from_millis(700));
    child.try_wait().unwrap().is_none()
}

fn reply(request_id: &str) -> String {
    format!("v: 1\nrequest_id: {request_id}\nverdict: 승인\n")
}

fn lock(workspace: &Workspace) -> PathBuf {
    workspace.path("home/.claude/couch-toss/clipboard.lock")
}

#[test]
fn overlapping_copies_store_each_reply_only_under_its_request() {
    let workspace = workspace();
    let clipboard = workspace.path("clipboard");
    assert_eq!(print(&workspace, "first", &["arm"]), "ARMED\n");
    let mut second = start_arm(&workspace, "second");

    fs::write(&clipboard, "text of the user").unwrap();
    assert_eq!(print(&workspace, "first", &["save", "req-1"]), "NO_MATCH\n");
    fs::write(&clipboard, reply("req-12")).unwrap();
    assert_eq!(print(&workspace, "first", &["save", "req-1"]), "NO_MATCH\n");
    assert!(is_waiting(&mut second));
    assert_eq!(fs::read_dir(workspace.path("first")).unwrap().count(), 0);

    fs::write(&clipboard, reply("req-1")).unwrap();
    assert_eq!(print(&workspace, "first", &["save", "req-1"]), "SAVED\n");
    let output = second.wait_with_output().unwrap();
    assert_eq!(output.stdout, b"ARMED\n");
    assert_eq!(
        print(&workspace, "second", &["save", "req-2"]),
        "NO_MATCH\n"
    );
    fs::write(&clipboard, reply("req-2")).unwrap();
    assert_eq!(print(&workspace, "second", &["save", "req-2"]), "SAVED\n");
    assert!(!lock(&workspace).exists());

    for (run, request_id) in [("first", "req-1"), ("second", "req-2")] {
        let path = workspace.path(run).join(format!("{request_id}-reply.txt"));
        assert_eq!(fs::read_to_string(&path).unwrap(), reply(request_id));
        assert_eq!(mode(&path), 0o600);
        assert_eq!(fs::read_dir(workspace.path(run)).unwrap().count(), 1);
    }
}

#[test]
fn a_lock_older_than_a_minute_is_taken_over() {
    let workspace = workspace();
    let set_age = |seconds| {
        let time = SystemTime::now() - Duration::from_secs(seconds);
        File::open(lock(&workspace))
            .unwrap()
            .set_modified(time)
            .unwrap();
    };
    assert_eq!(print(&workspace, "first", &["arm"]), "ARMED\n");
    set_age(50);
    let mut second = start_arm(&workspace, "second");
    assert!(is_waiting(&mut second));
    set_age(61);
    assert_eq!(second.wait_with_output().unwrap().stdout, b"ARMED\n");

    fs::write(workspace.path("clipboard"), reply("req-1")).unwrap();
    assert_eq!(print(&workspace, "first", &["save", "req-1"]), "SAVED\n");
    let mut third = start_arm(&workspace, "first");
    assert!(is_waiting(&mut third));
    third.kill().unwrap();
    third.wait().unwrap();
}

#[test]
fn one_of_several_waiting_processes_takes_an_old_lock() {
    let workspace = workspace();
    assert_eq!(print(&workspace, "first", &["arm"]), "ARMED\n");
    let mut waiting: Vec<_> = (0..6).map(|_| start_arm(&workspace, "second")).collect();
    let time = SystemTime::now() - Duration::from_secs(61);
    File::open(lock(&workspace))
        .unwrap()
        .set_modified(time)
        .unwrap();
    sleep(Duration::from_secs(2));
    let mut armed = 0;
    for child in &mut waiting {
        match child.try_wait().unwrap() {
            Some(_) => armed += 1,
            None => child.kill().unwrap(),
        }
        child.wait().unwrap();
    }
    assert_eq!(armed, 1);
}
