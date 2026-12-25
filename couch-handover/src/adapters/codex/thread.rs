use std::collections::HashSet;

use serde_json::Value;

use super::super::{required_identifier, text};
use super::Context;
use super::entry::Entry;
use super::rules::rule;
use crate::model::Error;
use crate::snapshot::invalid_record;

pub(super) struct Thread<'a> {
    pub(super) session_id: String,
    pub(super) native_session_id: Option<String>,
    pub(super) files: Vec<String>,
    pub(super) active: Vec<(usize, Entry<'a>)>,
    pub(super) rewound: u64,
    pub(super) missing_base: Option<(usize, u64, &'static str)>,
    pub(super) is_base_read: bool,
    pub(super) lacks_history: bool,
    pub(super) is_subagent: bool,
    pub(super) ended_later: HashSet<&'a str>,
}

struct Segment<'a> {
    index: usize,
    meta: Entry<'a>,
    base_end: Option<u64>,
    is_rewind: bool,
}

impl<'a> Segment<'a> {
    fn of(index: usize, entries: &[Entry<'a>], session_id: &str) -> Result<Self, Error> {
        let meta = session_meta(entries)?;
        if required_identifier(meta.row, meta.body, "id")? != session_id {
            return Err(ambiguous());
        }
        let Some(base) = meta.body.get("history_base").filter(|base| !base.is_null()) else {
            return Ok(Self {
                index,
                meta,
                base_end: None,
                is_rewind: false,
            });
        };
        let base = base
            .as_object()
            .ok_or_else(|| invalid_record(meta.row.line))?;
        let end = base.get("end_ordinal_exclusive").and_then(Value::as_u64);
        Ok(Self {
            index,
            meta,
            base_end: Some(end.ok_or_else(|| invalid_record(meta.row.line))?),
            is_rewind: required_identifier(meta.row, base, "thread_id")? == session_id,
        })
    }
}

pub(super) fn session_meta<'a>(entries: &[Entry<'a>]) -> Result<Entry<'a>, Error> {
    let meta = entries
        .iter()
        .find(|entry| entry.is("record", "session_meta"));
    meta.copied().ok_or_else(ambiguous)
}

impl<'a> Thread<'a> {
    pub(super) fn join(entries: &[Vec<Entry<'a>>], context: Context) -> Result<Self, Error> {
        let first = session_meta(entries.first().ok_or_else(ambiguous)?)?;
        let session_id = required_identifier(first.row, first.body, "id")?;
        let native_session_id = first.identifier("session_id")?.map(str::to_owned);

        let mut segments = Vec::with_capacity(entries.len());
        for (index, entries) in entries.iter().enumerate() {
            segments.push(Segment::of(index, entries, &session_id)?);
        }
        if segments.iter().filter(|segment| !segment.is_rewind).count() > 1 {
            return Err(ambiguous());
        }
        segments.sort_by_key(|segment| {
            let started = text(&segment.meta.row.value, "timestamp");
            (segment.is_rewind, started, segment.base_end)
        });

        let mut thread = Self {
            files: vec![format!("codex:{session_id}:rollout"); entries.len()],
            session_id,
            native_session_id,
            active: Vec::new(),
            rewound: 0,
            missing_base: None,
            is_base_read: context.is_base_read,
            lacks_history: false,
            is_subagent: first
                .body
                .get("source")
                .is_some_and(|source| source.get("subagent").is_some()),
            ended_later: HashSet::new(),
        };
        let fork = segments.iter().find(|segment| !segment.is_rewind);
        let fork_end = fork.and_then(|segment| segment.base_end).unwrap_or(0);
        let mut rewinds = 0;
        for segment in &segments {
            if segment.is_rewind {
                rewinds += 1;
                thread.files[segment.index] =
                    format!("codex:{}:rewind-{rewinds}", thread.session_id);
            }
            if let Some(end) = segment.base_end {
                let reached = thread.cut_at(end)?;
                if end <= fork_end {
                    thread.lacks_history |= !context.is_base_read;
                } else if reached < end {
                    thread.lacks_history = true;
                    let text = "the records that this rollout continues are not in the source";
                    thread.missing_base = Some((segment.index, segment.meta.row.line, text));
                }
            }
            let rows = entries[segment.index].iter();
            thread
                .active
                .extend(rows.map(|entry| (segment.index, *entry)));
        }

        if let Some(end) = context.end_ordinal {
            for (_, entry) in &thread.active {
                let is_end =
                    entry.is("event", "task_complete") || entry.is("event", "turn_aborted");
                if is_end && entry.ordinal()? >= end {
                    thread.ended_later.extend(entry.turn_id()?);
                }
            }
            let reached = thread.cut_at(end)?;
            if reached < end
                && end > fork_end
                && let Some(last) = segments.last()
            {
                let text = "this rollout no longer holds all records that its fork continues";
                thread.missing_base = Some((last.index, last.meta.row.line, text));
            }
        }
        Ok(thread)
    }

    fn cut_at(&mut self, end: u64) -> Result<u64, Error> {
        let mut kept = Vec::with_capacity(self.active.len());
        let mut next_ordinal = 0;
        for (index, entry) in self.active.drain(..) {
            let ordinal = entry.ordinal()?;
            if ordinal < end {
                next_ordinal = ordinal + 1;
                kept.push((index, entry));
            } else if rule(entry.place, entry.name).is_some() {
                self.rewound += 1;
            }
        }
        self.active = kept;
        Ok(next_ordinal)
    }

    pub(super) fn call_ids(&self) -> Result<HashSet<&'a str>, Error> {
        let mut call_ids = HashSet::new();
        for (_, entry) in &self.active {
            if entry.place == "response" {
                call_ids.extend(entry.identifier("call_id")?);
            }
        }
        Ok(call_ids)
    }

    pub(super) fn duplicates(&self) -> Result<HashSet<usize>, Error> {
        let mut duplicates = HashSet::new();
        for (index, (_, item)) in self.active.iter().enumerate() {
            let is_twin = |other: &usize, role: &str, taken: &HashSet<usize>| {
                let response = self.active.get(*other);
                response.is_some_and(|(_, entry)| entry.is_message_of(role))
                    && !taken.contains(other)
            };
            let twin = if item.is("item", "AgentMessage") {
                Some(index + 1).filter(|next| is_twin(next, "assistant", &duplicates))
            } else if item.is("item", "UserMessage") {
                (index.saturating_sub(2)..index)
                    .rev()
                    .find(|previous| is_twin(previous, "user", &duplicates))
            } else {
                None
            };
            let Some(twin) = twin else {
                continue;
            };
            let response = &self.active[twin].1;
            let item_texts = item.texts()?;
            let response_texts = response.texts()?;
            let mut rest = response_texts.iter();
            let is_ordered_part = item_texts
                .iter()
                .all(|text| rest.any(|other| other == text));
            if !is_ordered_part && item_texts.concat() != response_texts.concat() {
                return Err(Error::source(
                    "DUPLICATE_CONFLICT",
                    format!(
                        "lines {} and {} record one message with different texts",
                        item.row.line, response.row.line
                    ),
                ));
            }
            duplicates.insert(twin);
        }
        Ok(duplicates)
    }
}

fn ambiguous() -> Error {
    Error::selection(
        "AMBIGUOUS_SESSION",
        "the source files do not form one Codex session",
    )
}
