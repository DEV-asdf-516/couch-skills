use std::fs::{File, OpenOptions, TryLockError};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use couch_handover::model::Error;
use serde_json::{Map, Value};

use super::{POLL_INTERVAL, TIME_TO_EXIT, Turn, still_running};
use crate::hook::ROTATION_NOTICE;
use crate::outbound;

const HOOK_REFUSAL: &str = "PreToolUse:";

impl Turn {
    pub fn has_exited(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }

    pub fn stop(&mut self) -> bool {
        let _ = self.child.kill();
        let started = Instant::now();
        while !self.has_exited() {
            if started.elapsed() >= TIME_TO_EXIT {
                return false;
            }
            sleep(POLL_INTERVAL);
        }
        true
    }

    pub(super) fn read_events(&mut self) -> Result<bool, Error> {
        self.output.read_to_end(&mut self.unread).map_err(|_| {
            Error::source(
                "EVENTS_UNREADABLE",
                "the events of the session could not be read",
            )
        })?;
        let Some(end) = self.unread.iter().rposition(|byte| *byte == b'\n') else {
            return Ok(false);
        };
        let known = self.events.len();
        let lines: Vec<u8> = self.unread.drain(..=end).collect();
        for line in lines.split(|byte| *byte == b'\n') {
            if let Ok(event) = serde_json::from_slice(line) {
                self.add(event);
            }
        }
        Ok(self.events.len() > known)
    }

    fn add(&mut self, mut event: Map<String, Value>) {
        match event.get("type").and_then(Value::as_str) {
            Some("assistant" | "system") => {
                if let Some(message) = event.get_mut("message").and_then(Value::as_object_mut) {
                    message.remove("content");
                }
                self.events.push(event);
            }
            Some("user") => {
                let blocks = event
                    .get("message")
                    .and_then(|one| one["content"].as_array());
                for block in blocks.into_iter().flatten() {
                    let content = block["content"].to_string();
                    let is_refused_by_hook = content.contains(ROTATION_NOTICE)
                        || content.contains(HOOK_REFUSAL) && content.contains(" hook error: ");
                    if block["type"] == "tool_result"
                        && is_refused_by_hook
                        && let Some(call) = block["tool_use_id"].as_str()
                    {
                        self.refused_by_hook.insert(call.to_owned());
                    }
                }
            }
            Some("result") => {
                let denials = event.get("permission_denials").and_then(Value::as_array);
                self.denials.extend(denials.into_iter().flatten().cloned());
            }
            _ => {}
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if self.has_exited() || self.stop() {
            let _ = self.output.set_len(0);
        }
    }
}

pub(super) fn open_events(
    path: &Path,
    session: &str,
    time_to_exit: Duration,
) -> Result<File, Error> {
    let failed = |_| {
        Error::output(
            "OUTPUT_FAILED",
            format!("{} could not be written", path.display()),
        )
    };
    let events = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
        .map_err(failed)?;
    let started = Instant::now();
    loop {
        match events.try_lock() {
            Ok(()) => break,
            Err(TryLockError::Error(error)) => return Err(failed(error)),
            Err(TryLockError::WouldBlock) if started.elapsed() >= time_to_exit => {
                return Err(still_running(session));
            }
            Err(TryLockError::WouldBlock) => sleep(POLL_INTERVAL),
        }
    }
    Ok(events)
}

pub(super) fn truncate(events: &File, path: &Path) -> Result<(), Error> {
    events.set_len(0).map_err(|_| {
        Error::output(
            "OUTPUT_FAILED",
            format!("{} could not be written", path.display()),
        )
    })
}

pub(super) fn describe(denial: &Value) -> String {
    let tool = denial["tool_name"].as_str().unwrap_or("a tool");
    let input = &denial["tool_input"];
    let target = ["command", "file_path", "notebook_path", "url"]
        .iter()
        .find_map(|name| input[*name].as_str());
    let Some(target) = target else {
        return tool.to_owned();
    };
    // A rejected command can contain a whole script or document in a heredoc.
    let first = target.lines().next().unwrap_or_default();
    let screened = outbound::screen(first);
    let preview: String = screened.chars().take(240).collect();
    let more = if target.len() > first.len() || preview.len() < screened.len() {
        " …"
    } else {
        ""
    };
    format!("{tool}: {preview}{more}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn denied_commands_leave_the_payload_out_of_the_report() {
        let denial =
            json!({"tool_name":"Bash","tool_input":{"command":"cat <<'END'\nprivate text\nEND"}});
        assert_eq!(describe(&denial), "Bash: cat <<'END' …");
        let denial = json!({"tool_name":"Bash","tool_input":{"command":"가".repeat(400)}});
        assert_eq!(describe(&denial).chars().count(), 248);
    }
}
