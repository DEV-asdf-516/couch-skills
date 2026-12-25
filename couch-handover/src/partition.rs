mod budget;
mod manifest;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fmt;

use serde_json::{Value, json};

use crate::encode::{encode_toon, identical, normalize_numbers, verify_failed};
use crate::model::{Error, Event};
use crate::output::{OutputFile, sha256};
use crate::tokens::Tokenizer;

use budget::Splitter;
pub(crate) use manifest::check_unchanged;
pub use manifest::{is_output_name, restore};
use manifest::{manifest_of, part_entry};

pub const MANIFEST_VERSION: u32 = 1;
pub const MANIFEST_NAME: &str = "manifest.json";
const EVENTS: &str = "events";
const REPEATED_FIELDS: [&str; 3] = ["schema_version", "provider", "root_session_id"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Boundary {
    Event,
    ToolGroup,
    Turn,
}

#[derive(Debug)]
pub struct Partition {
    pub files: Vec<OutputFile>,
    pub manifest_sha256: String,
    pub summary: Summary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    pub parts: usize,
    pub tokenizer: Tokenizer,
    pub total_tokens: usize,
    pub largest_tokens: usize,
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({} tokens: total {}, largest {})",
            self.parts,
            self.tokenizer.name(),
            self.total_tokens,
            self.largest_tokens
        )
    }
}

pub fn boundaries(events: &[Event]) -> Vec<Boundary> {
    let key_of = |event: &Event| event.call_id.clone().map(|call_id| (event.turn, call_id));
    let mut last_uses = HashMap::new();
    for (index, event) in events.iter().enumerate() {
        if let Some(key) = key_of(event) {
            last_uses.insert(key, index);
        }
    }

    let mut group_end = 0;
    let mut boundaries = Vec::with_capacity(events.len());
    for (index, event) in events.iter().enumerate() {
        let starts_turn = index == 0 || events[index - 1].turn != event.turn;
        boundaries.push(if starts_turn {
            Boundary::Turn
        } else if index > group_end {
            Boundary::ToolGroup
        } else {
            Boundary::Event
        });
        let last_use = key_of(event).and_then(|key| last_uses.get(&key).copied());
        group_end = group_end.max(last_use.unwrap_or(index));
    }
    boundaries
}

pub fn split(
    mut document: Value,
    boundaries: &[Boundary],
    budget: usize,
    tokenizer: Tokenizer,
) -> Result<Partition, Error> {
    normalize_numbers(&mut document);
    let document_sha256 = sha256(encode_toon(&document)?.as_bytes());
    let fields = document.as_object().ok_or_else(verify_failed)?;
    let splitter = Splitter::new(fields, boundaries, budget, tokenizer)?;

    let mut files = Vec::new();
    let mut entries = Vec::new();
    let mut summary = Summary {
        parts: 0,
        tokenizer,
        total_tokens: 0,
        largest_tokens: 0,
    };
    let mut start = 0;
    loop {
        summary.parts += 1;
        let (end, part) = splitter.next_part(summary.parts, start)?;
        let name = format!("part-{:04}.{}", summary.parts, part.extension);
        let bytes = part.text.into_bytes();
        let tokens = part.choice.chosen_tokens();
        summary.total_tokens += tokens;
        summary.largest_tokens = summary.largest_tokens.max(tokens);

        let file = OutputFile { name, bytes };
        let events = &splitter.events[start..end];
        entries.push(part_entry(&file, events, &json!(tokens)));
        files.push(file);
        start = end;
        if start == splitter.events.len() {
            break;
        }
    }

    let tokenizer = json!(tokenizer.name());
    let manifest = manifest_of(
        &tokenizer,
        &json!(budget),
        &document_sha256,
        fields,
        &entries,
    );
    let bytes = format!("{manifest:#}\n").into_bytes();
    let manifest_sha256 = sha256(&bytes);
    files.push(OutputFile {
        name: MANIFEST_NAME.to_owned(),
        bytes,
    });

    if !identical(&document, &restore(&files)?) {
        return Err(verify_failed());
    }
    Ok(Partition {
        files,
        manifest_sha256,
        summary,
    })
}

fn text_of(bytes: &[u8]) -> Result<&str, Error> {
    std::str::from_utf8(bytes).map_err(|_| verify_failed())
}
