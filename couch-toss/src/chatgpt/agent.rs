use std::env;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::process::Command;

use couch_handover::model::Error;
use couch_handover::output::write_output;
use serde::Deserialize;
use serde_json::{Value, json};
use tempfile::TempDir;
use uuid::Uuid;

use super::{AGENT, ChatGpt};
use crate::clip;
use crate::provider::{Message, Mode};

const UPLOAD_ROOT: &str = "/tmp";
const UPLOAD_PREFIX: &str = "ct-";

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
pub(super) struct Contract {
    pub(super) input: Value,
    pub(super) steps: Vec<Step>,
    pub(super) output: Value,
}

#[derive(Debug, Deserialize)]
pub(super) struct Step {
    pub(super) id: String,
}

pub(super) struct Agent {
    front_matter: FrontMatter,
    prompt: &'static str,
    pub(super) contract: Contract,
}

impl ChatGpt {
    pub(super) fn command(
        &self,
        message: &Message,
        agent: &Agent,
    ) -> Result<(Command, File, TempDir), Error> {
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
}

impl Agent {
    pub(super) fn embedded() -> Self {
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

fn quoted(path: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "/._-+".contains(c);
    match path.chars().all(is_plain) {
        true => path.to_owned(),
        false => format!("'{}'", path.replace('\'', r"'\''")),
    }
}
