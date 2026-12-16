mod support;

use std::fs;
use std::process::Output;

use couch_toss::config::{self, Config, Limits, Rotation};
use support::{Workspace, mode, stderr};

const URL: &str = "https://chatgpt.com/g/g-p-0123456789abcdef-reviews/project";
const PROJECT: [&str; 4] = ["--project-url", URL, "--project-name", "Reviews"];

fn run(workspace: &Workspace, arguments: &[&str]) -> Output {
    workspace
        .command(env!("CARGO_BIN_EXE_couch-toss"))
        .args(arguments)
        .output()
        .unwrap()
}

fn setup(workspace: &Workspace, arguments: &[&str]) -> Output {
    run(workspace, &[&["setup", "chatgpt"], arguments].concat())
}

fn assert_failure(output: &Output, exit_code: i32, code: &str) {
    let message = stderr(output);
    assert_eq!(output.status.code(), Some(exit_code), "{message}");
    assert!(output.stdout.is_empty());
    assert!(
        message.starts_with(&format!("error[{code}]: ")),
        "{message}"
    );
}

fn stdout(output: &Output) -> String {
    assert!(output.status.success(), "{}", stderr(output));
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn yaml(changes: &[(&str, &str)]) -> String {
    let mut text = format!(
        "version: 1\nproject_url: {URL}\nproject_name: Reviews\nmodel: GPT-6.3 Astra\neffort: Extra High\ntransport: browser\n"
    );
    for (old, new) in changes {
        assert!(text.contains(old), "{old}");
        text = text.replace(old, new);
    }
    text
}

fn write_config(workspace: &Workspace, text: &str) {
    let path = workspace.repository().join(config::PATH);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn each_provider_problem_has_its_own_error_and_leaves_no_state() {
    let workspace = Workspace::new();
    for (arguments, exit_code, code) in [
        (&["setup"][..], 2, "USAGE"),
        (&["setup", "codex"], 3, "PROVIDER_NOT_IMPLEMENTED"),
        (&["setup", "gemini"], 2, "UNKNOWN_PROVIDER"),
        (&["setup", "chatgpt"], 4, "CONFIG_NOT_FOUND"),
    ] {
        assert_failure(&run(&workspace, arguments), exit_code, code);
    }
    assert!(!workspace.state().exists());
    assert!(!workspace.repository().join(".couch").exists());
    assert!(!workspace.path("home/.claude").exists());
    assert_eq!(workspace.started_programs(), "");
}

#[test]
fn a_configuration_that_breaks_a_rule_stops_with_its_own_error() {
    let project = format!("project_url: {URL}");
    for (old, new, code) in [
        ("model: GPT-6.3 Astra", "model: GPT-6", "MODEL_NOT_ALLOWED"),
        ("model: GPT-6.3 Astra", "model: Latest", "MODEL_NOT_ALLOWED"),
        ("Extra High", "High", "EFFORT_NOT_ALLOWED"),
        ("version: 1", "version: 2", "INVALID_CONFIG"),
        (
            "version: 1",
            "version: 1\nfallback: GPT-5.6",
            "INVALID_CONFIG",
        ),
        (
            "version: 1",
            "version: 1\nlimits:\n  max_rounds: 3",
            "INVALID_CONFIG",
        ),
        (
            "version: 1",
            "version: 1\nlimits:\n  max_no_progress_rounds: 0",
            "INVALID_CONFIG",
        ),
        (
            "version: 1",
            "version: 1\nrotation:\n  early_threshold_tokens: 400000",
            "INVALID_CONFIG",
        ),
        ("transport: browser", "transport: api", "INVALID_CONFIG"),
        ("transport: browser\n", "", "INVALID_CONFIG"),
        (
            "project_name: Reviews",
            "project_name: ' '",
            "INVALID_CONFIG",
        ),
        (
            project.as_str(),
            "project_url: https://chatgpt.com/",
            "INVALID_PROJECT_URL",
        ),
        (
            project.as_str(),
            "project_url: https://chatgpt.com/g/g-0123456789-a-custom-gpt",
            "INVALID_PROJECT_URL",
        ),
        (
            project.as_str(),
            "project_url: https://chatgpt.com/g/g-p-0123456789/c/0123",
            "INVALID_PROJECT_URL",
        ),
        (
            project.as_str(),
            "project_url: https://chatgpt.com.example.com/g/g-p-0123456789/project",
            "INVALID_PROJECT_URL",
        ),
        (
            project.as_str(),
            "project_url: http://chatgpt.com/g/g-p-0123456789/project",
            "INVALID_PROJECT_URL",
        ),
        (
            project.as_str(),
            "project_url: https://chatgpt.com:443/g/g-p-0123456789/project",
            "INVALID_PROJECT_URL",
        ),
        (
            project.as_str(),
            "project_url: https://me@chatgpt.com/g/g-p-0123456789/project",
            "INVALID_PROJECT_URL",
        ),
        (
            project.as_str(),
            "project_url: https://chatgpt.com/g/g-p-0123456789/project?x=1",
            "INVALID_PROJECT_URL",
        ),
        (
            project.as_str(),
            "project_url: 'https://chatgpt.com/g/g-p-0123456789/project#top'",
            "INVALID_PROJECT_URL",
        ),
        (
            project.as_str(),
            "project_url: https://chatgpt.com/g/g-p-0123456789/project//",
            "INVALID_PROJECT_URL",
        ),
    ] {
        let workspace = Workspace::new();
        let text = yaml(&[(old, new)]);
        write_config(&workspace, &text);
        let error = config::load(&workspace.repository()).unwrap_err();
        assert_eq!((error.code, error.exit_code), (code, 4), "{text}");

        let output = setup(&workspace, &["--accept-terms-risk"]);
        assert_failure(&output, 4, code);
        let path = workspace.repository().join(config::PATH);
        assert_eq!(fs::read_to_string(path).unwrap(), text);
        assert!(!workspace.path("home/.claude").exists());
        assert_eq!(workspace.started_programs(), "");
    }

    let workspace = Workspace::new();
    let error = config::load(&workspace.repository()).unwrap_err();
    assert_eq!(error.code, "CONFIG_NOT_FOUND");
}

#[test]
fn every_form_of_the_project_url_grammar_is_accepted() {
    for url in [
        "https://chatgpt.com/g/g-p-0123456789abcdef-reviews/project",
        "https://chatgpt.com/g/g-p-0123456789abcdef-reviews/project/",
        "https://chatgpt.com/g/g-p-AZaz09%25_-x",
        "https://chatgpt.com/g/g-p-AZaz09%25_-x/",
    ] {
        let workspace = Workspace::new();
        write_config(&workspace, &yaml(&[(URL, url)]));
        let loaded = config::load(&workspace.repository()).unwrap();
        assert_eq!(loaded.project_url, url);
    }
}

#[test]
fn a_removed_limit_is_rejected_by_its_name() {
    let workspace = Workspace::new();
    for name in ["max_review_rounds", "max_run_hours"] {
        let limits = format!("version: 1\nlimits:\n  {name}: 12");
        write_config(&workspace, &yaml(&[("version: 1", &limits)]));
        let error = config::load(&workspace.repository()).unwrap_err();
        assert_eq!(error.code, "INVALID_CONFIG");
        assert!(error.message.contains(name), "{error}");
    }
}

#[test]
fn waits_and_the_reply_size_have_a_range() {
    let workspace = Workspace::new();
    for (section, name, least, most) in [
        ("limits", "max_reply_bytes", 1024, 10_000_000),
        ("rotation", "quiet_wait_seconds", 1, 600),
        ("rotation", "ready_wait_seconds", 1, 600),
        ("rotation", "previous_exit_wait_seconds", 1, 600),
    ] {
        let load = |value: u64| {
            let section = format!("version: 1\n{section}:\n  {name}: {value}");
            write_config(&workspace, &yaml(&[("version: 1", &section)]));
            config::load(&workspace.repository()).map_err(|error| error.code)
        };
        for value in [least, most] {
            assert!(load(value).is_ok(), "{name}: {value}");
        }
        for value in [least - 1, most + 1] {
            assert_eq!(
                load(value).unwrap_err(),
                "INVALID_CONFIG",
                "{name}: {value}"
            );
        }
    }
}

#[test]
fn left_out_limits_have_the_documented_defaults() {
    let workspace = Workspace::new();
    write_config(
        &workspace,
        &yaml(&[(
            "version: 1",
            "version: 1\nlimits:\n  max_rotations: 3\nrotation:\n  early_threshold_tokens: 150000",
        )]),
    );
    let config: Config = config::load(&workspace.repository()).unwrap();
    assert_eq!(
        config.limits,
        Limits {
            max_context_requests: 5,
            max_no_progress_rounds: 2,
            max_format_corrections: 2,
            max_rotations: 3,
            max_reply_minutes: 60,
            max_message_bytes: 10_000_000,
            max_reply_bytes: 262_144,
        }
    );
    assert_eq!(
        config.rotation,
        Rotation {
            warning_tokens: 350_000,
            early_threshold_tokens: Some(150_000),
            bootstrap_budget_tokens: 16_000,
            quiet_wait_seconds: 60,
            ready_wait_seconds: 60,
            previous_exit_wait_seconds: 70,
        }
    );
}

#[test]
fn setup_writes_the_file_and_records_the_acceptance_only_with_the_flag() {
    let workspace = Workspace::new();
    let machine = workspace.path("home/.claude/couch-toss");
    let text = stdout(&setup(&workspace, &PROJECT));
    assert!(text.contains(config::TERMS_NOTICE), "{text}");
    assert!(text.contains("terms risk: not accepted"), "{text}");
    assert!(!machine.exists());
    let error = config::check_terms(&machine).unwrap_err();
    assert_eq!(error.code, "TERMS_RISK_NOT_ACCEPTED");
    let written = config::load(&workspace.repository()).unwrap();
    assert_eq!(written.project_url, URL);
    assert_eq!(written.project_name, "Reviews");

    let text = stdout(&setup(&workspace, &["--accept-terms-risk"]));
    assert!(text.contains("terms risk: accepted"), "{text}");
    config::check_terms(&machine).unwrap();
    let acceptance = machine.join("terms.json");
    assert_eq!((mode(&machine), mode(&acceptance)), (0o700, 0o600));
    assert_eq!(config::load(&workspace.repository()).unwrap(), written);

    let names: Vec<_> = fs::read_dir(workspace.repository().join(".couch"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["config.yml"]);
    assert!(!workspace.state().exists());
    assert_eq!(workspace.started_programs(), "");

    let outdated = r#"{"notice_version":0,"accepted_at":1}"#;
    fs::write(&acceptance, outdated).unwrap();
    let error = config::check_terms(&machine).unwrap_err();
    assert_eq!(error.code, "TERMS_RISK_NOT_ACCEPTED");
}

#[test]
fn setup_does_not_replace_another_project_or_write_an_invalid_one() {
    let workspace = Workspace::new();
    let other = [
        "--project-url",
        "https://example.com/",
        "--project-name",
        "x",
    ];
    assert_failure(&setup(&workspace, &other), 4, "INVALID_PROJECT_URL");
    assert!(!workspace.repository().join(".couch").exists());

    stdout(&setup(&workspace, &PROJECT));
    let path = workspace.repository().join(config::PATH);
    let before = fs::read(&path).unwrap();
    stdout(&setup(&workspace, &PROJECT));
    let renamed = ["--project-url", URL, "--project-name", "Other"];
    assert_failure(&setup(&workspace, &renamed), 5, "CONFIG_EXISTS");
    assert_eq!(fs::read(&path).unwrap(), before);
}
