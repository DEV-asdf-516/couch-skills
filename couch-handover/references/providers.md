# Providers

This file lists the recorded formats that were observed, and how every known type is mapped or excluded. A type that is not listed fails with `UNKNOWN_RECORD`, unless `--allow-unknown` excludes it.

## Support summary

| Format | State |
| --- | --- |
| Claude Code JSONL, `version` 2.1.227 to 2.1.358 | verified with local transcripts |
| Codex rollouts `.jsonl` and `.jsonl.zst`, `cli_version` 0.139.0 to 0.174.0-alpha.17, of the CLI and App Server clients | verified with local rollouts |
| Claude Code or Codex in another version | unverified; exported with a warning when every type is known |
| Codex rollouts that hold messages only as legacy events | not supported; `UNSUPPORTED_FORMAT` |
| Antigravity JSONL in `~/.gemini/antigravity` | verified with transcripts of the VS Code extension; the App itself is unverified |
| Antigravity JSONL of the CLI and the standalone IDE | unverified; no transcript was available |
| Antigravity SQLite and `.pb` stores | not supported; `UNSUPPORTED_STORAGE` |
| Antigravity artifacts and cache files | never used in place of a transcript |

The committed fixtures are synthetic. They follow the observed shapes and hold no recorded text, ids or paths.

## Claude Code

Observed format: JSONL transcripts with `version` 2.1.227 to 2.1.358. A source is `verified` only when it records at least one version and every recorded version is inside this range. Otherwise it is `unverified` and the export warns with `UNVERIFIED_VERSION`.

### Active path

1. The path starts at the last distinct row with a `uuid`, or at the row named by `--branch`, and follows `parentUuid`. If the last row is a parent written after its children, the path starts at its sole descendant leaf. Several descendant leaves require an explicit `--branch`. A missing `parentUuid` target or a cycle fails with `BROKEN_PARENT_LINK`.
2. A `compact_boundary` row has no `parentUuid`. Its `logicalParentUuid` is followed only when it names a row earlier in the file. A transcript that begins with a compaction was observed to name a later, preserved row there. The path ends at that boundary, because the rows before the compaction are not in the source.
3. Assistant rows that share a `message.id` with a row on the path are added, then the tool results of the tool calls on the path. Added rows do not extend the path any further.
4. Rows keep file order. Every other row with a `uuid` is excluded as `inactive_branch`.
5. When the leaf of the last `last-prompt` row is in the file but not on the path, the export fails with `AMBIGUOUS_BRANCH`. `--branch` accepts a row without children, or that recorded leaf.

A row that repeats a `uuid` is counted as a duplicate when `type`, `message` and `attachment` are equal, and fails with `DUPLICATE_CONFLICT` otherwise.

### User rows

The first rule that applies decides.

| Row | Result |
| --- | --- |
| has a `tool_result` block | one `tool_result` event per block; other blocks of the row are excluded as `host_injected` |
| `isCompactSummary` | see compaction |
| `origin.kind` | by the `origin` entries below; `human` together with `isMeta` is excluded as `meta` |
| the whole text is `[Request interrupted by user]` or `[Request interrupted by user for tool use]` | `lifecycle` event |
| `turnOrigin` | by the `turn_origin` entries below; `human` or `sdk` together with `isMeta` is excluded as `meta` |
| `isMeta` | excluded: `meta` |
| text starts with `<command-name>`, `<local-command-caveat>` or `<local-command-stdout>` | excluded: `local_command` |
| `origin` or `turnOrigin` of another agent, in a subagent transcript | user `message` that starts no turn; elsewhere excluded as `peer_message` |
| first row of a subagent transcript, or a row of one that records a `brief` | user `message` that starts no turn, because it is the prompt of the calling agent |
| anything else | unknown, reported as `origin:missing` |

In a row with several blocks, a text block that is exactly one `<system-reminder>` element is excluded as `system_reminder`. A queued command is judged by its own `origin` in the same way.

Synthetic assistant rows that record an API error are ordinary assistant text blocks and are exported as messages.

### Compaction

A `compact_boundary` row gives one `compaction` event with the recorded trigger. The summary row that follows is excluded as `compaction_summary` when the rows before the compaction are in the source. Otherwise the event holds the recorded summary and the export warns with `HISTORY_MAY_BE_MISSING`. A summary row without a boundary gives the same event with a null trigger.

### Sessions

A main transcript records one `sessionId`, except when a fork copies an earlier session into its prefix. Each change of ID requires a recorded `derived-from` fork and a parent UUID in the preceding session. The new ID must be unique in the chain. Discovery uses the final session and its directory. The copied history stays on the conversation path. In a subagent transcript the session id is the `agentId`, and `native_session_id` is the recorded `sessionId`. The project directory name contains the working directory, so it is never read or exported.

### Linked sessions

Subagent files are `<session id>/subagents/agent-<agent id>.jsonl` next to the main transcript. A tool call starts a subagent when the `toolUseId` in `agent-<agent id>.meta.json` is the id of the call, or when the result of the call records the agent as `toolUseResult.agentId` and no metadata file names another start call. The transcript of a forked subagent begins with a copy of its own start call. This copy starts no further subagent.

An ancestor is a session that a `derived-from` row names with `via` `fork`, `resume` or `compact`. The links `clear`, `launch` and `subprocess` are no ancestors. Most `resume` and `compact` links were observed to name the session itself; they are ignored. The row records no fork point, so an ancestor is exported on its whole active path, also with rows that were added after the fork. A row that a later session repeats with the same `uuid` is a duplicate when `type`, `attachment` and `message` without its `usage` are equal, and only the later row is exported. Copies were observed to differ in the token counts of `usage`, which is never exported. Any other difference fails with `DUPLICATE_CONFLICT`.

With its ancestor in the document, a transcript that begins with a compaction has its earlier rows in the source, so its summary is excluded as `compaction_summary`.

### Known types

| Place | Type | Result |
| --- | --- | --- |
| record | `user` | mapped: by its origin and blocks |
| record | `assistant` | mapped: one event per block |
| record | `attachment` | mapped: by attachment type |
| record | `system` | mapped: by subtype |
| record | `api-request` | excluded: `telemetry` |
| record | `api-request-blob` | excluded: `telemetry` |
| record | `api-request-shape` | excluded: `telemetry` |
| record | `api-request-route` | excluded: `telemetry` |
| record | `data-flow-records` | excluded: `telemetry` |
| record | `data-flow-incomplete` | excluded: `telemetry` |
| record | `atis-latch` | excluded: `telemetry` |
| record | `last-prompt` | excluded: `telemetry` |
| record | `ai-title` | excluded: `telemetry` |
| record | `session-owner` | excluded: `telemetry` |
| record | `queue-operation` | excluded: `telemetry` |
| record | `mode` | excluded: `telemetry` |
| record | `bridge-session` | excluded: `telemetry` |
| record | `file-history-snapshot` | excluded: `telemetry` |
| record | `file-history-delta` | excluded: `telemetry` |
| record | `frame-link` | excluded: `telemetry` |
| record | `tools-used` | excluded: `telemetry` |
| record | `custom-title` | excluded: `telemetry` |
| record | `agent-name` | excluded: `telemetry` |
| record | `agent-setting` | excluded: `telemetry` |
| record | `artifact-autoreact-ledger` | excluded: `telemetry` |
| record | `artifact-comment-monitor` | excluded: `telemetry` |
| record | `cost-state` | excluded: `telemetry` |
| record | `pr-link` | excluded: `telemetry` |
| record | `worktree-state` | excluded: `telemetry` |
| record | `derived-from` | excluded: `telemetry` |
| record | `relocated` | excluded: `telemetry` |
| record | `denial-counts` | excluded: `telemetry` |
| record | `permission-mode` | excluded: `telemetry` |
| record | `fork-context-ref` | excluded: `telemetry` |
| record | `call-started` | excluded: `telemetry` |
| system | `compact_boundary` | mapped: `compaction` event |
| system | `local_command` | excluded: `local_command` |
| system | `stop_hook_summary` | excluded: `telemetry` |
| system | `api_error` | excluded: `telemetry` |
| system | `informational` | excluded: `telemetry` |
| system | `away_summary` | excluded: `telemetry` |
| system | `model_refusal_no_fallback` | excluded: `telemetry` |
| system | `model_refusal_fallback` | excluded: `telemetry` |
| system | `turn_duration` | excluded: `telemetry` |
| system | `subagent_file_changes` | excluded: `telemetry` |
| attachment | `queued_command` | mapped: by its origin; a human one is a user `message` inside the running turn. Without an origin, one with `commandMode` `prompt` and `hostsOwnTurn` true is mapped as a human one, and one with `commandMode` `task-notification` is excluded as `task_notification` |
| attachment | `deferred_tools_record` | excluded: `attachment` |
| attachment | `output_style` | excluded: `attachment` |
| attachment | `environment` | excluded: `attachment` |
| attachment | `prompt_snapshot` | excluded: `attachment` |
| attachment | `silent_turn_reminder` | excluded: `attachment` |
| attachment | `total_tokens_reminder` | excluded: `attachment` |
| attachment | `hook_success` | excluded: `attachment` |
| attachment | `deferred_tools_delta` | excluded: `attachment` |
| attachment | `mcp_instructions_delta` | excluded: `attachment` |
| attachment | `date` | excluded: `attachment` |
| attachment | `language` | excluded: `attachment` |
| attachment | `remote_session_change` | excluded: `attachment` |
| attachment | `model` | excluded: `attachment` |
| attachment | `session_context` | excluded: `attachment` |
| attachment | `credential_org` | excluded: `attachment` |
| attachment | `edited_text_file` | excluded: `attachment` |
| attachment | `instructions` | excluded: `attachment` |
| attachment | `skill_listing` | excluded: `attachment` |
| attachment | `agent_listing_delta` | excluded: `attachment` |
| attachment | `hook_additional_context` | excluded: `attachment` |
| attachment | `auto_mode` | excluded: `attachment` |
| attachment | `hook_blocking_error` | excluded: `attachment` |
| attachment | `hook_non_blocking_error` | excluded: `attachment` |
| attachment | `advisor_tool` | excluded: `attachment` |
| attachment | `output_style_instructions` | excluded: `attachment` |
| attachment | `command_permissions` | excluded: `attachment` |
| attachment | `structured_output` | excluded: `attachment` |
| attachment | `batching_reminder_sent` | excluded: `attachment` |
| attachment | `file` | excluded: `attachment` |
| attachment | `pdf_reference` | excluded: `attachment` |
| attachment | `compact_file_reference` | excluded: `attachment` |
| attachment | `thinking_drop` | excluded: `attachment` |
| attachment | `invoked_skills` | excluded: `attachment` |
| attachment | `read_truncation_notice` | excluded: `attachment` |
| attachment | `critical_system_reminder` | excluded: `attachment` |
| attachment | `skill_mention` | excluded: `attachment` |
| attachment | `inlined_image_paths` | excluded: `attachment` |
| attachment | `task_status` | excluded: `attachment` |
| attachment | `unknown_command_fallback` | excluded: `attachment` |
| attachment | `at_mention_reference` | excluded: `attachment` |
| attachment | `todo_reminder` | excluded: `attachment` |
| attachment | `opened_file_in_ide` | excluded: `attachment` |
| attachment | `task_reminder` | excluded: `attachment` |
| attachment | `blocked_prompts_withdrawn` | excluded: `attachment` |
| attachment | `budget_usd` | excluded: `attachment` |
| attachment | `nested_memory` | excluded: `attachment` |
| attachment | `dynamic_skill` | excluded: `attachment` |
| attachment | `hook_cancelled` | excluded: `attachment` |
| attachment | `auto_mode_rules` | excluded: `attachment` |
| origin | `human` | mapped: user `message` that starts a turn |
| origin | `task-notification` | excluded: `task_notification` |
| origin | `peer` | excluded: `peer_message` |
| origin | `coordinator` | excluded: `peer_message` |
| origin | `unclassified` | excluded: `host_injected` |
| origin | `auto-continuation` | excluded: `host_injected` |
| turn_origin | `human` | mapped: user `message` that starts a turn |
| turn_origin | `sdk` | mapped: user `message` that starts a turn |
| turn_origin | `task_notification` | excluded: `task_notification` |
| turn_origin | `peer` | excluded: `peer_message` |
| turn_origin | `host_synthetic` | excluded: `host_injected` |
| turn_origin | `system` | excluded: `host_injected` |
| turn_origin | `scheduled` | excluded: `host_injected` |
| turn_origin | `auto_continuation` | excluded: `host_injected` |
| user_block | `text` | mapped: text |
| user_block | `image` | mapped: omitted body |
| user_block | `document` | mapped: omitted body, `title` as file name |
| user_block | `tool_result` | mapped: `tool_result` event |
| assistant_block | `text` | mapped: assistant `message` |
| assistant_block | `thinking` | excluded: `thinking` |
| assistant_block | `tool_use` | mapped: `tool_call` event |
| assistant_block | `server_tool_use` | mapped: `tool_call` event |
| assistant_block | `advisor_tool_result` | mapped: `tool_result` event |
| result_block | `text` | mapped: text |
| result_block | `image` | mapped: omitted body |
| result_block | `tool_reference` | mapped: `type` and `tool_name` |
| result_block | `advisor_redacted_result` | mapped: omitted body |
| result_block | `advisor_tool_result_error` | mapped: `type` and `error_code`, status `error` |

## Codex

Observed format: rollout files with `cli_version` 0.139.0 to 0.174.0-alpha.17, written by `codex_exec`, `codex_vscode`, `codex-tui`, Codex Desktop and an App Server client. All of them have the same record shapes. A source is `verified` only when its `cli_version` is inside this range, where an alpha build comes before its release. Otherwise it is `unverified` and the export warns with `UNVERIFIED_VERSION`.

A rollout is read as `.jsonl` or `.jsonl.zst`, from `sessions/` or `archived_sessions/`; both directories hold the same format. A file is read as zstd when its name ends with `.zst` or it starts with the zstd magic number. The byte boundary applies to the stored bytes. Damaged or incomplete data, a wrong checksum and data after the last frame fail with `DAMAGED_COMPRESSION`.

### Sessions

A file must hold exactly one `session_meta` record. The session id is its `id`. Its `session_id` is reported as `native_session_id` and is not assumed to be the same.

A file whose `history_base` names its own id is a rewound segment of that session. When the files are read together, the records of the earlier files with an `ordinal` below `end_ordinal_exclusive` come first, the later ones are excluded as `inactive_branch`, and the records of the segment follow. The logical file ids are `codex:<id>:rollout` and `codex:<id>:rewind-<n>`, numbered in the recorded order of the files that were read. Several files with one id and no such link fail with `AMBIGUOUS_SESSION`. `--input` reads only the named file. When the records below `end_ordinal_exclusive` are not in the source, the export warns with `BASE_NOT_INCLUDED`.

### Linked sessions

A subagent is linked by a `SubAgentActivity` item of kind `started`, whose `id` is the `call_id` of a recorded tool call and whose `agent_thread_id` is the id of the subagent thread. A start activity without such a call was observed as a copy in a forked subagent and is no link. A `parent_thread_id` alone, as in review threads, is no link either.

A `history_base` that names another thread is a fork. The ancestor is exported with its records whose `ordinal` is below `end_ordinal_exclusive`, taken from its current path after its own rewinds. Its later records are excluded as `inactive_branch`. A `forked_from_id` without such a `history_base` records no boundary, so that ancestor is never read and the export warns with `ANCESTOR_NOT_INCLUDED`. Forked subagents were observed to hold a copy of the earlier conversation in their own file, which is exported with them.

Linked threads are searched in `sessions/` and `archived_sessions/`.

### Messages

Codex records a message twice: as an `item_completed` item and as a `response_item` message. The item is exported, and the response record is counted as a duplicate. Records are paired by position:

- an `AgentMessage` item with the assistant response directly after it
- a `UserMessage` item with the nearest user response one or two records before it

A response record belongs to one item only. The two are the same message when the text blocks of the item appear in order among the text blocks of the response, which may hold more blocks, such as image placeholders. They are also the same when the joined text of both sides, without a separator, is equal: review and subagent threads were observed to record one item block as many response blocks. The item is exported with its own blocks. Any other difference fails with `DUPLICATE_CONFLICT`. Equal text at another position is never a duplicate.

An assistant response without an item is exported with the warning `UNPAIRED_REPRESENTATION`. A user response without an item is context added by the host and is excluded as `host_injected`. A rollout that holds messages only as legacy `user_message` or `agent_message` events fails with `UNSUPPORTED_FORMAT`. Next to message items these events are unknown types.

### Turns

A user turn starts with the first `UserMessage` item of a recorded turn id. Later `UserMessage` items with that id stay in the turn. A record without a turn id belongs to the last started turn. `task_complete` and `turn_aborted` end a turn.

### Tools

Calls and outputs are linked by `call_id`. Codex records no status in function outputs, so `status` is null there. Executions are separate events, because a failure and an exit code are recorded only there and no reliable link to an output exists. Their `call_id` is set only when the item id equals a recorded `call_id`. `stdout`, `stderr` and `formatted_output` of a command repeat `aggregated_output` and are left out. The `namespace` of a function call, durations and `_meta` of an MCP result are not exported.

### Compaction

A `compacted` record gives one `compaction` event. Codex records no trigger. The recorded `message` is the summary. It is excluded as `compaction_summary` when an earlier message is in the source. Otherwise the event holds it and the export warns with `HISTORY_MAY_BE_MISSING`. The observed versions record an empty `message`, so `summary` is null for them. `replacement_history`, which repeats earlier messages and can hold an encrypted summary, is not exported.

### Known types

| Place | Type | Result |
| --- | --- | --- |
| record | `event_msg` | mapped: by event type |
| record | `response_item` | mapped: by response type |
| record | `compacted` | mapped: `compaction` event |
| record | `session_meta` | excluded: `telemetry` |
| record | `turn_context` | excluded: `telemetry` |
| record | `token_usage_record` | excluded: `telemetry` |
| record | `world_state` | excluded: `telemetry` |
| record | `inter_agent_communication_metadata` | excluded: `telemetry` |
| event | `item_completed` | mapped: by item type |
| event | `turn_aborted` | mapped: `lifecycle` event |
| event | `task_complete` | mapped: `lifecycle` event when it records an error, else excluded as `telemetry` |
| event | `task_started` | excluded: `telemetry` |
| event | `token_count` | excluded: `telemetry` |
| event | `thread_settings_applied` | excluded: `telemetry` |
| item | `UserMessage` | mapped: user `message`; the first one of a turn starts a user turn |
| item | `AgentMessage` | mapped: assistant `message`, with recorded `questions` as a block |
| item | `CommandExecution` | mapped: `tool_execution`; input `command`, `cwd`, `source`; output `exit_code`, `aggregated_output` |
| item | `FileChange` | mapped: `tool_execution`; input `changes`; output `stdout`, `stderr` |
| item | `McpToolCall` | mapped: `tool_execution`; input `server`, `tool`, `arguments`; output `content`, `error`, `isError`, `structuredContent` |
| item | `WebSearch` | mapped: `tool_execution`; input `query`, `action`; output `results` |
| item | `Extension` | mapped: `tool_execution` by extension kind |
| item | `ImageView` | mapped: `tool_execution`; input `path`; no output |
| item | `ContextCompaction` | mapped: duplicate of the `compacted` record before it, else a `compaction` event |
| item | `Reasoning` | excluded: `thinking` |
| item | `SubAgentActivity` | excluded: `agent_activity` |
| extension | `image_gen.generation` | mapped: input `revisedPrompt`, `transparentBackground`, `inputImages`; output `failure`, `savedPath` and `result` as an omitted body |
| extension | `web.search` | mapped: like `WebSearch` |
| extension | `clock.sleep` | mapped: input `durationMs`; no output |
| response | `message` | mapped: by role |
| response | `function_call` | mapped: `tool_call`; `arguments` stays the recorded JSON text |
| response | `function_call_output` | mapped: `tool_result` |
| response | `custom_tool_call` | mapped: `tool_call` |
| response | `custom_tool_call_output` | mapped: `tool_result` |
| response | `tool_search_call` | mapped: `tool_call` named `tool_search` |
| response | `tool_search_output` | mapped: `tool_result` with the recorded `tools` |
| response | `web_search_call` | mapped: `tool_call` named `web_search` without a call id |
| response | `reasoning` | excluded: `thinking` |
| response | `additional_tools` | excluded: `host_injected` |
| response | `agent_message` | mapped: user `message` that starts no turn in a subagent thread, else excluded as `peer_message` |
| response | `compaction` | excluded: `compaction_summary` |
| response_role | `assistant` | mapped: duplicate of an `AgentMessage` item, else an assistant `message` |
| response_role | `user` | excluded: `host_injected` |
| response_role | `developer` | excluded: `developer_message` |
| user_block | `text` | mapped: text |
| user_block | `image` | mapped: omitted body |
| user_block | `local_image` | mapped: omitted body, the last part of `path` as file name |
| agent_block | `Text` | mapped: text |
| response_block | `input_text` | mapped: text |
| response_block | `output_text` | mapped: text |
| response_block | `input_image` | mapped: omitted body |
| response_block | `encrypted_content` | mapped: omitted body |
| mcp_block | `text` | mapped: text |
| mcp_block | `image` | mapped: omitted body |

## Antigravity

Observed format: JSONL transcripts in `brain/<conversation id>/.system_generated/logs/`, written by `agy` 1.5.27 that the VS Code extension 1.14.0 started. Antigravity does not document the row format, and the rows record no version.

### Hosts

| Root | `source_host` | `support_status` |
| --- | --- | --- |
| `~/.gemini/antigravity` | null | `verified` |
| `~/.gemini/antigravity-cli` | `cli` | `unverified`, with warning `UNVERIFIED_HOST` |
| `~/.gemini/antigravity-ide` | `ide` | `unverified`, with warning `UNVERIFIED_HOST` |
| a file outside these roots | null | `unverified` |

The App and the IDE extensions share `~/.gemini/antigravity`, and a transcript does not tell which of them wrote it. The format of this root was verified with transcripts of the VS Code extension. The App, the CLI and the IDE themselves were not verified. All roots use the same strict mapping.

### Files

`--input` reads only the given file. `transcript.jsonl` is a copy in which the provider cut long values and wrote every tool argument as JSON text. `transcript_full.jsonl` holds the uncut values. A record with `truncated_fields` is kept, counted in `truncated_records` and warned with `SOURCE_TRUNCATED` and its line. A cut mark without `truncated_fields` is ordinary text.

The rows hold no conversation id. It is taken from the directory below `brain/`. For a file without this directory layout the session id is `unknown` and `native_session_id` is null. The logical file id is `antigravity:<id>:transcript-full` for a file named `transcript_full.jsonl` and `antigravity:<id>:transcript` for any other.

The SQLite and `.pb` stores, the cache and artifact files are not supported and never parsed.

### User input

The content of a `USER_INPUT` record must consist of one `USER_REQUEST`, one `ADDITIONAL_METADATA` and an optional `USER_SETTINGS_CHANGE` element. Anything else fails with `INVALID_RECORD`, and another element is an unknown type. Only the request body is exported, without the line break after the opening and before the closing tag. The request ends at the last closing tag, so a request can quote these tags. When the provider cut the closing tag out, the request ends at the cut mark, because the text after it is metadata. `media` entries become omitted bodies.

### Tools

Rows record no call id. When a record with k tool calls is followed by exactly k `GENERIC` records, they are linked in order by the derived `call_id` `step-<step index>:call-<position>`, with positions from 0. With any other count `call_id` is null, and the export warns with `UNRESOLVED_REFERENCE`. An `error` that the content of a result does not contain is added as a second text block.

### Rewind

When `step_index` does not increase, the earlier rows from that index on are excluded as `inactive_branch`.

Checkpoints, compactions and subagents were not observed. A record type for them would be unknown. The rows record no link to another session, so `--include-agents` and `--include-ancestors` fail with `UNSUPPORTED_FOR_PROVIDER`.

### Known types

A place in capital letters is the `source` of that record type. An unknown type, source or status excludes the whole record with `--allow-unknown`.

| Place | Type | Result |
| --- | --- | --- |
| record | `USER_INPUT` | mapped: user `message` with the request body; starts a turn |
| record | `PLANNER_RESPONSE` | mapped: assistant `message` and one `tool_call` event per call; `thinking` is excluded as `thinking` |
| record | `GENERIC` | mapped: `tool_result` event |
| record | `ERROR_MESSAGE` | mapped: `lifecycle` event with the recorded `error` |
| record | `SYSTEM_MESSAGE` | excluded: `host_injected` |
| USER_INPUT | `USER_EXPLICIT` | mapped: source of the record |
| PLANNER_RESPONSE | `MODEL` | mapped: source of the record |
| GENERIC | `MODEL` | mapped: source of the record |
| ERROR_MESSAGE | `SYSTEM` | mapped: source of the record |
| SYSTEM_MESSAGE | `SYSTEM` | excluded: `host_injected` |
| SYSTEM_MESSAGE | `SYSTEM_SDK` | excluded: `host_injected` |
| status | `DONE` | mapped: `ok` for a tool result |
| status | `ERROR` | mapped: `error` for a tool result |
| status | `RUNNING` | mapped: `running` for a tool result |
| element | `USER_REQUEST` | mapped: text of the user message |
| element | `ADDITIONAL_METADATA` | excluded: `host_injected` |
| element | `USER_SETTINGS_CHANGE` | excluded: `host_injected` |
