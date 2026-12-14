mod support;

#[path = "fixtures/sessions/guarded.rs"]
mod guarded;

use std::fs;

use couch_toss::config::Rotation;
use couch_toss::occupancy::{Level, Observation, Source, Validity, observe};
use couch_toss::protocol::RotationReason;
use couch_toss::store::OCCUPANCY_FILE;
use guarded::Guarded;
use serde_json::{Map, Value, json};

type Case<'a> = (Value, Option<Value>, &'a [(&'a str, &'a str)], bool);

fn reply(usage: Value) -> Value {
    json!({"type": "assistant", "message": {"model": "claude-opus-5-5", "usage": usage}})
}

fn usage(cached: u64) -> Value {
    json!({
        "input_tokens": 9,
        "cache_creation_input_tokens": 90,
        "cache_read_input_tokens": cached - 100,
        "output_tokens": 1,
    })
}

fn observed(records: &[Value]) -> Observation {
    let records: Vec<&Map<String, Value>> = records
        .iter()
        .map(|record| record.as_object().unwrap())
        .collect();
    observe("a", Source::EventStream, records)
}

fn level(records: &[Value]) -> Result<Level, &'static str> {
    let level = observed(records).level(&Rotation::default());
    level.map_err(|error| error.code)
}

#[test]
fn only_the_latest_occupancy_of_the_session_itself_counts() {
    for (tokens, expected) in [
        (349_999, Level::Normal),
        (350_000, Level::Warning),
        (399_999, Level::Warning),
        (400_000, Level::Rotate { overshoot: 0 }),
        (400_001, Level::Rotate { overshoot: 1 }),
    ] {
        let records = [reply(usage(tokens))];
        assert_eq!(observed(&records).tokens, Some(tokens));
        assert_eq!(level(&records), Ok(expected));
    }
    let cumulative = vec![reply(usage(300_000)); 5];
    assert_eq!(level(&cumulative), Ok(Level::Normal));

    let mut transcript = reply(usage(500_000));
    transcript["isSidechain"] = json!(true);
    let mut stream = reply(usage(500_000));
    stream["parent_tool_use_id"] = json!("toolu_1");
    let total = json!({"type": "result", "usage": usage(900_000)});
    let records = [reply(usage(200_000)), transcript, stream, total];
    assert_eq!(observed(&records).tokens, Some(200_000));
    assert_eq!(level(&records), Ok(Level::Normal));
}

#[test]
fn missing_usage_is_unobserved_or_lost_and_never_zero() {
    let zero = json!({
        "input_tokens": 0,
        "cache_creation_input_tokens": 0,
        "cache_read_input_tokens": 0,
        "output_tokens": 0,
    });
    let compaction = json!({"type": "system", "subtype": "compact_boundary"});
    let unobserved = [
        vec![],
        vec![reply(Value::Null)],
        vec![reply(zero.clone())],
        vec![reply(usage(390_000)), compaction.clone()],
        vec![reply(usage(390_000)), compaction, reply(Value::Null)],
    ];
    for records in unobserved {
        let observation = observed(&records);
        assert_eq!(
            (observation.validity, observation.tokens),
            (Validity::Unobserved, None)
        );
        assert_eq!(level(&records), Ok(Level::Normal));
    }
    for lost in [Value::Null, zero, json!({"input_tokens": 5})] {
        let records = [reply(usage(200_000)), reply(lost)];
        assert_eq!(observed(&records).validity, Validity::Lost);
        assert_eq!(level(&records), Err("BLOCKED_CONTEXT_GUARD"));
    }
}

fn with_usage(guarded: &Guarded, usage: Value) {
    guarded.use_fixture("startup", "a");
    let text = fs::read_to_string(guarded.transcript()).unwrap();
    let mut rows: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    rows.last_mut().unwrap()["message"]["usage"] = usage;
    let rows: String = rows.iter().map(|row| format!("{row}\n")).collect();
    fs::write(guarded.transcript(), rows).unwrap();
}

#[test]
fn a_run_stops_for_a_rotation_at_the_threshold() {
    let guarded = Guarded::new();
    with_usage(&guarded, usage(399_999));
    let output = guarded.run("a", &[]);
    let action = String::from_utf8(output.stdout).unwrap();
    assert!(action.contains("DEFINE_SCOPE"), "{action}");
    let warning = String::from_utf8(output.stderr).unwrap();
    assert!(warning.contains("CONTEXT_NEAR_LIMIT"), "{warning}");
    let stored = guarded.workflow().read::<Observation>(OCCUPANCY_FILE);
    let stored = stored.unwrap().unwrap().value;
    assert_eq!(
        (stored.session.as_str(), stored.tokens),
        ("a", Some(399_999))
    );
    assert_eq!(stored.source, Source::Transcript);
    assert_eq!(guarded.latest_run().context_tokens, Some(399_999));

    with_usage(&guarded, usage(400_001));
    guarded.run("a", &[]);
    assert_eq!(guarded.stop_code(), "ROTATION_BLOCKED");
    let request = guarded.workflow().pending_rotation().unwrap().unwrap();
    assert_eq!(request.reason, RotationReason::ContextLimit);
    assert_eq!(request.tokens, Some(400_001));
    assert_eq!(request.overshoot_tokens, Some(1));
}

#[test]
fn a_run_starts_only_if_compaction_cannot_come_first() {
    let window = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";
    let percent = "CLAUDE_AUTOCOMPACT_PCT_OVERRIDE";
    let large = json!({"autoCompactWindow": 1_000_000});
    let cases: [Case; 13] = [
        (large.clone(), None, &[], true),
        (json!({}), None, &[], false),
        (json!({"autoCompactWindow": "auto"}), None, &[], false),
        (json!({"autoCompactWindow": "large"}), None, &[], false),
        (json!({"autoCompactWindow": 420_000}), None, &[], false),
        (
            json!({
                "autoCompactWindow": 200_000,
                "modelSettings": {"claude-opus-5-5": {"autoCompactWindow": 1_000_000}},
            }),
            None,
            &[],
            true,
        ),
        (
            json!({"modelSettings": {"claude-sonnet-5": {"autoCompactWindow": 1_000_000}}}),
            None,
            &[],
            false,
        ),
        (
            large.clone(),
            Some(json!({"autoCompactWindow": 200_000})),
            &[],
            false,
        ),
        (json!({}), None, &[(window, "1M")], true),
        (large.clone(), None, &[(window, "200k")], false),
        (large.clone(), None, &[(window, "much")], false),
        (large.clone(), None, &[(percent, "40")], false),
        (
            large,
            None,
            &[("CLAUDE_CODE_DISABLE_1M_CONTEXT", "1")],
            false,
        ),
    ];
    for (user, project, variables, starts) in cases {
        let guarded = Guarded::new();
        guarded.use_fixture("startup", "a");
        let files = [
            (guarded.user_settings(), Some(user.clone())),
            (
                guarded.workspace.repository().join(".claude/settings.json"),
                project,
            ),
        ];
        for (path, settings) in &files {
            if let Some(settings) = settings {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, settings.to_string()).unwrap();
            }
        }
        let output = guarded.run("a", variables);
        let output = String::from_utf8(output.stdout).unwrap();
        assert_eq!(output.contains("DEFINE_SCOPE"), starts, "{user} {output}");
        if !starts {
            assert_eq!(guarded.stop_code(), "THRESHOLD_UNREACHABLE");
            assert!(output.contains("early_threshold_tokens"), "{output}");
        }
        for (path, settings) in &files {
            let text = fs::read_to_string(path).ok();
            assert_eq!(text, settings.as_ref().map(Value::to_string));
        }
    }
}

#[test]
fn an_early_threshold_allows_every_window_and_is_used() {
    let guarded = Guarded::new();
    let config = guarded.workspace.repository().join(".couch/config.yml");
    let text = fs::read_to_string(&config).unwrap();
    let early = text.replace(
        "rotation:\n",
        "rotation:\n  early_threshold_tokens: 300000\n",
    );
    assert_ne!(early, text);
    fs::write(&config, early).unwrap();
    for settings in ["{}", "{\"autoCompactWindow\": \"?\"}", "broken"] {
        fs::write(guarded.user_settings(), settings).unwrap();
        with_usage(&guarded, usage(299_999));
        let output = String::from_utf8(guarded.run("a", &[]).stdout).unwrap();
        assert!(output.contains("DEFINE_SCOPE"), "{output}");
    }
    with_usage(&guarded, usage(300_000));
    guarded.run("a", &[]);
    assert_eq!(guarded.stop_code(), "ROTATION_BLOCKED");
}
