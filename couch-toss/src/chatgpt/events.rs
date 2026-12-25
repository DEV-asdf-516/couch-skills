use std::collections::HashSet;

use couch_handover::model::Error;
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;

use super::agent::{Agent, Contract};
use super::{CHAT_URL, ChatGpt, PROJECT_ID, blocked_transport, project_mismatch, unknown};
use crate::provider::{Chat, Delivery, Label, Labels, Message, Mode};
use crate::store::EffectOutcome;

const CHROME_SERVER: &str = "claude-in-chrome";
const CHROME_TOOLS: &str = "mcp__claude-in-chrome__";
const CHROME_MISSING: &str = "Browser extension is not connected";
const CHROME_DOWN: &[&str] = &["failed", "disconnected", "needs-auth", "disabled"];
const RESULT_TOOL: &str = "StructuredOutput";

const LONGEST_LABEL: usize = 40;
const MOST_LABELS: usize = 10;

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

impl ChatGpt {
    pub(super) fn judge(&self, message: &Message, agent: &Agent, events: &[u8]) -> Delivery {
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

fn stopped(code: &'static str, result: &BrowserResult, agent: &Agent) -> Error {
    Error::source(code, describe(result, agent))
}
