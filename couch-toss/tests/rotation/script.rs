use super::*;

fn emit(event: &Value) {
    let mut stdout = std::io::stdout();
    writeln!(stdout, "\n{event}").unwrap();
    stdout.flush().unwrap();
}

pub(super) fn append(path: &Path, value: &Value) {
    let file = OpenOptions::new().create(true).append(true).open(path);
    writeln!(file.unwrap(), "{value}").unwrap();
}

pub(super) fn lines(path: &Path) -> Vec<Value> {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

pub(super) fn text(value: &Value) -> String {
    value.as_str().unwrap().to_owned()
}

pub(super) fn request_rotation(workflow: &Workflow) {
    let owner = workflow.owner().unwrap();
    let request = RotationRequest {
        run_id: workflow.latest_run().unwrap().unwrap().value.run_id,
        reason: RotationReason::ContextLimit,
        source_session: owner.active_session,
        tokens: Some(FULL),
        overshoot_tokens: Some(1),
        requested_at: 1,
    };
    let current = workflow.read::<Value>(ROTATION_FILE).unwrap();
    let version = current.map_or(0, |current| current.version);
    workflow
        .write(ROTATION_FILE, owner.generation, version, Some(request))
        .unwrap();
}

impl Script {
    fn next(&self, queue: &str) -> Option<Value> {
        let path = self.directory.join(queue);
        let mut steps = lines(&path);
        if steps.is_empty() {
            return None;
        }
        let step = steps.remove(0);
        let rest: String = steps.iter().map(|step| format!("{step}\n")).collect();
        fs::write(path, rest).unwrap();
        Some(step)
    }

    fn value(&self, name: &str) -> Option<&str> {
        let position = self.arguments.iter().position(|one| one == name)?;
        Some(&self.arguments[position + 1])
    }

    fn workflow(&self) -> Workflow {
        let store = Store::open(&self.directory.join("repository")).unwrap();
        store.find("a").unwrap().unwrap()
    }

    pub(super) fn review(&self) {
        let input: Value = serde_json::from_str(self.value("-p").unwrap()).unwrap();
        let save = text(&input["save_command"]);
        let request_id = save.rsplit(' ').next().unwrap();
        let is_send = input["start_at"] == "check_composer";
        let document = self.directory.join("document");
        if is_send {
            let request = fs::read_to_string(text(&input["files"][0])).unwrap();
            let request = request
                .rsplit_once("Document:\n")
                .map_or(&*request, |one| one.1);
            fs::write(&document, request).unwrap();
        }
        let document = Document::decode(&fs::read_to_string(document).unwrap()).unwrap();
        let is_init = matches!(document, Document::SessionInit(_));
        let step = match is_init {
            true => json!({}),
            false => self.next("reviews").unwrap(),
        };
        let is_blocked = step["blocked"] == true;
        append(
            &self.directory.join("browser"),
            &json!({"request": request_id, "is_send": is_send && !is_blocked, "chat": input["chat_url"]}),
        );
        if step["rotate"] == true {
            request_rotation(&self.workflow());
        }
        if step["unknown"] == true {
            set_unknown_send(&self.workflow(), None);
        }
        let is_late = step["late"] == true;
        if !is_late && !is_blocked {
            fs::write(
                format!("{request_id}-reply.txt"),
                self.reply(&document, &step, is_send),
            )
            .unwrap();
        } else if is_send && !is_blocked {
            self.artifacts(&document);
        }
        let label = "6.3 Astra Extra High";
        let result = json!({
            "status": match (is_blocked, is_late) {
                (true, _) => "LOGIN_REQUIRED",
                (_, true) => "REPLY_TIMEOUT",
                _ => "DONE",
            },
            "failed_step": null,
            "sent": u8::from(!is_blocked),
            "project_name": "Reviews",
            "account_label": "Test Pro",
            "chat_url": CHAT,
            "model_label": "GPT-6.3 Astra",
            "label_before_send": label,
            "label_after_send": label,
            "label_after_reply": label,
            "visible_options": [],
        });
        emit(&json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": "t", "name": "StructuredOutput", "input": result}]}}));
    }

    fn artifacts(&self, document: &Document) -> BTreeSet<String> {
        let path = self.directory.join("artifacts");
        let artifacts = match document {
            Document::ReviewRequest(request) => &request.artifacts[..],
            Document::ContextResponse(response) => &response.artifacts,
            _ => &[],
        };
        for artifact in artifacts {
            append(&path, &json!(artifact.id));
        }
        lines(&path).iter().map(text).collect()
    }

    fn reply(&self, document: &Document, step: &Value, is_send: bool) -> String {
        let fields = json!(document);
        let (run_id, request_id) = (text(&fields["run_id"]), text(&fields["request_id"]));
        let round = fields["round"].as_u64().unwrap() as u32;
        let snapshot_id = text(&fields["snapshot_id"]);
        if matches!(document, Document::SessionInit(_)) {
            let ready = SessionReady {
                run_id,
                round,
                request_id,
                snapshot_id,
            };
            return Document::SessionReady(ready).encode().unwrap();
        }
        let artifacts = match is_send {
            true => self.artifacts(document),
            false => lines(&self.directory.join("artifacts"))
                .iter()
                .map(text)
                .collect(),
        };
        let ids = |name: &str| -> Vec<String> {
            let ids = step[name].as_array();
            ids.into_iter().flatten().map(text).collect()
        };
        let findings = ids("findings").into_iter().map(|id| Finding {
            severity: Severity::P1,
            path: "code.txt".to_owned(),
            line: 1,
            issue: format!("결함 {id}"),
            fix: "수정".to_owned(),
            id,
        });
        let resolved = ids("resolved").into_iter().map(|id| Resolved {
            id,
            status: ResolvedStatus::Resolved,
        });
        let requests = ids("asks").into_iter().map(|id| ContextRequest {
            id,
            kind: ContextKind::File,
            target: "code.txt".to_owned(),
            reason: "확인".to_owned(),
        });
        let verification = artifacts.into_iter().map(|artifact_id| Verification {
            artifact_id,
            status: VerificationStatus::Inspected,
            method: VerificationMethod::PatchReview,
        });
        let (findings, requests): (Vec<_>, Vec<_>) = (findings.collect(), requests.collect());
        let verdict = match (findings.is_empty(), requests.is_empty()) {
            (_, false) => Verdict::NeedContext,
            (false, _) => Verdict::ChangesRequested,
            _ => Verdict::Approve,
        };
        let response = ReviewResponse {
            run_id,
            round,
            request_id,
            snapshot_id,
            verdict,
            findings,
            resolved: resolved.collect(),
            requests,
            verification: verification.collect(),
        };
        Document::ReviewResponse(response).encode().unwrap()
    }

    fn kill_supervisor(&self) {
        let supervisor = parent_id().to_string();
        Command::new("/bin/kill")
            .args(["-9", &supervisor])
            .status()
            .unwrap();
    }

    fn hook(&self, session: &str, event: &str, changes: Value) -> Value {
        let mut input = json!({
            "session_id": session,
            "transcript_path": self.transcript(session),
            "cwd": self.directory.join("repository"),
            "hook_event_name": event,
            "permission_mode": self.value("--permission-mode"),
            "tool_use_id": "toolu_work",
        });
        let fields = changes.as_object().unwrap().clone();
        input.as_object_mut().unwrap().extend(fields);
        let settings = fs::read_to_string(self.value("--settings").unwrap()).unwrap();
        let settings: Value = serde_json::from_str(&settings).unwrap();
        let command = text(&settings["hooks"][event][0]["hooks"][0]["command"]);
        let path = self
            .directory
            .join(format!("hook-{event}-{}", std::process::id()));
        fs::write(&path, input.to_string()).unwrap();
        let output = Command::new("/bin/sh")
            .args(["-c", &command])
            .stdin(File::open(path).unwrap())
            .stderr(Stdio::null())
            .output()
            .unwrap();
        if event == "SessionStart" {
            let answer = String::from_utf8(output.stdout).unwrap();
            append(&self.directory.join("start-answers"), &json!(answer));
            return Value::Null;
        }
        serde_json::from_slice(&output.stdout).unwrap_or_default()
    }

    fn transcript(&self, session: &str) -> PathBuf {
        match session {
            "a" => self.directory.join("transcript.jsonl"),
            _ => self.directory.join(format!("{session}.jsonl")),
        }
    }

    fn is_denied(&self, session: &str, tool: &str, input: Value) -> bool {
        let changes = json!({"tool_name": tool, "tool_input": input});
        let decision = self.hook(session, "PreToolUse", changes);
        decision["hookSpecificOutput"]["permissionDecision"] == "deny"
    }

    pub(super) fn work(&self) {
        let resumed = self.value("--resume");
        let session = resumed.or(self.value("--session-id")).unwrap();
        let transcript = self.transcript(session);
        assert_eq!(resumed.is_some(), transcript.exists());
        let workflow = self.workflow();
        let is_owner = workflow.owner().unwrap().active_session == session;
        let start = match is_owner {
            true => json!({}),
            false => self.next("starts").unwrap_or_default(),
        };
        append(
            &self.directory.join("starts-seen"),
            &json!({"session": session, "is_owner": is_owner}),
        );
        match start["problem"].as_str() {
            Some("exit") => return,
            Some("silent") => sleep(Duration::from_secs(300)),
            Some("leftover") => {
                Command::new("/bin/sleep").arg("30").status().unwrap();
            }
            Some("damage") => {
                let rotation = workflow.rotations().unwrap().pop().unwrap();
                let file = workflow
                    .directory()
                    .join(rotation.file("continuation.toon"));
                append(&file, &json!("damaged"));
            }
            Some("edit") => {
                let file = self.directory.join("repository/code.txt");
                append(&file, &json!("edited by the user"));
            }
            Some("kill before transfer") => self.kill_supervisor(),
            _ => {}
        }
        if !is_owner {
            assert!(self.is_denied(session, "Edit", json!({})));
        }
        let source = match resumed {
            Some(_) => "resume",
            None => "startup",
        };
        self.hook(session, "SessionStart", json!({"source": source}));
        if workflow.owner().unwrap().active_session != session {
            return append(&self.directory.join("stray-turns"), &json!(session));
        }
        if start["problem"] == "kill after transfer" {
            return self.kill_supervisor();
        }
        self.turn(session, &transcript);
    }

    fn turn(&self, session: &str, transcript: &Path) {
        let prompt = std::io::read_to_string(std::io::stdin()).unwrap();
        assert!(self.arguments.iter().all(|one| !one.contains("Action: ")));
        let attachment = prompt
            .strip_prefix("@\"")
            .and_then(|rest| rest.split_once("\"\n"))
            .map(|(path, _)| fs::read_to_string(path).unwrap());
        let workflow = self.workflow();
        let owner = workflow.owner().unwrap();
        assert_eq!(owner.active_session, session);
        assert!(self.is_denied("a", "Edit", json!({})));
        let parent = match lines(transcript).len() {
            0 => Value::Null,
            count => json!(format!("w{count}")),
        };
        let id = format!("w{}", lines(transcript).len() + 1);
        append(
            transcript,
            &json!({
                "type": "user", "uuid": id, "parentUuid": parent, "sessionId": session,
                "timestamp": "2026-01-05T09:00:00.000Z", "version": "2.1.340", "cwd": "/work/demo",
                "isSidechain": false, "turnOrigin": "sdk",
                "message": {"role": "user", "content": prompt},
            }),
        );
        let action = prompt
            .lines()
            .find_map(|line| line.strip_prefix("Action: "));
        let action: Value = serde_json::from_str(action.unwrap()).unwrap();
        append(
            &self.directory.join("turns"),
            &json!({
                "session": session,
                "generation": owner.generation,
                "action": action,
                "attachment": attachment,
                "prompt": prompt,
                "arguments": self.arguments,
            }),
        );
        let step = self.next("work").unwrap_or_default();
        self.reply_with(1_000);
        if step["kill"] == true {
            return self.kill_supervisor();
        }
        let mut denials = Vec::new();
        if let Some(refusal) = step["refused"].as_str() {
            let input = json!({"command": DENIED});
            denials
                .push(json!({"tool_name": "Bash", "tool_use_id": "toolu_3", "tool_input": input}));
            emit(&json!({"type": "user", "message": {"content": [{
                "type": "tool_result", "tool_use_id": "toolu_3", "is_error": true, "content": refusal,
            }]}}));
        }
        if step["deny"] == true {
            let input = json!({"command": DENIED});
            denials
                .push(json!({"tool_name": "Bash", "tool_use_id": "toolu_1", "tool_input": input}));
        } else if step["nothing"] != true {
            self.act(session, &action, step["most"].as_u64());
        }
        if step["late_kill"] == true {
            self.kill_supervisor();
            if let Some(tokens) = step["late_tokens"].as_u64() {
                self.reply_with(tokens);
            }
        }
        if let Some(tokens) = step["tokens"].as_u64() {
            self.reply_with(tokens);
            self.wait_for_request(&workflow);
            assert!(self.is_denied(session, "Edit", json!({})));
            denials.push(json!({"tool_name": "Edit", "tool_use_id": "toolu_2", "tool_input": {}}));
            emit(&json!({"type": "user", "message": {"content": [{
                "type": "tool_result", "tool_use_id": "toolu_2", "is_error": true,
                "content": "couch-toss moves this work to a new session; wait",
            }]}}));
        }
        self.hook(session, "Stop", json!({"background_tasks": []}));
        emit(
            &json!({"type": "result", "subtype": "success", "is_error": false, "permission_denials": denials}),
        );
    }

    fn wait_for_request(&self, workflow: &Workflow) {
        for _ in 0..100 {
            if workflow.pending_rotation().unwrap().is_some() {
                return;
            }
            sleep(Duration::from_millis(100));
        }
        panic!("no rotation was requested");
    }

    fn reply_with(&self, tokens: u64) {
        emit(
            &json!({"type": "assistant", "parent_tool_use_id": null, "message": {
                "model": "claude-opus-5-5",
                "content": [],
                "usage": {
                    "input_tokens": 0,
                    "cache_creation_input_tokens": 0,
                    "cache_read_input_tokens": tokens - 1,
                    "output_tokens": 1,
                },
            }}),
        );
    }

    fn act(&self, session: &str, action: &Value, most: Option<u64>) {
        let run = text(&action["run"]);
        let most = most.unwrap_or(u64::MAX) as usize;
        let listed = |name: &str| -> Vec<String> {
            let items = action[name].as_array().into_iter().flatten();
            items.map(text).take(most).collect()
        };
        match action["action"].as_str().unwrap() {
            "DEFINE_SCOPE" => {
                let listed = self.run_couch_toss(session, &["scope", "--run", &run]);
                append(&self.directory.join("listed"), &listed);
                let checks = ["one", "two", "three"];
                let checks =
                    checks.map(|name| json!({"name": name, "command": ["/bin/echo", name]}));
                let scope = json!({
                    "goal": "검토", "criteria": ["정확성"], "paths": ["code.txt"], "checks": checks,
                });
                self.couch_toss(session, &["scope", "--confirm", "--run", &run], &scope);
            }
            "VERIFY_FINDINGS" => {
                let code = self.directory.join("repository/code.txt");
                for finding in listed("findings") {
                    append(&code, &json!(finding));
                    let arguments = ["resolve", &finding, "FIXED", "--run", &run];
                    let arguments = [&arguments[..], &["--evidence", "code.txt"]].concat();
                    self.couch_toss(session, &arguments, &Value::Null);
                }
            }
            "RUN_CHECKS" => {
                for check in listed("checks") {
                    self.couch_toss(session, &["check", &check, "--run", &run], &Value::Null);
                }
            }
            other => panic!("{other}"),
        }
    }

    pub(super) fn run_couch_toss(&self, session: &str, arguments: &[&str]) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_couch-toss"))
            .args(arguments)
            .env("CLAUDE_CODE_SESSION_ID", session)
            .current_dir(self.directory.join("repository"))
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn couch_toss(&self, session: &str, arguments: &[&str], input: &Value) {
        assert!(!self.is_denied(session, "Bash", json!({"command": "couch-toss scope"})));
        append(&self.directory.join("commands"), &json!(arguments[..2]));
        let path = self.directory.join("input-of-work");
        fs::write(&path, input.to_string()).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_couch-toss"))
            .args(arguments)
            .env("CLAUDE_CODE_SESSION_ID", session)
            .current_dir(self.directory.join("repository"))
            .stdin(File::open(path).unwrap())
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
    }
}
