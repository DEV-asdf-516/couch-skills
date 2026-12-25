use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use super::super::{MAPPED, Rule, UnknownTypes, text};
use crate::model::Error;
use crate::snapshot::{Row, invalid_record};

const HOST: Rule = Some("host_injected");

pub(super) const KNOWN_TYPES: &[(&str, &str, Rule)] = &[
    ("record", "USER_INPUT", MAPPED),
    ("record", "PLANNER_RESPONSE", MAPPED),
    ("record", "GENERIC", MAPPED),
    ("record", "ERROR_MESSAGE", MAPPED),
    ("record", "SYSTEM_MESSAGE", HOST),
    ("USER_INPUT", "USER_EXPLICIT", MAPPED),
    ("PLANNER_RESPONSE", "MODEL", MAPPED),
    ("GENERIC", "MODEL", MAPPED),
    ("ERROR_MESSAGE", "SYSTEM", MAPPED),
    ("SYSTEM_MESSAGE", "SYSTEM", HOST),
    ("SYSTEM_MESSAGE", "SYSTEM_SDK", HOST),
    ("status", "DONE", MAPPED),
    ("status", "ERROR", MAPPED),
    ("status", "RUNNING", MAPPED),
    ("element", "USER_REQUEST", MAPPED),
    ("element", "ADDITIONAL_METADATA", HOST),
    ("element", "USER_SETTINGS_CHANGE", HOST),
];

pub(super) static RULES: LazyLock<HashMap<(&str, &str), Rule>> = LazyLock::new(|| {
    KNOWN_TYPES
        .iter()
        .map(|(place, name, rule)| ((*place, *name), *rule))
        .collect()
});

static CUT_MARK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("<truncated [0-9]+ bytes>").expect("the cut mark compiles"));

pub(super) fn classify(row: &Row) -> Result<&'static str, (&'static str, Option<&str>)> {
    let name = text(&row.value, "type");
    let known = KNOWN_TYPES
        .iter()
        .find(|(place, known, _)| *place == "record" && Some(*known) == name);
    let Some(&(_, record, _)) = known else {
        return Err(("record", name));
    };
    for (place, key) in [(record, "source"), ("status", "status")] {
        let name = text(&row.value, key);
        if !RULES.contains_key(&(place, name.unwrap_or_default())) {
            return Err((place, name));
        }
    }
    Ok(record)
}

pub(super) fn find_unknown_types(row: &Row, unknown: &mut UnknownTypes) -> Result<(), Error> {
    match classify(row) {
        Err((place, name)) => unknown.add(place, name, row.line),
        Ok("USER_INPUT") => {
            for element in elements(row)? {
                if !RULES.contains_key(&("element", element.name)) {
                    unknown.add("element", Some(element.name), row.line);
                }
            }
        }
        Ok(_) => {}
    }
    Ok(())
}

pub(super) struct Element<'a> {
    pub(super) name: &'a str,
    pub(super) body: &'a str,
}

pub(super) fn elements(row: &Row) -> Result<Vec<Element<'_>>, Error> {
    let content = text(&row.value, "content");
    let found = content.and_then(|content| {
        if cut_fields(row).any(|field| field == "content") {
            cut_elements(content)
        } else {
            complete_elements(content)
        }
    });
    found.ok_or_else(|| invalid_record(row.line))
}

fn complete_elements(content: &str) -> Option<Vec<Element<'_>>> {
    let mut elements = Vec::new();
    let mut rest = content.trim_start();
    while !rest.is_empty() {
        let (name, after) = rest.strip_prefix('<')?.split_once('>')?;
        let end = format!("</{name}>");
        let (body, tail) = if name == "USER_REQUEST" {
            after.rsplit_once(&end)?
        } else {
            after.split_once(&end)?
        };
        elements.push(Element { name, body });
        rest = tail.trim_start();
    }
    let has_one = |name: &str| elements.iter().filter(|found| found.name == name).count() == 1;
    (has_one("USER_REQUEST") && has_one("ADDITIONAL_METADATA")).then_some(elements)
}

fn cut_elements(content: &str) -> Option<Vec<Element<'_>>> {
    let after = content.strip_prefix("<USER_REQUEST>")?;
    let (request, rest) = match after.rsplit_once("</USER_REQUEST>") {
        Some(parts) => parts,
        None => after.split_at(CUT_MARK.find_iter(after).last()?.end()),
    };
    let element = |name, body| Element { name, body };
    Some(vec![
        element("USER_REQUEST", request),
        element("ADDITIONAL_METADATA", rest),
    ])
}

pub(super) fn cut_fields(row: &Row) -> impl Iterator<Item = &Value> {
    let fields = row.value.get("truncated_fields").and_then(Value::as_array);
    fields.into_iter().flatten()
}

pub(super) fn step_index(row: &Row) -> Result<u64, Error> {
    let step = row.value.get("step_index").and_then(Value::as_u64);
    step.ok_or_else(|| invalid_record(row.line))
}

pub(super) fn tool_calls(row: &Row) -> Result<Vec<&Map<String, Value>>, Error> {
    match row.value.get("tool_calls") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(calls) => calls
            .as_array()
            .and_then(|calls| calls.iter().map(Value::as_object).collect())
            .ok_or_else(|| invalid_record(row.line)),
    }
}

pub(super) fn call_id(row: &Row, position: usize) -> Result<String, Error> {
    Ok(format!("step-{}:call-{position}", step_index(row)?))
}
