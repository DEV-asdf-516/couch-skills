use clap::ValueEnum;
use serde_json::{Map, Value, json};

use super::budget::part_head;
use super::{EVENTS, MANIFEST_NAME, MANIFEST_VERSION, text_of};
use crate::encode::{decode_document, decode_json, encode_toon, verify_failed};
use crate::model::Error;
use crate::output::{OutputFile, sha256};
use crate::tokens::Tokenizer;

pub fn restore(files: &[OutputFile]) -> Result<Value, Error> {
    let file = |name: &str| files.iter().find(|file| file.name == name);
    let manifest = file(MANIFEST_NAME).ok_or_else(verify_failed)?;
    let manifest = decode_json(text_of(&manifest.bytes)?)?;
    if manifest["manifest_version"] != MANIFEST_VERSION {
        return Err(verify_failed());
    }
    let head = manifest["document"].as_object().ok_or_else(verify_failed)?;
    let mut document = head.clone();
    let entries = manifest["parts"].as_array().ok_or_else(verify_failed)?;
    if entries.len() + 1 != files.len() {
        return Err(verify_failed());
    }

    let mut events: Vec<Value> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let name = entry["file"].as_str().ok_or_else(verify_failed)?;
        let file = file(name).ok_or_else(verify_failed)?;
        if entry["sha256"] != sha256(&file.bytes) {
            return Err(verify_failed());
        }
        let Value::Object(mut part) = decode_document(text_of(&file.bytes)?)? else {
            return Err(verify_failed());
        };
        let Some(Value::Array(part_events)) = part.shift_remove(EVENTS) else {
            return Err(verify_failed());
        };
        let expected_entry = part_entry(file, &part_events, &entry["tokens"]);
        if part != part_head(head, index + 1) || *entry != expected_entry {
            return Err(verify_failed());
        }
        events.extend(part_events);
    }
    document.insert(EVENTS.to_owned(), Value::Array(events));

    let document = Value::Object(document);
    let document_sha256 = sha256(encode_toon(&document)?.as_bytes());
    let (tokenizer, budget) = (&manifest["tokenizer"], &manifest["token_budget"]);
    if manifest != manifest_of(tokenizer, budget, &document_sha256, head, entries) {
        return Err(verify_failed());
    }
    Ok(document)
}

pub(crate) fn check_unchanged(files: &[OutputFile]) -> Result<(), Error> {
    restore(files)?;
    let file = |name: &str| files.iter().find(|file| file.name == name);
    let manifest = file(MANIFEST_NAME).ok_or_else(verify_failed)?;
    let manifest = decode_json(text_of(&manifest.bytes)?)?;
    let tokenizer = manifest["tokenizer"].as_str().ok_or_else(verify_failed)?;
    let tokenizer = Tokenizer::from_str(tokenizer, false).map_err(|_| verify_failed())?;
    let budget = manifest["token_budget"]
        .as_u64()
        .ok_or_else(verify_failed)?;
    for entry in manifest["parts"].as_array().ok_or_else(verify_failed)? {
        let part = entry["file"].as_str().and_then(file);
        let part = part.ok_or_else(verify_failed)?;
        let tokens = tokenizer.count(text_of(&part.bytes)?) as u64;
        if entry["tokens"] != tokens || tokens > budget {
            return Err(verify_failed());
        }
    }
    Ok(())
}

pub(super) fn part_entry(file: &OutputFile, events: &[Value], tokens: &Value) -> Value {
    let format = match file.name.rsplit_once('.') {
        Some((_, "txt")) => "hybrid",
        Some((_, extension)) => extension,
        None => "",
    };
    let first = events.first().unwrap_or(&Value::Null);
    let last = events.last().unwrap_or(&Value::Null);
    json!({
        "file": file.name,
        "format": format,
        "seq_from": first["seq"],
        "seq_to": last["seq"],
        "turn_id_from": first["turn_id"],
        "turn_id_to": last["turn_id"],
        "tokens": tokens,
        "sha256": sha256(&file.bytes),
    })
}

pub(super) fn manifest_of(
    tokenizer: &Value,
    budget: &Value,
    document_sha256: &str,
    fields: &Map<String, Value>,
    entries: &[Value],
) -> Value {
    let head: Map<String, Value> = fields
        .iter()
        .filter(|(name, _)| *name != EVENTS)
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    json!({
        "manifest_version": MANIFEST_VERSION,
        "tokenizer": tokenizer,
        "token_budget": budget,
        "document_sha256": document_sha256,
        "document": head,
        "parts": entries,
    })
}

pub fn is_output_name(name: &str) -> bool {
    if name == MANIFEST_NAME {
        return true;
    }
    let numbered = name.strip_prefix("part-");
    numbered
        .and_then(|rest| rest.split_once('.'))
        .is_some_and(|(number, extension)| {
            number.len() >= 4
                && number.bytes().all(|byte| byte.is_ascii_digit())
                && matches!(extension, "toon" | "json" | "txt")
        })
}
