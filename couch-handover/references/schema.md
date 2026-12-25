# Output schema

Schema version 1. `toon_spec_version` is the TOON specification version of the pinned `toon-format` 0.7.0 library.

The document is UTF-8 with LF line ends and one final line feed. TOON uses two spaces per level and the comma delimiter. `--format json` writes the same document as indented JSON for diagnosis. Before anything is written, the TOON text is decoded in strict mode and must equal the document. `--format auto` writes the same document in TOON, compact JSON or a hybrid of both, chosen by token count, see [Auto format](#auto-format).

Every field below is always present and in this order. An unrecorded value is null. Keys of recorded tool input and output are sorted. Numbers are normalized by value: `1.0` becomes `1` and `-0.0` becomes `0`.

Fields outside event `content` never hold a source path, home directory, output path, current time or random value.

## Auto format

`--format auto` builds the document in three forms, counts the tokens of each complete text and chooses by these counts. The better pure form is the one of `toon` and `json` with fewer tokens, `toon` when they are equal. `hybrid` is chosen only when it has at least 1 % fewer tokens than that form, because standard parsers cannot read it. Otherwise the better pure form is written.

| Form | Text |
| --- | --- |
| `toon` | the output of `--format toon` |
| `json` | the document as JSON without white space, on one line |
| `hybrid` | TOON and JSON blocks, described below |

The chosen text is decoded and must equal the document, as for TOON. One stderr line names the form and all three counts, and the document itself does not record them:

```
format: hybrid (o200k_base tokens: toon 1633, json 1193, hybrid 1108)
```

`--tokenizer` selects the tokenizer. `o200k_base` is the only one and the default. Its vocabulary is part of the pinned `tiktoken-rs` 0.12.1 library and of the binary. Other models use other tokenizers, so the chosen form is not always the smallest for them. The text is counted in parts when it holds more than 4096 white space characters in a row, because the library fails on very long runs. The count of such a text can differ slightly from the count of the whole.

### Hybrid layout, version 1

A hybrid text is not a TOON document and not a JSON document. The first line is always:

```
#couch-hybrid 1: a line starting with "{" is JSON, other lines are TOON; events parts join in order
```

The blocks follow. Each block is an object with one or more top-level fields.

- A line that starts with `{` is a whole JSON block.
- All lines up to the next such line, or to the end, are one TOON block.

No TOON line of a block starts with `{`, and no block holds a raw line feed inside a string, so the first character of a line is enough to separate the blocks.

To write, every top-level field is one unit, and `events` is cut into units of 4 consecutive events, the last of which can be shorter. An empty `events` list is one unit. Each unit is encoded in both forms and takes the one with fewer tokens, TOON when they are equal. Neighbouring units of the same form become one block, and their events one list.

To read, the fields of all blocks are joined in order. Only `events` may occur again, and only while it is the last field read; its lists are then joined. Any other repeated field, and a repeated key inside any object, is an error. `decode_document` in `src/encode.rs` reads all three forms. It rejects JSON that is nested deeper than 520 levels. The deepest document that the TOON library accepts has 515. The command line has no option that converts a hybrid text back.

The choice per unit does not give the smallest possible hybrid text. The comparison with the two pure forms makes sure that the output never has more tokens than either of them.

A change to this layout raises the number in the first line.

## Parts

`--format auto --split-tokens N` writes a directory instead of one file: `part-0001`, `part-0002` and so on, each with the extension of its own form, and `manifest.json`. No part has more than N tokens. The count is taken from the complete text of the file, its head included. `manifest.json` is not a part and does not count towards N.

Splitting gives no smaller total: all parts together need about as many tokens as the single document. The purpose is to pass on only the parts that are needed.

### Part

A part is one object in the form that [Auto format](#auto-format) chooses for it, the 1 % rule for a hybrid included.

| Field | Type | Meaning |
| --- | --- | --- |
| `schema_version`, `provider`, `root_session_id` | | as in the document |
| `part` | integer | number of the part, 1-based |
| `events` | list | consecutive events of the document, unchanged, also in `seq` |

All other fields of the document are only in the manifest.

### Where a part ends

Events keep their order. A part ends at the strongest of these boundaries that it can reach within N tokens:

1. the end of a user turn of one session. The events before the first user turn count as a turn.
2. inside a turn, a place where no tool call is open: events of the turn with the same `call_id`, and everything between them, stay together.
3. any event.

The second and third are used only when not even the rest of the turn fits. An event is never cut. When one event alone needs more than N tokens, the export fails with `TOKEN_BUDGET_EXCEEDED`, which names the event and the tokens it needs. A budget of that many tokens is enough for this event, but a later event can need more.

The program looks for the longest part by estimates and then counts the encoded text. The text of a longer part can have fewer tokens, so a part is not always as long as possible. The limit of N tokens always holds, and the same input gives the same parts.

### manifest.json

Indented JSON with these fields in this order:

| Field | Type | Meaning |
| --- | --- | --- |
| `manifest_version` | integer | 1; a change to the layout of the manifest or of the parts raises it |
| `tokenizer` | string | tokenizer of all counts |
| `token_budget` | integer | N |
| `document_sha256` | string | SHA-256 of the whole document as `--format toon` writes it with the same other options |
| `document` | object | all fields of the document except `events`, described below |
| `parts` | list | the parts in order |

| Field of a part | Type | Meaning |
| --- | --- | --- |
| `file` | string | file name |
| `format` | string | `toon`, `json` or `hybrid` |
| `seq_from`, `seq_to` | integer or null | first and last event, inclusive; null when the document has no events |
| `turn_id_from`, `turn_id_to` | string or null | `turn_id` of these two events; sessions can repeat a `turn_id`, so only `seq` is unique |
| `tokens` | integer | tokens of the file |
| `sha256` | string | SHA-256 of the file |

To restore the document, append the `events` of all parts in order to `document`. Before anything is written, the parts are decoded, joined in this way and compared with the document. `restore` in `src/partition/manifest.rs` does this and checks the hashes. The command line has no option for it.

## Version policy

Renaming, removing, reordering or changing the meaning of a field raises `schema_version`. A new warning code, error code or exclusion reason does not.

## Top level

| Field | Type | Meaning |
| --- | --- | --- |
| `schema_version` | integer | this schema |
| `exporter_version` | string | version of the binary |
| `toon_spec_version` | string | TOON specification version |
| `provider` | string | `claude`, `codex` or `antigravity` |
| `root_session_id` | string | id of the selected session; `unknown` when an Antigravity file outside its conversation directory is read |
| `selection` | object | resolved selection |
| `sources` | list | files that were read |
| `sessions` | list | sessions in the document |
| `statistics` | object | counts |
| `warnings` | list | warnings, also printed to stderr |
| `events` | list | exported events |

## selection

| Field | Type | Meaning |
| --- | --- | --- |
| `turn_range` | object or null | turns of the selected session: `from` and `to`, 1-based and inclusive; null when no user turn is selected because the session has none |
| `total_turns` | integer | user turns on the exported path of the selected session |
| `options` | object | applied options; an option that was not given is null, false or 0 |

`options` holds `last`, `from_turn`, `to_turn`, `include_tools`, `include_agents`, `include_ancestors`, `branch`, `max_bytes`, `allow_partial`, `allow_unknown`, `user_redact_rules` (number of user rules) and `no_redact`.

## sources

| Field | Type | Meaning |
| --- | --- | --- |
| `file` | string | logical file id built from provider, session or agent id and file role |
| `compression` | string or null | `zstd`, or null for a plain file |
| `bytes_read` | integer | byte boundary fixed when the file was opened; stored bytes, also for a compressed file |
| `records` | integer | parsed lines |
| `dropped_bytes` | integer | size of a last line dropped by `--allow-partial`, after decompression, else 0 |
| `dropped_line` | integer or null | its line number |
| `truncated_records` | integer | records that the provider had already cut |
| `provider_versions` | list of strings | recorded provider versions in string order |
| `source_host` | string or null | `cli` or `ide` for an Antigravity root that belongs to one host; null when the host is not known |
| `support_status` | string | `verified` or `unverified`, see providers.md |

Each file is fixed on its own. The document claims no atomic snapshot across files.

## sessions

| Field | Type | Meaning |
| --- | --- | --- |
| `session_id` | string | id used by the events |
| `native_session_id` | string or null | session id as the provider records it; null when it is not known |
| `relation` | string | `ancestor`, `selected` or `subagent` |
| `parent_session_id` | string or null | session in the document that this one continues, or, for a subagent, the session that started it; null when there is none in the document |
| `link_event_id` | string or null | start of a subagent. Claude: `event_id` of the tool call. Codex: id of the recorded start activity, which equals the `call_id` of the tool call. The call itself is in `events` only with `--include-tools`. Always null for the other relations |
| `status` | string | `included`, or `missing` for a subagent whose transcript was not found; a missing session has no source and no events |
| `turn_range` | object or null | exported turns; null when no user turn of the session is exported |
| `open_turn_id` | string or null | Codex: the last started turn when no end is recorded for it; always null for Claude and Antigravity, which record no end |

Sessions and their events are written as whole blocks: the ancestors from the oldest, the selected session, then the subagents. A subagent is followed by the subagents that it started, and subagents of one session are in the order of their start calls.

### Linked sessions

Only links that the provider recorded are followed; providers.md lists them. Equal directories, titles or times never link sessions.

`--include-agents` adds the subagents whose start call is in an exported turn, and in turn the subagents that those started. A subagent is exported whole, also when a turn range limits the selected session, and up to its last record when it is still running. With `--include-ancestors` the subagents of the ancestors are added too. `--include-agents` alone exports no tool events.

`--include-ancestors` adds the sessions that the selected session continues, and in turn their ancestors. It cannot be combined with a turn range. Without it, or when an ancestor cannot be added, the export warns with `ANCESTOR_NOT_INCLUDED`. A record of an ancestor that a later session repeats is exported only in the later session and counted as a duplicate. The turns of an ancestor keep the numbers that they have in that session.

A session is exported once, at its first place in this order. A link from a session to itself is no link to another session and is ignored. Any other link back to a session that contains the linking one fails with `LINEAGE_CYCLE`. A linked file must be in the directory of its parent session or of the provider after symlinks are resolved, else the export fails with `PATH_ESCAPE`.

## statistics

| Field | Type | Meaning |
| --- | --- | --- |
| `records_read` | integer | parsed lines of all sources |
| `events_emitted` | integer | length of `events` |
| `duplicate_records` | integer | records that repeat another record and are not exported again |
| `redacted_records` | integer | events with at least one replacement |
| `truncated_records` | integer | records that the provider had already cut |
| `incomplete` | boolean | true when `--allow-unknown` or `--allow-partial` dropped something |
| `exclusions` | list | `name` (reason) and `count`, sorted by name |
| `redactions` | list | `name` (rule id) and `count` of replacements in the document, sorted by name |

An exclusion counts a record, or a block when only that block is excluded, so one record can count under several reasons.

### Exclusion reasons

| Reason | Meaning |
| --- | --- |
| `agent_activity` | recorded activity of a subagent |
| `attachment` | context attachment added by the host |
| `compaction_summary` | recorded summary whose original rows are in the source, or an encrypted Codex summary |
| `developer_message` | developer instructions |
| `host_injected` | text injected by the host |
| `inactive_branch` | row outside the active path, removed by a rewind, or after the point where a Codex fork left its ancestor |
| `local_command` | local command of the user interface |
| `meta` | row marked as meta |
| `outside_turn_range` | event outside the range given by `--last`, `--from-turn` or `--to-turn` |
| `peer_message` | message of another agent, outside a subagent session |
| `system_reminder` | text block that is one system-reminder element |
| `task_notification` | background task notification |
| `telemetry` | internal metadata record |
| `thinking` | hidden reasoning |
| `tool_call`, `tool_result`, `tool_execution` | tool event inside the range, left out without `--include-tools` |
| `unknown_record` | unknown type excluded by `--allow-unknown` |

## warnings

| Field | Type | Meaning |
| --- | --- | --- |
| `code` | string | warning code |
| `file` | string or null | logical file id |
| `line` | integer or null | first line concerned, 1-based |
| `block` | integer or null | content block index, 0-based |
| `subject` | string or null | type name, as `place:name`, or a linked session, as `session:<id>`; a name or id that is not an identifier is `<invalid>` |
| `count` | integer | number of occurrences |

| Code | Meaning |
| --- | --- |
| `ANCESTOR_NOT_INCLUDED` | the session records an ancestor that is not in the document; `file` and `line` give the link and `subject` is `session:<id>` |
| `BASE_NOT_INCLUDED` | a Codex rollout continues records of another file of its own session that was not read, or an ancestor no longer holds all records that its fork continues; `line` is its `session_meta` |
| `CHILD_NOT_FOUND` | the transcript of a subagent was not found; `file`, `line` and `block` give the start call and `subject` is `session:<id>` |
| `CWD_UNSUPPORTED` | `--cwd` was used without `--provider`, so Antigravity sessions were not searched; stderr only |
| `HISTORY_MAY_BE_MISSING` | the rows before a compaction are not in the source |
| `OUTPUT_NOT_PRIVATE` | the group or others have permissions on `count` files or directories of the output; stderr only |
| `PARTIAL_LAST_LINE` | `--allow-partial` dropped the last line |
| `REDACTION_DISABLED` | `--no-redact` is set and nothing is masked |
| `SESSION_SKIPPED` | `list` or `--latest` left out `count` sessions of the provider in `subject`, because no id or record time could be read; stderr only |
| `SOURCE_TRUNCATED` | the provider had already cut the record at `line`; what is left of it is exported |
| `UNKNOWN_RECORD` | `--allow-unknown` excluded this type |
| `UNPAIRED_REPRESENTATION` | a Codex assistant message is recorded only as a response record and is exported from it |
| `UNRESOLVED_REFERENCE` | an exported tool call or result has no counterpart in the document, because it is outside the range or not recorded; `file`, `line` and `block` give the event |
| `UNSUPPORTED_STORAGE` | `list` or `--latest` found `count` Antigravity conversations that exist only as a database or `.pb` file; stderr only |
| `UNVERIFIED_HOST` | the Antigravity root belongs to a host whose own transcripts were not checked, see providers.md |
| `UNVERIFIED_VERSION` | a provider version is outside the verified range, or none is recorded |
| `USER_ANSWERS_IN_TOOLS` | tool events were left out and `count` of them inside the range hold answers of the user to a recorded question; `line` is the first |

## events

| Field | Type | Meaning |
| --- | --- | --- |
| `seq` | integer | position in the document, 1-based |
| `session_id` | string or null | session of the event; null when the provider recorded no session id (an Antigravity file outside its conversation directory) |
| `source_host` | string or null | recorded host |
| `source_ref` | object | `file`, `line` (1-based) and `block` (0-based position of the content block or Antigravity tool call, null when the event covers the whole record) |
| `event_id` | string or null | provider id of the record, null when the record has none; `<id>:<block>` when a record with several blocks gives one event per block. Antigravity: derived from the recorded step index as `step-<n>`, or `step-<n>:call-<position>` for a tool call |
| `turn_id` | string or null | `turn-<n>` for Claude and Antigravity, the recorded turn id for Codex; null before the first user turn |
| `timestamp` | string or null | recorded time |
| `role` | string or null | `user`, `assistant`, `tool` or `system`; a message that another agent sent to a subagent has the role `user` |
| `kind` | string | see below |
| `parent_id` | string or null | recorded parent record id; the parent itself may be excluded |
| `call_id` | string or null | id that links a tool call and its result; for Antigravity derived from the position, see providers.md |
| `content` | any | see below |

Events keep the recorded order and are never sorted by time. Order between sessions is a display order, not an observed order in time.

A user turn starts at recorded user input and runs to the next one. A message that the user sent while a turn was running belongs to that turn. A Codex turn that records no user input, such as a compaction, keeps its own `turn_id` but counts as part of the user turn before it.

| Kind | Content |
| --- | --- |
| `message` | a string for one text block, else an ordered list of blocks |
| `tool_call` | `name`, `input` |
| `tool_result` | `status` (`ok`, `error`, `running` or null), `output` (string, list of blocks or null) |
| `tool_execution` | `name`, `input`, `status` (as recorded, or null), `output`; an execution that the provider records apart from the tool result. `input` and `output` hold the recorded fields, such as `exit_code` |
| `compaction` | `trigger`, `summary`; `summary` is null when the summary is excluded or not recorded |
| `lifecycle` | Claude: recorded state text, such as an interruption. Codex: `type` (`turn_aborted` or `turn_error`) and `text` with the recorded reason or error message. Antigravity: `type` (`error_message`) and `text` |

Tool events are exported only with `--include-tools`. Otherwise they are excluded and counted by reason.

### Turn selection

`--from-turn` and `--to-turn` are 1-based and inclusive. A missing bound is the first or the last turn. `--last N` selects the last N turns, or all turns when there are fewer. An export with one of these options leaves out the events before the first user turn; a full export keeps them. A selected turn includes every event up to the next user turn.

A text block is `type`, `text`. An image, document or encrypted body is `type`, `media_type`, `file_name`, `body_omitted: true`; the body is never exported and no URL or attachment path is opened. A `questions` block holds `type` and the `questions` that a Codex assistant message records.

## Redaction

Credentials are masked after selection and before encoding. The document is walked once. Rules apply to every string value, to keys inside recorded tool data, and to the text of diagnostics. Schema field names, fixed values such as `kind`, block `type`, codes, exclusion reasons and rule ids are never changed.

A match becomes `[REDACTED:<RULE_ID>]`. Rules apply in this order: user rules in file order, then the built-in rules below. Every rule is matched against the recorded text and never against a replacement. Where matches overlap, the earlier rule keeps its part and a later rule masks only what is left.

| Built-in rule | Masks |
| --- | --- |
| `private-key` | a PEM or PGP private key block, also with escaped line ends and when its end is cut off |
| `authorization-header` | an `Authorization` or `Proxy-Authorization` header with its value |
| `bearer-token` | `Bearer` followed by a token of 16 or more characters, or by a token with a digit |
| `api-key` | known key forms of Anthropic, OpenAI, Stripe, GitHub, GitLab, Slack, AWS, Google, npm, Hugging Face, PyPI and SendGrid, and JSON web tokens |
| `credential-assignment` | the value in text after a credential name with `:`, `=`, `:=` or `=>`, also in JSON text with any level of escaping, and the value after a `--password`-like option |
| `credential-key` | every string in recorded tool data under a key with a credential name, at any depth |

A credential name ends with `password`, `passwd`, `passphrase`, `_pwd`, `secret`, `token`, `credential`, `credentials`, or an API, access, private or secret key name, in any case and with an optional number. For `credential-key` it also ends with `authorization`.

In text, a quoted value is masked up to its closing quote or the end of the line, and an unquoted value up to the next white space or quote. Ordinary code such as `token: string` is masked too. A number in recorded tool data is not masked, also under a credential key.

`--redact-rules FILE` names a JSON array. Each rule is `{"id": ..., "pattern": ...}` with a regular expression whose whole match is masked, or `{"id": ..., "key": ...}` with a key name. A key rule ignores case and masks the strings under that key and the value assigned to that name in text. An id has 1 to 64 ASCII letters, digits, `_` or `-` and must not repeat another id, built-in ids included. A pattern that matches the empty text is invalid.

`--no-redact` turns off all rules, user rules included.

The rules only find the listed forms. A password in a URL, for example, is not masked without a user rule. Check the file before you share it.

## Session selection

At most one selector is used. Without a selector the current session is exported.

| Selector | Session |
| --- | --- |
| `--session ID` | the session with this recorded id in the provider directories, subagent sessions included |
| `--latest` | the first session that `list` shows for `--provider`, which is required |
| `--input FILE` | exactly this file; without `--provider` the provider is detected from the records |
| `--hook-stdin` | the session that one hook JSON object on stdin names |
| none | the session named by `CLAUDE_CODE_SESSION_ID` or `CODEX_THREAD_ID` |

The provider directories are `projects/` in `$CLAUDE_CONFIG_DIR` or `~/.claude`, `sessions/` and `archived_sessions/` in `$CODEX_HOME` or `~/.codex`, and the three Antigravity roots that providers.md lists. `--provider`, `--host` and, by the first recorded working directory, `--cwd` limit the search of `--session` and `--latest`. `--host` implies `--provider antigravity`, and `--branch` implies `--provider claude`. `--host app` selects `~/.gemini/antigravity`, whose sessions have no known host. Nothing is guessed: several matches fail with `AMBIGUOUS_SESSION` and a list of provider, host, session id and last record time. Codex files that one rewind links are one session. For an Antigravity conversation `transcript_full.jsonl` is read, or `transcript.jsonl` when the full file is absent.

A current session must be proven by its id, its file and a working directory. For an environment variable the process must run in, or below, a directory that the session recorded. For a hook object the named file must be in a provider directory and hold the named session, and the session must have recorded the hook `cwd`. Claude and Codex hooks give `session_id`, `transcript_path` and `cwd`; Antigravity hooks give `conversationId`, `transcriptPath`, `workspacePaths` and `cwd`, and their `cwd` must be in, or below, one of `workspacePaths`. Antigravity records no working directory, so `ANTIGRAVITY_CONVERSATION_ID` alone never proves the current session. Paths are compared after symlinks, `.` and `..` are resolved.

## list

`couch-handover list` prints one line per session to stdout and accepts `--provider`, `--cwd`, `--host`, `--format text|json`, `--limit N` and `--all`. Text output shows the 20 newest sessions; when more exist a last line `... K more (--limit <N> or --all)` follows. `--limit N` (N >= 1) shows the N newest in text and JSON without that line, `--all` shows every session, and the two together are a `USAGE` error. JSON output without `--limit` lists every session. Sessions are ordered by the time of their last record with a time, the newest first, then by provider, host and session id. File times and directory order are never used. Subagent sessions are not listed.

A text line holds these fields, separated by tabs, with `-` for null. The JSON output is a list of objects with these fields in this order.

| Field | Type | Meaning |
| --- | --- | --- |
| `provider` | string | `claude`, `codex` or `antigravity` |
| `host` | string or null | `cli` or `ide`; null when the host is not known |
| `session_id` | string | id for `--session` |
| `last_record_time` | string or null | recorded time of the last record |
| `cwd` | string or null | first recorded working directory, with `~` for the home directory; always null for Antigravity transcripts |
| `from_cache` | boolean | true for cache information; a text line then ends with the additional field `cache` |

`list --host cli --cwd DIR` shows the conversation ids that Antigravity CLI keeps for this workspace in `cache/last_conversations.json`, read as one object from workspace path to id. This format was not checked with a real file. Such a line is only a hint and proves neither a transcript nor the current session.

## Output

Exactly one destination is used.

| Option | Destination |
| --- | --- |
| none | a file named after the written form: `./handover.toon`, `./handover.json`, or `./handover.txt` for a hybrid |
| `--output FILE` | this file; the name is used as given |
| `--split-tokens N` | a directory of parts, `./handover` or the one given by `--output`; not with `--stdout` or `--copy` |
| `--stdout` | stdout, which then holds only the document |
| `--copy` | the clipboard, through `pbcopy` on macOS and `wl-copy` or, when that is not installed, `xclip` on Linux |

A file is written to a temporary file with mode 0600 in the same directory and then moved to its name. An existing file with equal bytes is left untouched and counts as success. When its permissions give access to the group or to others, the warning `OUTPUT_NOT_PRIVATE` is printed; the permissions are not changed. The same holds for a directory of parts and its files. File output prints `output: <path>` and `sha256: <hash of the file>` to stderr and nothing to stdout.

A directory of parts has mode 0700 and its files have mode 0600. It is written under a temporary name in the same parent directory and then moved to its name. An existing directory that already holds exactly these parts and this manifest is left untouched and counts as success. An empty directory is filled. Any other directory needs `--force`, which replaces it as a whole, so no old part stays. `--force` replaces only a directory in which every name is `manifest.json` or `part-<number>` with the extension `toon`, `json` or `txt`, the manifest has the current `manifest_version`, exactly the fields described above and an entry for every part that is there, the values in it agree with the parts, and the parts restore the document. Only a `token_budget` changed to another value that all parts still meet is not noticed. This is checked before the new parts are written. After the old directory is moved aside, it must still be the same directory with the same hash of every file, the manifest included. The hashes show that an export is unchanged, not who made it. The old directory is moved aside first and moved back when the new one cannot take its place; after a crash between the two moves it is in `.couch-handover-*/old` next to the target. stderr then shows:

```
parts: 8 (o200k_base tokens: total 326152, largest 49760)
output: ./handover
sha256: <hash of manifest.json>
```

## Errors

A failure prints one stderr line `error[CODE]: text` and writes no output. A warning prints `warning[CODE]: text`. Diagnostics never contain record content.

| Exit code | Meaning |
| --- | --- |
| 0 | success |
| 2 | usage |
| 3 | session, branch or turn selection |
| 4 | source reading or provider format |
| 5 | output or clipboard |
| 6 | document encoding or size limit |

| Code | Exit | Meaning |
| --- | --- | --- |
| `USAGE` | 2 | invalid or conflicting arguments, `--branch` with another provider than `claude`, `--include-ancestors` with a turn range, `--host` with another provider than `antigravity`, `--latest` without `--provider`, `--cwd` or `--host` without `--session` or `--latest`, `--tokenizer` or `--split-tokens` without `--format auto`, `--split-tokens` with `--stdout`, `--copy` or `--max-bytes`, a token budget of zero, a zero turn number, or `--from-turn` above `--to-turn`; reported before the source is read |
| `INVALID_REDACT_RULES` | 2 | the `--redact-rules` file cannot be read, or holds an invalid or repeated rule; reported before the source is read |
| `SESSION_NOT_FOUND` | 3 | no transcript matches the selection |
| `AMBIGUOUS_SESSION` | 3 | several sessions match, or several files share a session id but no rewind links them |
| `CWD_UNSUPPORTED` | 3 | `--cwd` with `--provider antigravity` |
| `UNSUPPORTED_FOR_PROVIDER` | 3 | `--include-agents` or `--include-ancestors` with an Antigravity session, which records no links |
| `PROVIDER_UNDETERMINED` | 3 | the records of `--input` do not show exactly one provider |
| `PROVIDER_MISMATCH` | 3 | the records of `--input` are from another provider than `--provider` |
| `NO_CURRENT_SESSION` | 3 | no selector is given and no current session is recorded |
| `AMBIGUOUS_POINTER` | 3 | several current sessions are recorded |
| `POINTER_UNVERIFIED` | 3 | only an Antigravity id names the current session |
| `POINTER_MISMATCH` | 3 | id, file or working directory of the current session do not agree |
| `INVALID_HOOK_INPUT` | 3 | stdin holds no complete hook object |
| `AMBIGUOUS_BRANCH` | 3 | the recorded leaf is not on the last path |
| `BRANCH_NOT_FOUND` | 3 | `--branch` names no leaf row |
| `TURN_OUT_OF_RANGE` | 3 | `--from-turn` or `--to-turn` is above the number of user turns |
| `SOURCE_UNREADABLE` | 4 | not a readable regular file |
| `DAMAGED_COMPRESSION` | 4 | the zstd data is damaged, incomplete or followed by other data |
| `SOURCE_CHANGED` | 4 | replaced, shrunk or edited while it was read; appended bytes are ignored |
| `EMPTY_SOURCE` | 4 | no record |
| `INVALID_RECORD` | 4 | a line is not a JSON object, or a known record lacks a required field or holds a malformed id |
| `PARTIAL_LAST_LINE` | 4 | the last line is incomplete |
| `UNKNOWN_RECORD` | 4 | types that providers.md does not list, all in one message |
| `UNSUPPORTED_STORAGE` | 4 | the Antigravity conversation exists only as a database or `.pb` file |
| `UNSUPPORTED_FORMAT` | 4 | the source does not record exactly one session, or a Codex rollout holds messages only as legacy events |
| `BROKEN_PARENT_LINK` | 4 | a parent row is missing or the links form a cycle |
| `LINEAGE_CYCLE` | 4 | the links between sessions form a cycle |
| `PATH_ESCAPE` | 4 | a linked session id is not an identifier, or its file is outside the directory of the parent session or of the provider |
| `DUPLICATE_CONFLICT` | 4 | two records share an id but differ, also between an ancestor and a later session, or the two Codex records of one message differ in text |
| `OUTPUT_FAILED` | 5 | the file or stdout could not be written |
| `OUTPUT_EXISTS` | 5 | the output file or directory of parts exists with other content, or appeared while the document was written; `--force` replaces it |
| `OUTPUT_HAS_OTHER_FILES` | 5 | the directory for the parts holds files that are not parts; `--force` does not change this |
| `OUTPUT_NOT_VERIFIED` | 5 | the directory for the parts has no valid `manifest.json`, or its parts do not restore the document described there; `--force` does not change this |
| `OUTPUT_NOT_REGULAR` | 5 | the output path is a symlink, a directory or another non-regular file, or, with `--split-tokens`, no directory or one in which a part is not a regular file; `--force` does not change this |
| `OUTPUT_IS_SOURCE` | 5 | the output path, or a part in the output directory, is one of the files that were read; `--force` does not change this |
| `CLIPBOARD_FAILED` | 5 | the clipboard program is missing or failed; nothing is saved elsewhere |
| `DEPTH_EXCEEDED` | 6 | a source line is nested deeper than 127 levels, or the document deeper than the TOON library allows; `decode_document` also reports it for JSON deeper than 520 levels |
| `OUTPUT_TOO_LARGE` | 6 | the output has more bytes than `--max-bytes`; nothing is cut |
| `TOKEN_BUDGET_EXCEEDED` | 6 | one event alone, or the head of a part, needs more tokens than `--split-tokens`; nothing is cut |
| `REDACTION_KEY_COLLISION` | 6 | redaction makes two keys of one object equal |
| `NUMBER_PRECISION_LOSS` | 6 | an exported number is not exactly representable as i64, u64 or shortest f64 |
| `ENCODE_VERIFY_FAILED` | 6 | the encoded text does not decode to the document |

A number is judged by its text in the source. A fraction or exponent form is read as f64, so `9007199254740993.0` is a loss although the integer form is not.
