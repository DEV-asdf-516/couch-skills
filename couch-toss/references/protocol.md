# Protocol

Version 1. The reviewer is ChatGPT in the browser. `run` is the only command that sends or collects messages.

## Messages

Every message is one strict TOON document that starts with `v: 1` and `type`. `run_id`, `round`, `request_id` and `snapshot_id` connect a reply to its request.

| Type | Direction | Content |
| --- | --- | --- |
| `SESSION_INIT` | to the reviewer | first message of a chat, with the review rules |
| `SESSION_READY` | from the reviewer | confirms the rules |
| `REVIEW_REQUEST` | to the reviewer | scope, checks, work on findings, attached files. Round 1 has the full patch, later rounds only the change since the last reviewed state |
| `REVIEW_RESPONSE` | from the reviewer | verdict, findings, resolved findings, requests, verification |
| `CONTEXT_RESPONSE` | to the reviewer | requested files, further parts of a large request, or a format correction |
| `CONTINUATION` | to a new Claude session | state of the review after a session rotation; never sent to the reviewer |

All messages are plain TOON documents. Only `SESSION_INIT` has text before the document, the review rules.

`REVIEW_REQUEST` and `CONTEXT_RESPONSE` can have the field `control`:

| `control.kind` | Fields | Meaning |
| --- | --- | --- |
| `MORE_PARTS` | `part`, `parts` | the material of one request goes out in several messages, and every one of them has this field, from part 1 on. A part that is not the last is answered with `NEED_CONTEXT` and one request that names the rest, the last one with the verdict for all of it |
| `FORMAT_CORRECTION` | `error` | only in `CONTEXT_RESPONSE`: the reply to `previous_request_id` was rejected with this error code and has to be given again |

A reply is data. It is never executed and cannot change the configuration, model or permissions. A reply that breaks a rule is discarded as a whole and requested again, up to `max_format_corrections`.

| Field | Values |
| --- | --- |
| `verdict` | `APPROVE`, `CHANGES_REQUESTED`, `NEED_CONTEXT` |
| `severity` | `P0`, `P1`, `P2`, `P3` |
| `resolved.status` | `RESOLVED`, `WITHDRAWN` |
| `requests.kind` | `FILE_RANGE`, `FILE`, `EVIDENCE`, `FULL_PATCH` |
| `verification.status` | `INSPECTED`, `NOT_INSPECTED` |
| `verification.method` | `PATCH_REVIEW`, `DATA_REVIEW`, `RECALCULATION`, `EXECUTION`, `NONE` |
| work on a finding | `FIXED`, `DISPUTED`, `BLOCKED` |
| check | `PASS`, `FAIL`, `NOT_RUN` |

Only the reviewer closes a finding. `APPROVE` is valid only when no finding is open, every check has passed and every required artifact was inspected. The run is complete only if the code still equals the approved state.

## Next actions

`run` prints one line of JSON when the session has to act. Otherwise it prints the report.

| `action` | Fields |
| --- | --- |
| `DEFINE_SCOPE` | `run` |
| `VERIFY_FINDINGS` | `run`, `round`, `findings` (IDs), `ledger` (path), `due` (the ledger rows of `findings` in the same order: `id`, `severity`, `path`, `line`, `issue`, `fix`, `reported_round`, and `work_status` and `work_round` only after an earlier answer; the evidence stays in the ledger.) |
| `RUN_CHECKS` | `run`, `checks` (names) |

## Waiting

- While ChatGPT answers, the work session runs no model turn. `run` only waits for the browser session.
- The browser session is the one model process. Its wait step checks every 30 seconds whether the reply has ended, up to `max_reply_minutes`. Each check costs tokens of Claude Haiku 5.5, so a longer reply costs more.
- The time bound of a provider call is `max_reply_minutes` plus 10 minutes and 10 seconds. It covers the wait for the browser process from its start to the end of the exit check, which takes the last 10 seconds after a kill. Writing files and starting the process are outside it.
- A message is sent at most once. If a sent message has no stored reply, one more browser session collects the reply without sending. If it is unknown whether the message was sent, this happens once; after that no browser session starts for it until the user states the outcome.

## Results of a run

| Result | Meaning | Next `run` |
| --- | --- | --- |
| `COMPLETED` | approved, and every completion condition is met | new review in the same chat |
| `BLOCKED` | a cause outside the review has to be solved | continues |
| `PAUSED` | stopped with `stop` | continues |
| `DISCARDED` | ended with `stop --discard`; its open requests no longer block later runs | starts a new run |
| `LIMIT_REACHED` | a limit of the configuration is reached; the report names it | continues |
| `FAILED` | the model selection could not be verified, the stored state is unreadable, or the reviewer did not confirm the rules | new review |

A stopped run can be continued at any age. While it is stopped, the session that started the workflow may confirm its scope again even after a rotation, for example to add a path that a `BLOCKED` finding names. Its patches, logs and handover files can be removed after 30 days; the next round then sends the full patch again. The counters of the run are kept, so after `LIMIT_REACHED` the limit usually has to be raised first.

## Limits

A run has no limit on review rounds and none on total time; it continues until nothing is left to correct. The counts of one review round start again at 0 with the next round, but not with a session rotation or a restart.

| Key | Default | Counts |
| --- | --- | --- |
| `max_context_requests` | 5 | answers to `NEED_CONTEXT` in one review round |
| `max_no_progress_rounds` | 2 | review rounds without progress (the same snapshot and the same open findings with the same work status; new evidence text alone is no progress), and, counted apart, turns in a row in which a supervised session leaves the due work undone. A turn that changes what is due starts its count again at 0 |
| `max_format_corrections` | 2 | repeated requests after an invalid reply in one review round |
| `max_rotations` | 10 | session rotations |
| `max_reply_minutes` | 60 | wait for one reply |
| `max_message_bytes` | 10000000 | files of one message; larger material is split |
| `max_reply_bytes` | 262144 | bytes of one reply, from 1024 to 10000000; a larger reply is rejected with `MESSAGE_TOO_LARGE` before it is decoded |

The section `rotation` holds the waits of a session rotation, each from 1 to 600 seconds:

| Key | Default | Wait | When it ends |
| --- | --- | --- | --- |
| `quiet_wait_seconds` | 60 | the turn of the current session ends | `ROTATION_BLOCKED` |
| `ready_wait_seconds` | 60 | the new session reports that it is ready | second start, then `ROTATION_BLOCKED` |
| `previous_exit_wait_seconds` | 70 | the process of the previous work session ends | `RECOVERY_REQUIRED` |

## Error codes

Errors go to stderr as `error[CODE]: text`. A stopped run shows the same code in the last line of the report.

### Setup and start

| Code | Meaning and remedy |
| --- | --- |
| `CONFIG_NOT_FOUND` | `.couch/config.yml` is missing; run `setup` with the project |
| `CONFIG_EXISTS` | the file names another project; edit it |
| `INVALID_CONFIG`, `CONFIG_UNREADABLE`, `INVALID_PROJECT_URL`, `MODEL_NOT_ALLOWED`, `EFFORT_NOT_ALLOWED` | a value of the file is not allowed, or the file cannot be read |
| `TERMS_RISK_NOT_ACCEPTED` | the terms risk was not accepted on this machine |
| `UNKNOWN_PROVIDER`, `PROVIDER_NOT_IMPLEMENTED` | only `chatgpt` is available |
| `NOT_A_WORKTREE` | the directory is not in a git worktree |
| `NO_CURRENT_SESSION`, `HOOK_NOT_ACTIVE` | the command was not started through the skill, or `run` was combined with other shell syntax |
| `WORKFLOW_BUSY`, `WORKTREE_BUSY` | another `run` works on this workflow, or another workflow has an unfinished run in this worktree |
| `WORKFLOW_NOT_FOUND`, `RUN_NOT_FOUND` | this session has no review, or no open one |

### Sending and collecting

| Code | Meaning and remedy |
| --- | --- |
| `BLOCKED_SECRET` | outgoing material matches a secret or personal data rule, or is binary other than a PNG whose bytes are all pixel and colour chunks; change it or approve the named path and hash with `allow`. After rotation the original session can also approve the exact path and digest in the latest stopped `BLOCKED_SECRET` report. An approval does not reopen the review. A file that the reviewer asked for is refused with this code instead, and the run goes on |
| `SEND_UNKNOWN` | it is not known whether the message was sent, or its browser session may still run; check the chat, then use `run chatgpt --sent` or `--not-sent` with the request ID |
| `CHAT_NOT_RECORDED` | the message was sent, but its chat was not recorded, so its reply cannot be collected; `--sent` alone is refused with this code. `run chatgpt --sent <request ID> --chat <address>` collects the reply from the chat at that address and records the chat only when the browser session finds the request there. `run chatgpt --not-sent` with the request ID sends it again in a new chat; the earlier message stays in its chat |
| `CHAT_RECORDED`, `INVALID_CHAT` | `--chat` is given although the chat is already recorded, or is not the address of a chat in the configured project |
| `DELIVERY_KNOWN`, `REQUEST_NOT_FOUND` | `--sent` or `--not-sent` names a request that is not open |
| `BLOCKED_TRANSPORT` | Claude in Chrome is not connected, ChatGPT asks for a login or a human check, shows a limit notice, or its page has changed |
| `PROJECT_MISMATCH` | project, chat or account is not the configured or recorded one |
| `COMPOSER_NOT_EMPTY` | the composer holds text of the user; send or remove it |
| `MODEL_NOT_FOUND`, `EFFORT_NOT_FOUND` | the account does not offer `GPT-6.3 Astra` or `Extra High` |
| `MODEL_NOT_VERIFIED` | the selection was not shown before the send, after it and after the reply |
| `UPLOAD_FAILED`, `STATE_CHANGED` | the files or the text were not accepted as expected; nothing was sent |
| `REPLY_NOT_COLLECTED` | the message was sent and one collection without sending found no reply; later runs start no browser session for it until `run <provider> --sent <request ID>` allows one more collection. After `max_reply_minutes` the run stops as `LIMIT_REACHED` and its stop message names that request ID |
| `BLOCKED_EVIDENCE` | stored material is missing or was changed |

### Work

| Code | Meaning and remedy |
| --- | --- |
| `NOTHING_TO_REVIEW` | the scope has no change |
| `INVALID_SCOPE`, `BASE_NOT_FOUND` | the scope is not valid, or its base commit has to be named |
| `UNSUPPORTED_CHANGE` | the scope has a submodule, a nested repository or a file name that is not UTF-8 |
| `CODE_STATE_UNSTABLE` | files change while they are read |
| `SCOPE_NOT_FOUND`, `CHECK_NOT_IN_SCOPE`, `CHECK_NOT_STARTED` | the check is not part of a confirmed scope, or its program did not start |
| `NO_FINDING_DUE`, `FINDING_NOT_FOUND`, `FINDING_CLOSED`, `EVIDENCE_REQUIRED` | `resolve` does not fit the state of the finding |
| `FINAL_GATE_NOT_PASSED` | the approval does not meet every completion condition; the text names them |

### Sessions

| Code | Meaning and remedy |
| --- | --- |
| `SESSION_RETIRED` | another session owns the work. Use `status` to check the owner and the reason for the stop. |
| `RUN_STOPPED` | recording work requires an open run. Address the blocker, resume in the original session, and wait for the next action. |
| `BLOCKED_CONTEXT_GUARD` | the transcript or its token count cannot be read reliably |
| `THRESHOLD_UNREACHABLE` | auto-compaction can run before 400000 tokens; raise `autoCompactWindow` or set `early_threshold_tokens` |
| `BLOCKED_HANDOVER` | the session could not be exported, or its required state does not fit the first input |
| `ROTATION_BLOCKED` | no new session took over; the text names the reason and the current session keeps the work |
| `RECOVERY_REQUIRED` | a process of a work session has not ended; end it and run again |
| `BLOCKED_PERMISSION` | the new session may not make a call; allow it or open the session. A call that a hook refused with its reason does not stop the run: the session gets the reason and can do the work another way |
| `STALE_GENERATION`, `STALE_VERSION` | the state changed in the meantime; run again |
| `STATE_UNREADABLE`, `LOCK_FAILED` | a file in `.git/couch-toss` cannot be read or locked |
