mod events;
mod prompt;

use std::collections::HashSet;
use std::env;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Seek, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::Duration;

use couch_handover::model::Error;
use couch_handover::output::write_output;
use serde_json::{Map, Value, json};

use crate::hook::TIME_TO_HOLD;
use crate::occupancy::{self, Observation};
use crate::store::{self, OCCUPANCY_FILE, SessionRecord, Store, Workflow};

use events::{describe, open_events, truncate};
pub use prompt::prompt;
use prompt::quoted;

const EVENTS_FILE: &str = "turn.jsonl";
const HEADER: &str = "couch-toss-turn";
const SETTINGS_FILE: &str = "session-settings.json";

const TIME_BESIDE_HOLD: Duration = Duration::from_secs(60);
const TIME_TO_EXIT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone)]
pub struct WorkSession {
    pub record: SessionRecord,
    pub model: String,
}

#[derive(Debug)]
pub struct Turn {
    child: Child,
    output: File,
    unread: Vec<u8>,
    events: Vec<Map<String, Value>>,
    refused_by_hook: HashSet<String>,
    denials: Vec<Value>,
}

impl WorkSession {
    pub fn of(store: &Store, workflow: &Workflow, id: &str) -> Result<Self, Error> {
        let record = store.session(id)?.ok_or_else(|| {
            Error::source(
                "STATE_UNREADABLE",
                format!("the record of session {id} is missing"),
            )
        })?;
        let model = match workflow.rotation_to(id)? {
            Some(rotation) => Some(rotation.model),
            None => {
                let observation = workflow.read::<Observation>(OCCUPANCY_FILE)?;
                let observation = observation.map(|stored| stored.value);
                observation
                    .filter(|observation| observation.session == id)
                    .and_then(|observation| observation.model)
            }
        };
        let model = model.ok_or_else(|| occupancy::blocked("the model of the session is unknown"));
        Ok(Self {
            record,
            model: model?,
        })
    }

    pub fn id(&self) -> &str {
        &self.record.session
    }

    pub fn wait_until_ended<T>(
        &self,
        workflow: &Workflow,
        time_to_exit: Duration,
        settle: impl FnOnce(&[Map<String, Value>], Option<Value>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let path = workflow.directory().join(EVENTS_FILE);
        let events = open_events(&path, self.id(), time_to_exit)?;
        let text = fs::read(&path).map_err(|_| store::unreadable(&path))?;
        let mut header = None;
        let mut left = Vec::new();
        for line in text.split(|byte| *byte == b'\n') {
            let Ok(event) = serde_json::from_slice::<Map<String, Value>>(line) else {
                continue;
            };
            match event.get("type").and_then(Value::as_str) {
                Some(HEADER) => header = event.get(HEADER).cloned(),
                Some("assistant" | "system") => left.push(event),
                _ => {}
            }
        }
        let settled = settle(&left, header)?;
        truncate(&events, &path)?;
        Ok(settled)
    }

    pub fn start(
        &self,
        store: &Store,
        workflow: &Workflow,
        prompt: &str,
        header: &Value,
        time_to_exit: Duration,
    ) -> Result<Turn, Error> {
        let record = store.session(self.id())?;
        let record = record.as_ref().unwrap_or(&self.record);
        let path = workflow.directory().join(EVENTS_FILE);
        let mut events = open_events(&path, self.id(), time_to_exit)?;
        truncate(&events, &path)?;
        let header = json!({"type": HEADER, HEADER: header});
        writeln!(events, "{header}").map_err(|_| store::unreadable(&path))?;
        let output = OpenOptions::new().read(true).write(true).open(&path);
        let output = output.map_err(|_| store::unreadable(&path))?;
        let settings = workflow.directory().join(SETTINGS_FILE);
        write_output(
            hook_settings()?.to_string().as_bytes(),
            &settings,
            true,
            &[],
        )?;

        let input = prompt_file(workflow.directory(), prompt)
            .map_err(|_| Error::output("OUTPUT_FAILED", "the prompt could not be written"))?;

        let has_transcript = Path::new(&record.transcript).is_file();
        let identity = match has_transcript {
            true => "--resume",
            false => "--session-id",
        };
        let spawn = |program: OsString| {
            let mut command = Command::new(program);
            command
                .arg("-p")
                .args([identity, self.id()])
                .args(["--model", &self.model])
                .args(["--permission-mode", &record.permission_mode])
                .args(["--output-format", "stream-json", "--verbose"])
                .arg("--settings")
                .arg(&settings)
                .current_dir(store.root())
                .stdin(input.try_clone()?)
                .stdout(events.try_clone()?)
                .stderr(Stdio::null());
            if let Some(effort) = &record.effort {
                command.args(["--effort", effort]);
            }
            command.spawn()
        };
        let child = spawn("claude".into()).or_else(|error| {
            let program = env::var_os("CLAUDE_CODE_EXECPATH");
            match program.filter(|_| error.kind() == ErrorKind::NotFound) {
                Some(program) => spawn(program),
                None => Err(error),
            }
        });
        let child = child.map_err(|_| {
            Error::source("SESSION_NOT_STARTED", "the claude program did not start")
        })?;
        Ok(Turn {
            child,
            output,
            unread: Vec::new(),
            events: Vec::new(),
            refused_by_hook: HashSet::new(),
            denials: Vec::new(),
        })
    }
}

pub fn turn(
    turn: &mut Turn,
    session: &WorkSession,
    mut watch: impl FnMut(Option<&[Map<String, Value>]>) -> Result<(), Error>,
) -> Result<(), Error> {
    loop {
        let has_exited = turn.has_exited();
        let has_new = turn.read_events()?;
        watch(has_new.then_some(turn.events.as_slice()))?;
        if has_exited {
            break;
        }
        sleep(POLL_INTERVAL);
    }
    let refused = &turn.refused_by_hook;
    let is_denied = |denial: &&Value| {
        let call = denial["tool_use_id"].as_str();
        call.is_none_or(|call| !refused.contains(call))
    };
    let Some(denial) = turn.denials.iter().find(is_denied) else {
        return Ok(());
    };
    Err(Error::source(
        "BLOCKED_PERMISSION",
        format!(
            "session {id} may not call {}; open it with claude --resume {id}",
            describe(denial),
            id = session.id()
        ),
    ))
}

pub fn end_session(session: &str) -> Result<bool, Error> {
    // Only successors generated by register() can be ended by a start hook.
    if !uuid::Uuid::parse_str(session).is_ok_and(|id| id.to_string() == session) {
        return Err(still_running(session));
    }
    let mut command = Command::new("/usr/bin/pkill");
    command.arg("-KILL");
    if cfg!(target_os = "macos") {
        command.arg("-a");
    }
    let pattern = format!("(^|[[:space:]])--(session-id|resume) {session}([[:space:]]|$)");
    let status = command.args(["-f", "--", &pattern]).status();
    match status.ok().and_then(|status| status.code()) {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(still_running(session)),
    }
}

fn prompt_file(directory: &Path, prompt: &str) -> io::Result<File> {
    let mut file = tempfile::tempfile_in(directory)?;
    file.write_all(prompt.as_bytes())?;
    file.rewind()?;
    Ok(file)
}

fn hook_settings() -> Result<Value, Error> {
    let program = env::current_exe()
        .map_err(|_| Error::source("PROGRAM_UNKNOWN", "the path of couch-toss is unknown"))?;
    let command = format!("{} hook", quoted(&program.to_string_lossy()));
    let hook = json!([{"hooks": [{"type": "command", "command": command}]}]);
    let time_limit = (TIME_TO_HOLD + TIME_BESIDE_HOLD).as_secs();
    let gate = json!([{"hooks": [
        {"type": "command", "command": command, "timeout": time_limit}
    ]}]);
    Ok(json!({"hooks": {"SessionStart": gate, "PreToolUse": hook, "Stop": hook}}))
}

pub fn still_running(session: &str) -> Error {
    Error::source(
        "RECOVERY_REQUIRED",
        format!(
            "a process of work session {session} or of the one before it has not ended; end it and run again"
        ),
    )
}
