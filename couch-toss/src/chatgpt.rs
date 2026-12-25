mod agent;
mod events;
mod process;

use std::time::Duration;

use couch_handover::model::Error;
use regex::Regex;

use crate::clip;
use crate::config::Config;
use crate::provider::{Delivery, Message, Provider};
use crate::store::EffectOutcome;

use agent::Agent;
use process::{Finished, start, wait};

const AGENT: &str = include_str!("../agents/chatgpt-browser.md");
const CHAT_URL: &str =
    r"\Ahttps://chatgpt\.com/g/(g-p-[0-9A-Za-z]+)[^/?#]*/c/([0-9A-Za-z-]+)/?(?:[?#].*)?\z";
const PROJECT_ID: &str = r"/g/(g-p-[0-9A-Za-z]+)";

const TIME_BESIDE_REPLY: Duration = Duration::from_secs(10 * 60);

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
