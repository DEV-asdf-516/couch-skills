# Performance

Sizes of what couch-toss 0.1.0 sends to the reviewer and to a new Claude session, compared with simpler ways to send the same content. The numbers were printed on 2026-12-11 by `examples/measure.rs`.

## Method

The example builds a synthetic review and two synthetic Claude sessions and passes them to the library. It starts no program except git and sends nothing. The input is a fixed pseudo-random mix of English, Korean and code words, so every run prints the same numbers.

```bash
cargo run --locked --example measure
```

- Bytes are exact sizes of the UTF-8 text.
- Tokens are estimates. They are counted with the `o200k_base` tokenizer of couch-handover. The tokenizers of the reviewing model and of Claude can give other counts, and what their products add to a message is not included.
- The review changes 6 of 8 files with 120 lines each (15 lines per file) and adds one file of 120 lines. It has 4 rounds. Each round reports 3 findings, and the next round changes 2 lines for each of them. One check passes in every round.

## Full patch against delta

Each value is the REVIEW_REQUEST document plus the attached patch. "Full patch" attaches the whole change in every round. "Delta" is what couch-toss does: the whole change in round 1, then only the difference to the last reviewed state. Both columns use TOON documents. The first message of a chat (SESSION_INIT with the review rules) and the replies are the same in both and are not included.

| Round | Full patch, bytes | Delta, bytes | Full patch, estimated tokens | Delta, estimated tokens |
| --- | --- | --- | --- | --- |
| 1 | 68419 | 68419 | 16308 | 16308 |
| 2 | 68943 | 4076 | 16434 | 1289 |
| 3 | 69252 | 3883 | 16451 | 1275 |
| 4 | 69572 | 4077 | 16541 | 1264 |
| All | 276186 | 80455 | 65734 | 20136 |

The saving grows with the size of the change and with the number of rounds. A review that ends in round 1 saves nothing.

## TOON against compact JSON

The same documents in both forms, without attached files. Compact JSON has no white space.

| Document | TOON, bytes | Compact JSON, bytes | TOON, estimated tokens | Compact JSON, estimated tokens |
| --- | --- | --- | --- | --- |
| SESSION_INIT | 186 | 201 | 115 | 114 |
| REVIEW_REQUEST, round 1 | 945 | 1017 | 427 | 428 |
| REVIEW_RESPONSE, round 1 | 911 | 1071 | 319 | 345 |
| REVIEW_REQUEST, round 4 | 1005 | 1142 | 458 | 474 |
| REVIEW_RESPONSE, round 4 | 961 | 1161 | 357 | 387 |
| Ledger of findings | 3062 | 4441 | 866 | 1170 |
| CONTINUATION at entry | 9742 | 10430 | 2519 | 2605 |
| CONTINUATION at the limit | 2308 | 2762 | 894 | 977 |

TOON is smaller where a document has lists of equal records, such as findings. For the small SESSION_INIT document it saves no tokens. Patches are sent as files and do not depend on this choice.

## Continuation against full handover

The full handover is the export of the source session with tool events. The continuation is the document that the new session gets as its first input. The session at entry has 40 turns, and the one at the limit has 420 turns. A turn is a request of 3 lines, a tool call, a tool result of 20 lines and an answer of 6 lines.

| Rotation | Full handover, bytes | Continuation, bytes | Full handover, estimated tokens | Continuation, estimated tokens |
| --- | --- | --- | --- | --- |
| At entry | 140202 | 9742 | 38101 | 2519 |
| At the limit | 1468616 | 2308 | 398933 | 894 |

- The continuation at entry holds the messages of the user. Their size grows with the session up to `bootstrap_budget_tokens`; this session stays below the budget.
- The continuation at the limit holds the state of the review and its open findings, but no messages.
- The fixed instructions of the first prompt are not included. A new session can also read parts of the handover later, which adds tokens.

## Real model runs

No run with a real model has been measured for this document. The numbers above say nothing about the following values:

| Value | Full patch per round | Delta and TOON |
| --- | --- | --- |
| Tokens counted by ChatGPT | not measured | not measured |
| Tokens counted by Claude | not measured | not measured |
| Time of a review | not measured | not measured |
| Rounds until approval | not measured | not measured |
| Share of the material that the reviewer inspected | not measured | not measured |

The number of rounds in the synthetic review is an input and not a result.

## Not compared

- CONTEXT_RESPONSE and SESSION_READY documents
- changes that are split into several messages, and data files
