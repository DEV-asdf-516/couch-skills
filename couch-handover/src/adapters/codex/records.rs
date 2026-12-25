use std::collections::HashMap;

use serde_json::{Map, Value};

use super::super::{is_identifier, text};
use super::entry::Entry;
use super::rules::rule;
use crate::model::{AncestorLink, SessionHead};
use crate::snapshot::Snapshot;

pub fn is_record(record: &Map<String, Value>) -> bool {
    rule("record", text(record, "type")).is_some() && record.contains_key("payload")
}

pub(in crate::adapters) fn release_bodies(record: &mut Map<String, Value>) {
    let Some(payload) = record.get_mut("payload") else {
        return;
    };
    release_images(payload.get_mut("content"));
    release_images(payload.get_mut("output"));
    let Some(item) = payload.get_mut("item") else {
        return;
    };
    release_images(item.get_mut("content"));
    let is_generation = item
        .get("kind")
        .is_some_and(|kind| kind == "image_gen.generation");
    match item.get_mut("result") {
        Some(Value::String(image)) if is_generation => *image = String::new(),
        Some(result) => release_images(result.get_mut("content")),
        None => {}
    }
}

fn release_images(content: Option<&mut Value>) {
    let blocks = content.and_then(Value::as_array_mut);
    for block in blocks.into_iter().flatten() {
        let block_type = block.get("type").and_then(Value::as_str);
        if !matches!(block_type, Some("image" | "input_image")) {
            continue;
        }
        if let Some(Value::String(url)) = block.get_mut("image_url")
            && url.starts_with("data:")
            && let Some(comma) = url.find(',')
        {
            *url = url[..=comma].to_owned();
        }
        if let Some(Value::String(data)) = block.get_mut("data") {
            *data = String::new();
        }
    }
}

pub fn head(records: &[Map<String, Value>]) -> Option<SessionHead> {
    let is_meta = |record: &&Map<String, Value>| text(record, "type") == Some("session_meta");
    let meta = records.iter().find(is_meta)?.get("payload")?.as_object()?;
    let session_id = text(meta, "id").filter(|id| is_identifier(id))?;
    let base = meta.get("history_base").and_then(Value::as_object);
    let source = meta.get("source").and_then(Value::as_object);
    Some(SessionHead {
        session_id: session_id.to_owned(),
        cwd: text(meta, "cwd").map(str::to_owned),
        is_child: source.is_some_and(|source| source.contains_key("subagent")),
        is_rewind: base.and_then(|base| text(base, "thread_id")) == Some(session_id),
    })
}

fn metas(snapshots: &[Snapshot]) -> impl Iterator<Item = (usize, u64, &Map<String, Value>)> {
    let rows = snapshots
        .iter()
        .enumerate()
        .flat_map(|(index, snapshot)| snapshot.rows.iter().map(move |row| (index, row)));
    rows.filter_map(|(index, row)| {
        let is_meta = text(&row.value, "type") == Some("session_meta");
        let payload = row.value.get("payload").filter(|_| is_meta)?;
        Some((index, row.line, payload.as_object()?))
    })
}

pub fn session_id(snapshots: &[Snapshot]) -> Option<String> {
    let (_, _, meta) = metas(snapshots).next()?;
    text(meta, "id").map(str::to_owned)
}

pub fn ancestor(snapshots: &[Snapshot]) -> Option<AncestorLink> {
    let link = |index, line, session_id: &str, end_ordinal| AncestorLink {
        session_id: session_id.to_owned(),
        end_ordinal,
        file_index: index,
        line,
    };
    let bases = metas(snapshots).filter_map(|(index, line, meta)| {
        let base = meta.get("history_base")?.as_object()?;
        let end = base.get("end_ordinal_exclusive")?.as_u64()?;
        Some((
            index,
            line,
            text(base, "thread_id")?,
            text(meta, "id")?,
            end,
        ))
    });
    let bases: Vec<_> = bases.collect();
    let fork = bases.iter().find(|(_, _, base, id, _)| base != id);
    if let Some((index, line, base, _, _)) = fork {
        let end = bases.iter().map(|(_, _, _, _, end)| *end).min();
        return Some(link(*index, *line, base, end));
    }
    metas(snapshots).find_map(|(index, line, meta)| {
        Some(link(index, line, text(meta, "forked_from_id")?, None))
    })
}

pub fn started_agents(snapshots: &[Snapshot]) -> HashMap<String, String> {
    let rows = snapshots.iter().flat_map(|snapshot| &snapshot.rows);
    let entries = rows.filter_map(|row| Entry::of(row).ok());
    entries
        .filter(|entry| entry.is("item", "SubAgentActivity"))
        .filter(|entry| text(entry.body, "kind") == Some("started"))
        .filter_map(|entry| {
            let call_id = text(entry.body, "id")?;
            let thread_id = text(entry.body, "agent_thread_id")?;
            Some((call_id.to_owned(), thread_id.to_owned()))
        })
        .collect()
}

pub fn recorded_cwd(record: &Map<String, Value>) -> Option<&str> {
    let holds_cwd = matches!(text(record, "type"), Some("session_meta" | "turn_context"));
    let payload = record.get("payload").filter(|_| holds_cwd)?;
    text(payload.as_object()?, "cwd")
}

pub fn recorded_time(record: &Map<String, Value>) -> Option<&str> {
    text(record, "timestamp")
}
