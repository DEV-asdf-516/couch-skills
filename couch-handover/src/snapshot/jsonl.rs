use std::ops::Range;

use serde_json::Value;

use super::{Row, invalid_record};
use crate::adapters;
use crate::model::Error;

pub(super) const PARSER_DEPTH_LIMIT: usize = 127;

pub(super) fn parse_row(raw: &[u8], line: u64, allow_partial: bool) -> Result<Option<Row>, Error> {
    let terminated = raw.ends_with(b"\n");
    let text = raw.strip_suffix(b"\n").unwrap_or(raw);
    let scan = scan_line(text);

    let Some(value) = parse_line(text, &scan) else {
        if scan.depth > PARSER_DEPTH_LIMIT && scan.closed {
            return Err(Error::document(
                "DEPTH_EXCEEDED",
                format!("line {line} is nested deeper than {PARSER_DEPTH_LIMIT} levels"),
            ));
        }
        if terminated {
            return Err(invalid_record(line));
        }
        if !allow_partial {
            return Err(Error::source(
                "PARTIAL_LAST_LINE",
                format!(
                    "line {line} is incomplete, {} bytes; --allow-partial drops it",
                    raw.len()
                ),
            ));
        }
        return Ok(None);
    };
    let Value::Object(mut value) = value else {
        return Err(invalid_record(line));
    };
    adapters::release_bodies(&mut value);
    Ok(Some(Row {
        line,
        value,
        lossy_numbers: scan.lossy.into_iter().map(|lossy| lossy.pointer).collect(),
    }))
}

fn parse_line(text: &[u8], scan: &LineScan) -> Option<Value> {
    if scan.lossy.iter().all(|lossy| !lossy.overflows) {
        return serde_json::from_slice(text).ok();
    }
    let mut finite = text.to_vec();
    for lossy in scan.lossy.iter().filter(|lossy| lossy.overflows) {
        finite[lossy.range.clone()].fill(b' ');
        finite[lossy.range.start] = b'0';
    }
    serde_json::from_slice(&finite).ok()
}

struct LineScan {
    depth: usize,
    closed: bool,
    lossy: Vec<LossyNumber>,
}

struct LossyNumber {
    pointer: String,
    range: Range<usize>,
    overflows: bool,
}

enum Container {
    Object {
        key: Range<usize>,
        expects_key: bool,
    },
    Array {
        index: usize,
    },
}

fn scan_line(text: &[u8]) -> LineScan {
    let mut open: Vec<Container> = Vec::new();
    let mut depth = 0;
    let mut lossy = Vec::new();
    let mut position = 0;
    while position < text.len() {
        let start = position;
        position += 1;
        match text[start] {
            b'"' => {
                position = string_end(text, position);
                if let Some(Container::Object {
                    key,
                    expects_key: true,
                }) = open.last_mut()
                {
                    *key = start..position;
                }
            }
            b'{' => open.push(Container::Object {
                key: 0..0,
                expects_key: true,
            }),
            b'[' => open.push(Container::Array { index: 0 }),
            b'}' | b']' => {
                open.pop();
            }
            b':' => {
                if let Some(Container::Object { expects_key, .. }) = open.last_mut() {
                    *expects_key = false;
                }
            }
            b',' => match open.last_mut() {
                Some(Container::Object { expects_key, .. }) => *expects_key = true,
                Some(Container::Array { index }) => *index += 1,
                None => {}
            },
            b'-' | b'0'..=b'9' => {
                while position < text.len()
                    && matches!(
                        text[position],
                        b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'
                    )
                {
                    position += 1;
                }
                let token = std::str::from_utf8(&text[start..position]).unwrap_or_default();
                if !is_kept_exactly(token) {
                    lossy.push(LossyNumber {
                        pointer: pointer_of(text, &open),
                        range: start..position,
                        overflows: token.parse::<f64>().is_ok_and(f64::is_infinite),
                    });
                }
            }
            _ => {}
        }
        depth = depth.max(open.len());
    }
    LineScan {
        depth,
        closed: open.is_empty(),
        lossy,
    }
}

fn string_end(text: &[u8], mut position: usize) -> usize {
    while position < text.len() {
        match text[position] {
            b'"' => return position + 1,
            b'\\' => position += 2,
            _ => position += 1,
        }
    }
    text.len()
}

fn pointer_of(text: &[u8], open: &[Container]) -> String {
    let mut pointer = String::new();
    for container in open {
        pointer.push('/');
        match container {
            Container::Array { index } => pointer.push_str(&index.to_string()),
            Container::Object { key, .. } => {
                let key: String = serde_json::from_slice(&text[key.clone()]).unwrap_or_default();
                pointer.push_str(&key.replace('~', "~0").replace('/', "~1"));
            }
        }
    }
    pointer
}

pub(super) fn is_kept_exactly(token: &str) -> bool {
    if token.parse::<i64>().is_ok() || token.parse::<u64>().is_ok() {
        return true;
    }
    let Ok(float) = token.parse::<f64>() else {
        return true;
    };
    float.is_finite() && decimal_value(token) == decimal_value(&format!("{float:e}"))
}

fn decimal_value(token: &str) -> Option<(bool, String, i64)> {
    let (negative, unsigned) = match token.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, token),
    };
    let (mantissa, exponent) = unsigned.split_once(['e', 'E']).unwrap_or((unsigned, "0"));
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{whole}{fraction}");
    let significant = digits.trim_start_matches('0');
    let trimmed = significant.trim_end_matches('0');
    if trimmed.is_empty() {
        return Some((false, String::new(), 0));
    }
    let exponent = exponent.parse::<i64>().ok()?;
    let removed_zeros = (significant.len() - trimmed.len()) as i64;
    let scale = exponent
        .checked_sub(fraction.len() as i64)?
        .checked_add(removed_zeros)?;
    Some((negative, trimmed.to_owned(), scale))
}
