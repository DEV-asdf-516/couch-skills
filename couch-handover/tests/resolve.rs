use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

const ROLLOUT: &str = "0199demo-0000-7000-8000-000000000001";
const ROLLOUT_NAME: &str = "rollout-2026-02-03T10-00-00-0199demo-0000-7000-8000-000000000001.jsonl";

struct Roots(tempfile::TempDir);

impl Roots {
    fn empty() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn with_fixtures() -> Self {
        let roots = Self::empty();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/resolve");
        let home = roots.path("home").to_str().unwrap().to_owned();
        copy(&source, roots.0.path(), &home);
        roots
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.0.path().join(relative)
    }

    fn add(&self, relative: &str, bytes: &[u8]) {
        let path = self.path(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn run(&self, arguments: &[&str]) -> Output {
        let work = self.path("work");
        fs::create_dir_all(&work).unwrap();
        Command::new(env!("CARGO_BIN_EXE_couch-handover"))
            .env_clear()
            .env("HOME", self.path("home"))
            .env("CLAUDE_CONFIG_DIR", self.path("claude"))
            .env("CODEX_HOME", self.path("codex"))
            .current_dir(work)
            .args(arguments)
            .output()
            .unwrap()
    }

    fn export(&self, arguments: &[&str]) -> Value {
        let output = self.run(&[arguments, &["--stdout"]].concat());
        assert!(output.status.success(), "{}", stderr(&output));
        toon_format::decode_strict(std::str::from_utf8(&output.stdout).unwrap()).unwrap()
    }

    fn fails(&self, arguments: &[&str], exit_code: i32, code: &str) -> String {
        let output = self.run(arguments);
        let message = stderr(&output);
        assert_eq!(output.status.code(), Some(exit_code), "{message}");
        assert!(output.stdout.is_empty());
        assert!(
            message.starts_with(&format!("error[{code}]: ")),
            "{message}"
        );
        assert_eq!(message.lines().count(), 1, "{message}");
        assert!(!self.path("work/handover.toon").exists());
        message
    }

    fn list(&self, arguments: &[&str]) -> Vec<String> {
        let output = self.run(&[&["list"], arguments].concat());
        assert!(output.status.success(), "{}", stderr(&output));
        let text = String::from_utf8(output.stdout).unwrap();
        text.lines().map(str::to_owned).collect()
    }
}

fn copy(from: &Path, to: &Path, home: &str) {
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            fs::create_dir_all(&target).unwrap();
            copy(&entry.path(), &target, home);
        } else {
            let text = fs::read_to_string(entry.path()).unwrap();
            fs::write(target, text.replace("@HOME@", home)).unwrap();
        }
    }
}

fn codex_fixture(name: &str) -> Vec<u8> {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codex");
    fs::read(fixtures.join(name)).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

fn contents(document: &Value) -> Vec<&Value> {
    let events = document["events"].as_array().unwrap();
    events.iter().map(|event| &event["content"]).collect()
}

#[test]
fn a_fork_with_a_copied_prefix_uses_the_child_id_and_directory() {
    let roots = Roots::empty();
    let prefix = json!({"type":"user","uuid":"u1","sessionId":"original","cwd":"/before","version":"2.1.358","timestamp":"2026-01-01T00:00:00Z","origin":{"kind":"human"},"message":{"role":"user","content":"before"}});
    let link = json!({"type":"derived-from","sessionId":"child","sessions":[{"id":"original","via":"fork"}]});
    let next = json!({"type":"user","uuid":"u2","parentUuid":"u1","sessionId":"child","cwd":"/after","version":"2.1.358","timestamp":"2026-01-02T00:00:00Z","origin":{"kind":"human"},"message":{"role":"user","content":"after"}});
    roots.add(
        "claude/projects/-demo/original.jsonl",
        format!("{prefix}\n").as_bytes(),
    );
    let child = "claude/projects/-demo/child.jsonl";
    // The copied history may extend beyond the first discovery chunk.
    let notice =
        json!({"type":"last-prompt","sessionId":"original","lastPrompt":"x".repeat(70_000)});
    roots.add(
        child,
        format!("{prefix}\n{notice}\n{link}\n{next}\n").as_bytes(),
    );
    let exported = roots.export(&["--session", "child", "--cwd", "/after"]);
    assert_eq!(contents(&exported), [&json!("before"), &json!("after")]);
    assert_eq!(
        contents(&roots.export(&["--session", "original"])),
        [&json!("before")]
    );
    assert_eq!(
        contents(&roots.export(&["--session", "child", "--include-ancestors"])),
        contents(&exported)
    );

    for invalid in [
        format!("{prefix}\n{next}\n"),
        format!("{prefix}\n{link}\n{next}\n").replace("fork", "clear"),
        format!("{prefix}\n{link}\n{next}\n")
            .replace("\"parentUuid\":\"u1\"", "\"parentUuid\":null"),
        format!("{prefix}\n{link}\n{next}\n{prefix}\n"),
    ] {
        roots.add(child, invalid.as_bytes());
        roots.fails(
            &["--input", roots.path(child).to_str().unwrap()],
            4,
            "UNSUPPORTED_FORMAT",
        );
    }
}

fn ids(lines: &[String]) -> Vec<&str> {
    lines
        .iter()
        .map(|line| line.split('\t').nth(2).unwrap())
        .collect()
}

#[test]
fn a_codex_thread_is_found_in_every_stored_form() {
    let plain = codex_fixture("conversation.jsonl");
    let compressed = codex_fixture("conversation.jsonl.zst");
    let sessions = format!("codex/sessions/2026/02/03/{ROLLOUT_NAME}");
    let cases = [
        (sessions.clone(), &plain),
        (format!("{sessions}.zst"), &compressed),
        (format!("codex/archived_sessions/{ROLLOUT_NAME}"), &plain),
    ];
    let mut exports = Vec::new();
    for (path, bytes) in &cases {
        let roots = Roots::empty();
        roots.add(path, bytes);
        let document = roots.export(&["--session", ROLLOUT, "--include-tools"]);
        let latest = roots.export(&["--provider", "codex", "--latest", "--include-tools"]);
        assert_eq!(document, latest);
        exports.push(document["events"].clone());
    }
    assert_eq!(exports[0].as_array().unwrap().len(), 32);
    assert!(exports.iter().all(|events| *events == exports[0]));
}

#[test]
fn a_rewound_pair_is_one_session_and_unlinked_files_are_ambiguous() {
    let roots = Roots::empty();
    let base = "codex/archived_sessions/rollout-2026-02-03T10-00-00-demo-rewind.jsonl";
    let segment = "codex/sessions/2026/02/03/rollout-2026-02-03T11-00-00-demo-rewind.jsonl";
    roots.add(base, &codex_fixture("rewind-base.jsonl"));
    roots.add(segment, &codex_fixture("rewind-segment.jsonl"));
    for selector in [
        &["--session", "demo-rewind"][..],
        &["--provider", "codex", "--latest"],
    ] {
        let document = roots.export(selector);
        assert_eq!(contents(&document), ["First", "One", "Edited", "Three"]);
        assert_eq!(document["sessions"].as_array().unwrap().len(), 1);
        let files = document["sources"].as_array().unwrap().iter();
        let files: Vec<&Value> = files.map(|source| &source["file"]).collect();
        assert_eq!(
            files,
            ["codex:demo-rewind:rollout", "codex:demo-rewind:rewind-1"]
        );
    }
    assert_eq!(ids(&roots.list(&[])), ["demo-rewind"]);

    let copy = "codex/sessions/2026/02/04/rollout-2026-02-04T10-00-00-demo-rewind.jsonl";
    roots.add(copy, &codex_fixture("rewind-base.jsonl"));
    let message = roots.fails(&["--session", "demo-rewind"], 3, "AMBIGUOUS_SESSION");
    assert_eq!(message.matches("codex - demo-rewind 2026-").count(), 3);
    roots.fails(&["--provider", "codex", "--latest"], 3, "AMBIGUOUS_SESSION");
}

#[test]
fn a_damaged_file_fails_by_id_and_is_never_the_latest() {
    let roots = Roots::empty();
    let compressed = codex_fixture("conversation.jsonl.zst");
    let damaged = format!("codex/sessions/2026/02/03/{ROLLOUT_NAME}.zst");
    roots.add(&damaged, &compressed[..compressed.len() / 2]);
    roots.fails(&["--session", ROLLOUT], 4, "DAMAGED_COMPRESSION");
    let output = roots.run(&["--provider", "codex", "--latest"]);
    assert_eq!(output.status.code(), Some(3));

    roots.add(
        "codex/sessions/2026/02/02/rollout-2026-02-02T10-00-00-demo-compacted.jsonl",
        &codex_fixture("compacted.jsonl"),
    );
    let output = roots.run(&["--provider", "codex", "--latest", "--stdout"]);
    assert!(output.status.success());
    assert_eq!(
        stderr(&output),
        "warning[SESSION_SKIPPED]: sessions without a readable id or record time were left out, codex, count 1\n"
    );
    let direct = roots.run(&["--session", "demo-compacted", "--stdout"]);
    assert_eq!(output.stdout, direct.stdout);
}

#[test]
fn list_orders_by_record_time_then_provider_host_and_id() {
    let roots = Roots::with_fixtures();
    for (file, age) in [
        ("claude/projects/-work-other/c-late.jsonl", 900),
        (
            "codex/archived_sessions/rollout-2026-05-01T08-00-00-x-old.jsonl",
            0,
        ),
        ("claude/projects/-work-demo/c-beta.jsonl", 100),
        ("claude/projects/-work-demo/c-alpha.jsonl", 500),
    ] {
        let file = File::options().append(true).open(roots.path(file)).unwrap();
        let time = SystemTime::now() - Duration::from_secs(age);
        file.set_modified(time).unwrap();
    }
    let expected = [
        "claude\t-\tc-late\t2026-05-01T12:00:00.000Z\t/work/other",
        "antigravity\t-\tg-both\t2026-05-01T10:00:00Z\t-",
        "claude\t-\tc-alpha\t2026-05-01T10:00:00.000Z\t/work/demo",
        "claude\t-\tc-beta\t2026-05-01T10:00:00.000Z\t~/project",
        "codex\t-\tx-main\t2026-05-01T10:00:00.000Z\t/work/demo",
        "antigravity\t-\tg-cut\t2026-05-01T09:00:00Z\t-",
        "codex\t-\tx-old\t2026-05-01T08:00:00.000Z\t/work/demo",
        "antigravity\t-\tg-shared\t2026-05-01T07:00:00Z\t-",
        "antigravity\tide\tg-shared\t2026-05-01T06:00:00Z\t-",
        "antigravity\tcli\tg-cli\t2026-05-01T05:00:00Z\t-",
    ];
    assert_eq!(roots.list(&[]), expected);
    let output = roots.run(&["list"]);
    let codes: Vec<String> = stderr(&output)
        .lines()
        .map(|line| line.split(": ").next().unwrap().to_owned())
        .collect();
    assert_eq!(
        codes,
        ["warning[SESSION_SKIPPED]", "warning[UNSUPPORTED_STORAGE]"]
    );

    assert_eq!(
        ids(&roots.list(&["--provider", "codex"])),
        ["x-main", "x-old"]
    );
    assert_eq!(ids(&roots.list(&["--host", "ide"])), ["g-shared"]);
    let output = roots.run(&["list", "--provider", "codex", "--format", "json"]);
    let listed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        listed[0],
        json!({
            "provider": "codex",
            "host": null,
            "session_id": "x-main",
            "last_record_time": "2026-05-01T10:00:00.000Z",
            "cwd": "/work/demo",
            "from_cache": false,
        })
    );
}

#[test]
fn text_list_shows_twenty_sessions_unless_asked_for_more() {
    let roots = Roots::empty();
    for index in 0..30 {
        let id = format!("c-{index:02}");
        let row = json!({"type": "user", "uuid": format!("{id}-u0"), "parentUuid": null, "sessionId": id,
            "timestamp": format!("2026-05-01T10:{index:02}:00.000Z"), "version": "2.1.300", "cwd": "/work/demo",
            "isSidechain": false, "message": {"role": "user", "content": "hello"}, "origin": {"kind": "human"}});
        roots.add(
            &format!("claude/projects/-work-demo/{id}.jsonl"),
            format!("{row}\n").as_bytes(),
        );
    }
    let newest: Vec<String> = (0..30).rev().map(|index| format!("c-{index:02}")).collect();

    let text = roots.list(&[]);
    assert_eq!(text.len(), 21);
    assert_eq!(ids(&text[..20]), newest[..20]);
    assert_eq!(text[20], "... 10 more (--limit <N> or --all)");
    assert_eq!(ids(&roots.list(&["--all"])), newest);
    assert_eq!(ids(&roots.list(&["--limit", "5"])), newest[..5]);

    let json_ids = |arguments: &[&str]| -> Vec<String> {
        let output = roots.run(&[&["list", "--format", "json"], arguments].concat());
        assert!(output.status.success(), "{}", stderr(&output));
        let listed: Value = serde_json::from_slice(&output.stdout).unwrap();
        let sessions = listed.as_array().unwrap();
        sessions
            .iter()
            .map(|session| session["session_id"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(json_ids(&[]), newest);
    assert_eq!(json_ids(&["--limit", "5"]), newest[..5]);
    roots.fails(&["list", "--limit", "5", "--all"], 2, "USAGE");
    roots.fails(&["list", "--limit", "0"], 2, "USAGE");
}

#[test]
fn cwd_matches_the_first_recorded_directory() {
    let roots = Roots::with_fixtures();
    let listed = roots.list(&["--cwd", "/work/./other/../demo/"]);
    assert_eq!(ids(&listed), ["c-alpha", "x-main", "x-old"]);
    assert!(roots.list(&["--cwd", "/work/second"]).is_empty());
    let project = roots.path("home/project");
    let project = project.to_str().unwrap();
    assert_eq!(ids(&roots.list(&["--cwd", project])), ["c-beta"]);

    let selector = ["--provider", "claude", "--latest"];
    assert_eq!(contents(&roots.export(&selector)), ["late"]);
    let in_demo = [&selector[..], &["--cwd", "/work/demo"]].concat();
    assert_eq!(contents(&roots.export(&in_demo)), ["alpha", "alpha"]);
    let nowhere = [&selector[..], &["--cwd", "/nowhere"]].concat();
    roots.fails(&nowhere, 3, "SESSION_NOT_FOUND");

    let antigravity = ["--provider", "antigravity", "--cwd", "/work/demo"];
    let list = [&["list"], &antigravity[..]].concat();
    roots.fails(&list, 3, "CWD_UNSUPPORTED");
    let latest = [&antigravity[..], &["--latest"]].concat();
    roots.fails(&latest, 3, "CWD_UNSUPPORTED");
    assert_eq!(
        roots.list(&["--host", "cli", "--cwd", "/work/demo"]),
        ["antigravity\tcli\tg-cached\t-\t/work/demo\tcache"]
    );
}

#[test]
fn child_sessions_are_selected_only_by_id() {
    let roots = Roots::with_fixtures();
    assert_eq!(
        contents(&roots.export(&["--session", "c-child"])),
        ["child"]
    );
    assert_eq!(
        contents(&roots.export(&["--session", "x-child"])),
        ["child thread"]
    );
    let latest = roots.export(&["--provider", "codex", "--latest"]);
    assert_eq!(contents(&latest), ["main"]);
}

#[test]
fn wrong_selections_fail_without_output() {
    let roots = Roots::with_fixtures();
    roots.fails(&["--session", "c-nothing"], 3, "SESSION_NOT_FOUND");
    roots.fails(
        &["--provider", "codex", "--session", "c-alpha"],
        3,
        "SESSION_NOT_FOUND",
    );
    roots.fails(&["--session", "c-empty"], 4, "EMPTY_SOURCE");
    for arguments in [
        &["--latest"][..],
        &["--session", "a", "--latest"],
        &["--session", "a", "--input", "b"],
        &["--input", "b", "--hook-stdin"],
        &["--provider", "codex", "--session", "a", "--host", "cli"],
        &["--input", "b", "--cwd", "/work"],
        &["--host", "cli", "--session", "a", "--branch", "b"],
        &["list", "--provider", "claude", "--host", "cli"],
    ] {
        roots.fails(arguments, 2, "USAGE");
    }
}

#[test]
fn antigravity_prefers_the_full_transcript() {
    let roots = Roots::with_fixtures();
    let full = roots.export(&["--session", "g-both"]);
    assert_eq!(contents(&full), ["uncut"]);
    assert_eq!(full["statistics"]["truncated_records"], 0);

    let cut = roots.export(&["--session", "g-cut"]);
    assert_eq!(contents(&cut), ["un<truncated 9 bytes>cut"]);
    assert_eq!(cut["statistics"]["truncated_records"], 1);
    assert_eq!(cut["warnings"][0]["code"], "SOURCE_TRUNCATED");

    let input = "home/.gemini/antigravity/brain/g-both/.system_generated/logs/transcript.jsonl";
    let input = roots.path(input);
    let given = roots.export(&["--input", input.to_str().unwrap()]);
    assert_eq!(contents(&given), ["un<truncated 9 bytes>cut"]);
}

#[test]
fn antigravity_conversations_without_one_transcript_fail() {
    let roots = Roots::with_fixtures();
    roots.fails(&["--session", "g-database"], 4, "UNSUPPORTED_STORAGE");
    roots.fails(&["--session", "g-legacy"], 4, "UNSUPPORTED_STORAGE");
    roots.fails(&["--session", "g-cached"], 3, "SESSION_NOT_FOUND");
    roots.fails(&["--session", "g-artifacts"], 3, "SESSION_NOT_FOUND");

    let message = roots.fails(&["--session", "g-shared"], 3, "AMBIGUOUS_SESSION");
    for candidate in [
        "antigravity - g-shared 2026-05-01T07:00:00Z",
        "antigravity ide g-shared 2026-05-01T06:00:00Z",
    ] {
        assert!(message.contains(candidate), "{message}");
    }
    let ide = roots.export(&["--session", "g-shared", "--host", "ide"]);
    assert_eq!(contents(&ide), ["ide copy"]);
    assert_eq!(ide["sources"][0]["source_host"], "ide");
    let app = roots.export(&["--session", "g-shared", "--host", "app"]);
    assert_eq!(contents(&app), ["app copy"]);
}

#[test]
fn the_provider_of_an_input_file_is_detected() {
    let roots = Roots::with_fixtures();
    let antigravity = "home/.gemini/antigravity/brain/g-both/.system_generated/logs";
    let antigravity = format!("{antigravity}/transcript_full.jsonl");
    for (provider, file) in [
        ("claude", "claude/projects/-work-demo/c-alpha.jsonl"),
        (
            "codex",
            "codex/archived_sessions/rollout-2026-05-01T08-00-00-x-old.jsonl",
        ),
        ("antigravity", &antigravity),
    ] {
        let file = roots.path(file);
        let file = file.to_str().unwrap();
        let document = roots.export(&["--input", file]);
        assert_eq!(document["provider"], provider);
        let other = if provider == "claude" {
            "codex"
        } else {
            "claude"
        };
        roots.fails(
            &["--provider", other, "--input", file],
            3,
            "PROVIDER_MISMATCH",
        );
    }

    roots.add("plain.jsonl", b"{\"text\":\"secret\"}\n");
    let plain = roots.path("plain.jsonl");
    let message = roots.fails(
        &["--input", plain.to_str().unwrap()],
        3,
        "PROVIDER_UNDETERMINED",
    );
    assert!(!message.contains("secret"));
}
