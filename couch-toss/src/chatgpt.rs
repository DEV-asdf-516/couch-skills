use std::collections::HashSet;
use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Seek};

use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use couch_handover::model::Error;
use couch_handover::output::write_output;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use tempfile::TempDir;
use uuid::Uuid;

use crate::clip;
use crate::config::Config;
use crate::provider::{Chat, Delivery, Label, Labels, Message, Mode, Provider};
use crate::store::EffectOutcome;

const AGENT: &str = include_str!("../agents/chatgpt-browser.md");
const CHAT_URL: &str =
    r"\Ahttps://chatgpt\.com/g/(g-p-[0-9A-Za-z]+)[^/?#]*/c/([0-9A-Za-z-]+)/?(?:[?#].*)?\z";
const PROJECT_ID: &str = r"/g/(g-p-[0-9A-Za-z]+)";
const CHROME_SERVER: &str = "claude-in-chrome";
const CHROME_TOOLS: &str = "mcp__claude-in-chrome__";
const CHROME_MISSING: &str = "Browser extension is not connected";
const CHROME_DOWN: &[&str] = &["failed", "disconnected", "needs-auth", "disabled"];
const RESULT_TOOL: &str = "StructuredOutput";
const UPLOAD_ROOT: &str = "/tmp";
const UPLOAD_PREFIX: &str = "ct-";

const TIME_BESIDE_REPLY: Duration = Duration::from_secs(10 * 60);
const TIME_TO_EXIT: Duration = Duration::from_secs(10);
const LONGEST_LABEL: usize = 40;
const MOST_LABELS: usize = 10;

#[derive(Debug, Clone)]
pub struct ChatGpt {
    pub project_url: String,
    pub project_name: String,
    pub wait_minutes: u32,
    pub time_limit: Duration,
}

impl ChatGpt {
    pub fn new(config: &Config) -> Self {
        let wait_minutes = config.limits.max_reply_minutes;
        Self {
            project_url: config.project_url.clone(),
            project_name: config.project_name.clone(),
            wait_minutes,
            time_limit: Duration::from_secs(u64::from(wait_minutes) * 60) + TIME_BESIDE_REPLY,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FrontMatter {
    name: String,
    description: String,
    model: String,
    effort: String,
    tools: String,
    #[serde(rename = "disallowedTools")]
    disallowed_tools: String,
}

#[derive(Debug, Deserialize)]
struct Contract {
    input: Value,
    steps: Vec<Step>,
    output: Value,
}

#[derive(Debug, Deserialize)]
struct Step {
    id: String,
}

struct Agent {
    front_matter: FrontMatter,
    prompt: &'static str,
    contract: Contract,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BrowserResult {
    status: String,
    failed_step: Option<String>,
    sent: Option<u8>,
    project_name: Option<String>,
    account_label: Option<String>,
    chat_url: Option<String>,
    model_label: Option<String>,
    label_before_send: Option<String>,
    label_after_send: Option<String>,
    label_after_reply: Option<String>,
    visible_options: Vec<String>,
}

enum Finished {
    Exited(Vec<u8>),
    Stopped,
    Running(u32),
}

impl Provider for ChatGpt {
    fn deliver(&self, message: &Message) -> Delivery {
        let agent = Agent::embedded();
        let started = self
            .command(message, &agent)
            .and_then(|(command, output, uploads)| Ok((start(command, &output)?, output, uploads)));
        let (child, output, uploads) = match started {
            Ok(started) => started,
            Err(problem) => return Delivery::failed(EffectOutcome::NotDone, problem),
        };
        let reply = message.directory.join(clip::reply_file(message.request_id));
        let mut delivery = match wait(child, output, self.time_limit) {
            Finished::Exited(events) => self.judge(message, &agent, &events),
            Finished::Stopped => unknown(),
            Finished::Running(process) => {
                let _ = uploads.keep();
                Delivery {
                    running_process: Some(process),
                    ..unknown()
                }
            }
        };
        delivery.reply = reply.is_file().then_some(reply);
        delivery
    }
}

impl ChatGpt {
    fn command(&self, message: &Message, agent: &Agent) -> Result<(Command, File, TempDir), Error> {
        let directory = message.directory;
        let not_started =
            |_| Error::output("OUTPUT_FAILED", "the round directory could not be written");
        let request = format!("{}-request.txt", message.request_id);
        write_output(
            message.text.as_bytes(),
            &directory.join(&request),
            true,
            &[],
        )?;
        let output = tempfile::tempfile_in(directory).map_err(not_started)?;

        let program = env::current_exe().map_err(not_started)?;
        let program = quoted(&program.to_string_lossy());
        let arm = format!("{program} clip arm");
        let save = format!("{program} clip save {}", message.request_id);
        let labels = &agent.contract.input;
        let uploads = tempfile::Builder::new()
            .prefix(UPLOAD_PREFIX)
            .tempdir_in(UPLOAD_ROOT)
            .map_err(not_started)?;
        let staged = uploads.path().canonicalize().map_err(not_started)?;
        let mut files = Vec::new();
        if message.mode == Mode::Send {
            let sources = std::iter::once(directory.join(&request)).chain(message.files.to_vec());
            for source in sources {
                let name = source
                    .file_name()
                    .ok_or_else(|| not_started(ErrorKind::NotFound.into()))?;
                let target = staged.join(name);
                fs::copy(&source, &target).map_err(not_started)?;
                files.push(target);
            }
        }
        let input = json!({
            "start_at": match message.mode {
                Mode::Send => "check_composer",
                Mode::Collect => "wait_reply",
            },
            "project_url": self.project_url,
            "project_name": self.project_name,
            "chat_url": message.chat.map(|chat| &chat.url),
            "account_label": message.chat.and_then(|chat| chat.account_label.as_ref()),
            "model_label": labels["model_label"],
            "effort_label": labels["effort_label"],
            "composer_label": labels["composer_label"],
            "files": files,
            "message": format!("couch-toss {}: follow {request} exactly.", message.request_id),
            "draft_prefix": labels["draft_prefix"],
            "wait_minutes": self.wait_minutes,
            "arm_command": arm,
            "save_command": save,
            "request_id": message.request_id,
        });

        let front_matter = &agent.front_matter;
        let list = |names: &str| -> Vec<String> {
            names
                .split(',')
                .map(|name| name.trim().to_owned())
                .collect()
        };
        let tools = list(&front_matter.tools);
        let mut allowed: Vec<_> = tools
            .iter()
            .filter(|tool| *tool != "Bash")
            .cloned()
            .collect();
        allowed.extend([arm, save].map(|command| format!("Bash({command})")));
        let agents = json!({
            &front_matter.name: {
                "description": front_matter.description,
                "prompt": agent.prompt,
                "model": front_matter.model,
                "effort": front_matter.effort,
                "tools": tools,
                "disallowedTools": list(&front_matter.disallowed_tools),
            }
        });

        let mut command = Command::new("claude");
        command
            .args(["-p", &input.to_string(), "--chrome"])
            .args(["--session-id", &Uuid::new_v4().to_string()])
            .args(["--agents", &agents.to_string()])
            .args(["--agent", &front_matter.name])
            .args(["--model", &front_matter.model])
            .args(["--effort", &front_matter.effort])
            .args(["--output-format", "stream-json", "--verbose"])
            .args(["--json-schema", &agent.contract.output.to_string()])
            .arg("--add-dir")
            .arg(&staged)
            .args(["--allowedTools", &allowed.join(",")])
            .arg("--strict-mcp-config")
            .args([
                "--settings",
                r#"{"outputStyle":"default","disableAllHooks":true}"#,
            ])
            .current_dir(directory)
            .env(clip::REPLIES_VARIABLE, directory);
        Ok((command, output, uploads))
    }

    fn judge(&self, message: &Message, agent: &Agent, events: &[u8]) -> Delivery {
        let events = Events::read(events);
        let result = events.result(&agent.contract);
        if events.is_chrome_missing {
            let may_have_sent = events.has_used_chrome || message.mode == Mode::Collect;
            return Delivery::failed(
                match may_have_sent {
                    true => EffectOutcome::Unknown,
                    false => EffectOutcome::NotDone,
                },
                blocked_transport("Claude in Chrome is not connected"),
            );
        }
        let Some(result) = result else {
            return unknown();
        };
        let is_collect = message.mode == Mode::Collect;
        let allowed: &[Option<u8>] = match (result.status.as_str(), is_collect) {
            ("DONE" | "REPLY_TIMEOUT" | "COPY_FAILED" | "MODEL_CHANGED", false) => &[Some(1)],
            ("DONE" | "REPLY_TIMEOUT" | "COPY_FAILED" | "MODEL_CHANGED", true) => {
                &[Some(0), Some(1)]
            }
            ("PROJECT_MISMATCH", false) => &[Some(0)],
            ("PROJECT_MISMATCH", true) => &[Some(0), Some(1)],
            ("LOGIN_REQUIRED" | "HUMAN_CHECK" | "LIMIT_NOTICE", _) => &[Some(0), Some(1)],
            (
                "COMPOSER_NOT_EMPTY" | "UI_CHANGED" | "MODEL_NOT_FOUND" | "EFFORT_NOT_FOUND"
                | "UPLOAD_FAILED" | "STATE_CHANGED",
                false,
            ) => &[Some(0)],
            _ => &[],
        };
        if !allowed.contains(&result.sent) {
            return unknown();
        }
        let sent = match result.sent {
            _ if is_collect => EffectOutcome::Unknown,
            Some(1) => EffectOutcome::Done,
            _ => EffectOutcome::NotDone,
        };

        let problem = match result.status.as_str() {
            "DONE" | "REPLY_TIMEOUT" | "COPY_FAILED" => None,
            "MODEL_CHANGED" => Some(Error::document(
                "MODEL_NOT_VERIFIED",
                "the selected model or effort changed after the message was sent",
            )),
            "PROJECT_MISMATCH" => Some(project_mismatch()),
            "LOGIN_REQUIRED" | "HUMAN_CHECK" | "LIMIT_NOTICE" | "UI_CHANGED" => {
                Some(blocked_transport(&describe(&result, agent)))
            }
            "COMPOSER_NOT_EMPTY" => Some(stopped("COMPOSER_NOT_EMPTY", &result, agent)),
            "MODEL_NOT_FOUND" => Some(stopped("MODEL_NOT_FOUND", &result, agent)),
            "EFFORT_NOT_FOUND" => Some(stopped("EFFORT_NOT_FOUND", &result, agent)),
            "UPLOAD_FAILED" => Some(stopped("UPLOAD_FAILED", &result, agent)),
            "STATE_CHANGED" => Some(stopped("STATE_CHANGED", &result, agent)),
            _ => return unknown(),
        };
        let chat = self.observed_chat(message, &result);
        let has_passed_identity = matches!(
            result.status.as_str(),
            "DONE" | "REPLY_TIMEOUT" | "COPY_FAILED" | "MODEL_CHANGED"
        );
        let problem = match &chat {
            None if has_passed_identity => Some(project_mismatch()),
            _ => problem,
        };
        Delivery {
            sent,
            chat,
            labels: labels(&result, agent),
            reply: None,
            problem,
            running_process: None,
        }
    }

    fn observed_chat(&self, message: &Message, result: &BrowserResult) -> Option<Chat> {
        let pattern = |pattern| Regex::new(pattern).expect("the pattern is valid");
        let url = result.chat_url.as_deref()?;
        let observed = pattern(CHAT_URL).captures(url)?;
        let project = pattern(PROJECT_ID).captures(&self.project_url)?;
        let account = result.account_label.as_deref()?;
        let is_expected = observed[1] == project[1]
            && result.project_name.as_deref() == Some(self.project_name.as_str())
            && !account.trim().is_empty()
            && message.chat.is_none_or(|chat| {
                let known = pattern(CHAT_URL).captures(&chat.url);
                let is_account = chat
                    .account_label
                    .as_deref()
                    .is_none_or(|known| known == account);
                is_account && known.is_some_and(|known| known[2] == observed[2])
            });
        is_expected.then(|| Chat {
            url: url.to_owned(),
            project_name: self.project_name.clone(),
            account_label: Some(account.to_owned()),
        })
    }
}

impl Agent {
    fn embedded() -> Self {
        let parts = AGENT
            .strip_prefix("---\n")
            .and_then(|text| text.split_once("\n---\n"));
        let (front_matter, prompt) = parts.expect("the agent file has front matter");
        let block = prompt
            .split_once("```json\n")
            .and_then(|(_, text)| text.split_once("\n```"));
        let (contract, _) = block.expect("the agent file has a JSON block");
        Self {
            front_matter: yaml_serde::from_str(front_matter).expect("the front matter is valid"),
            prompt,
            contract: serde_json::from_str(contract).expect("the JSON block is valid"),
        }
    }
}

struct Events {
    results: Vec<Value>,
    is_chrome_missing: bool,
    has_used_chrome: bool,
}

impl Events {
    fn read(events: &[u8]) -> Self {
        let mut chrome_calls = HashSet::new();
        let mut rejected = HashSet::new();
        let mut results = Vec::new();
        let mut has_no_server = false;
        let mut was_refused = false;
        let mut has_used_chrome = false;
        let text = String::from_utf8_lossy(events);
        let lines = text.lines().map(serde_json::from_str::<Value>);
        for event in lines.filter_map(Result::ok) {
            if event["type"] == "system"
                && event["subtype"] == "init"
                && let Some(servers) = event["mcp_servers"].as_array()
            {
                has_no_server = !servers.iter().any(|server| {
                    server["name"] == CHROME_SERVER
                        && !CHROME_DOWN.iter().any(|status| server["status"] == *status)
                });
            }
            let blocks = event["message"]["content"].as_array();
            for block in blocks.into_iter().flatten() {
                if block["type"] == "tool_use" {
                    let name = block["name"].as_str().unwrap_or_default();
                    let id = block["id"].as_str().unwrap_or_default().to_owned();
                    if name == RESULT_TOOL {
                        results.push((id, block["input"].clone()));
                    } else if name.starts_with(CHROME_TOOLS) {
                        chrome_calls.insert(id);
                    }
                } else if block["type"] == "tool_result" {
                    let id = block["tool_use_id"].as_str().unwrap_or_default();
                    let is_error = block["is_error"] == true;
                    if is_error {
                        rejected.insert(id.to_owned());
                    }
                    if chrome_calls.contains(id) {
                        let is_refused = first_text(&block["content"]).starts_with(CHROME_MISSING);
                        was_refused |= is_refused;
                        has_used_chrome |= !is_refused;
                    }
                }
            }
        }
        let accepted = results.into_iter().filter(|(id, _)| !rejected.contains(id));
        Self {
            results: accepted.map(|(_, input)| input).collect(),
            is_chrome_missing: has_no_server || was_refused,
            has_used_chrome,
        }
    }

    fn result(&self, contract: &Contract) -> Option<BrowserResult> {
        let required = contract.output["required"].as_array()?;
        let statuses = contract.output["properties"]["status"]["enum"].as_array()?;
        self.results.iter().find_map(|result| {
            let has_every_field = required
                .iter()
                .all(|name| name.as_str().is_some_and(|name| result.get(name).is_some()));
            if !has_every_field || !statuses.contains(&result["status"]) {
                return None;
            }
            serde_json::from_value(result.clone()).ok()
        })
    }
}

fn first_text(content: &Value) -> &str {
    content
        .as_str()
        .or_else(|| content[0]["text"].as_str())
        .unwrap_or_default()
        .trim_start()
}

fn labels(result: &BrowserResult, agent: &Agent) -> Labels {
    let required = |name: &str| agent.contract.input[name].as_str().unwrap_or_default();
    let composer =
        |label: &Option<String>| Label::compare(label.clone(), required("composer_label"));
    Labels {
        model: Label::compare(result.model_label.clone(), required("model_label")),
        before_send: composer(&result.label_before_send),
        after_send: composer(&result.label_after_send),
        after_reply: composer(&result.label_after_reply),
    }
}

fn describe(result: &BrowserResult, agent: &Agent) -> String {
    let mut text = result.status.clone();
    let steps = &agent.contract.steps;
    if let Some(step) = &result.failed_step
        && steps.iter().any(|known| known.id == *step)
    {
        text.push_str(&format!(" at step {step}"));
    }
    let has_menu = matches!(
        result.status.as_str(),
        "UI_CHANGED" | "MODEL_NOT_FOUND" | "EFFORT_NOT_FOUND"
    );
    let is_label = |option: &&String| {
        option.chars().count() <= LONGEST_LABEL && !option.contains(char::is_control)
    };
    let options = result.visible_options.iter().filter(is_label);
    let options: Vec<_> = options.take(MOST_LABELS).map(String::as_str).collect();
    if has_menu && !options.is_empty() {
        text.push_str(&format!("; visible: {}", options.join(" | ")));
    }
    text
}

fn start(mut command: Command, output: &File) -> Result<Child, Error> {
    let failed = || blocked_transport("the claude program did not start");
    command
        .stdin(Stdio::null())
        .stdout(output.try_clone().map_err(|_| failed())?)
        .stderr(Stdio::null());
    let error = match command.spawn() {
        Ok(child) => return Ok(child),
        Err(error) => error,
    };
    let program: Option<OsString> = env::var_os("CLAUDE_CODE_EXECPATH");
    let Some(program) = program.filter(|_| error.kind() == ErrorKind::NotFound) else {
        return Err(failed());
    };
    let mut fallback = Command::new(program);
    fallback
        .args(command.get_args())
        .stdin(Stdio::null())
        .stdout(output.try_clone().map_err(|_| failed())?)
        .stderr(Stdio::null());
    if let Some(directory) = command.get_current_dir() {
        fallback
            .current_dir(directory)
            .env(clip::REPLIES_VARIABLE, directory);
    }
    fallback.spawn().map_err(|_| failed())
}

fn wait(mut child: Child, mut output: File, time_limit: Duration) -> Finished {
    let process = child.id();
    let (sender, exit) = mpsc::channel();
    thread::spawn(move || {
        let _ = child.wait();
        let _ = sender.send(());
    });
    if exit.recv_timeout(time_limit).is_ok() {
        let mut events = Vec::new();
        let read = output
            .rewind()
            .and_then(|()| output.read_to_end(&mut events));
        return match read {
            Ok(_) => Finished::Exited(events),
            Err(_) => Finished::Stopped,
        };
    }
    let _ = Command::new("/bin/kill")
        .args(["-KILL", &process.to_string()])
        .stderr(Stdio::null())
        .status();
    match exit.recv_timeout(TIME_TO_EXIT) {
        Ok(()) => Finished::Stopped,
        Err(_) => Finished::Running(process),
    }
}

fn quoted(path: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "/._-+".contains(c);
    match path.chars().all(is_plain) {
        true => path.to_owned(),
        false => format!("'{}'", path.replace('\'', r"'\''")),
    }
}

pub fn is_project_chat(project_url: &str, url: &str) -> bool {
    let pattern = |pattern| Regex::new(pattern).expect("the pattern is valid");
    let chat = pattern(CHAT_URL).captures(url);
    let project = pattern(PROJECT_ID).captures(project_url);
    chat.zip(project)
        .is_some_and(|(chat, project)| chat[1] == project[1])
}

fn unknown() -> Delivery {
    Delivery::failed(
        EffectOutcome::Unknown,
        Error::source(
            "SEND_UNKNOWN",
            "the browser session gave no readable or consistent result",
        ),
    )
}

fn blocked_transport(message: &str) -> Error {
    Error::source("BLOCKED_TRANSPORT", message)
}

fn project_mismatch() -> Error {
    Error::source(
        "PROJECT_MISMATCH",
        "the project, chat or account on the page is not the recorded one or cannot be read",
    )
}

fn stopped(code: &'static str, result: &BrowserResult, agent: &Agent) -> Error {
    Error::source(code, describe(result, agent))
}
