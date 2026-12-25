use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use ruzstd::decoding::StreamingDecoder;

use super::Record;
use crate::adapters::antigravity;
use crate::adapters::{claude, codex};
use crate::cli::Provider;
use crate::model::SessionHead;

const CHUNK: usize = 64 * 1024;

pub(super) fn head(provider: Provider, path: &Path) -> Option<SessionHead> {
    let mut size = CHUNK;
    loop {
        let (bytes, is_whole) = read_start(path, size).ok()?;
        let mut records = Vec::new();
        for line in bytes.split_inclusive(|byte| *byte == b'\n') {
            match serde_json::from_slice::<Record>(line) {
                Ok(record) if is_whole || line.ends_with(b"\n") => records.push(record),
                Err(_) if line.ends_with(b"\n") => return None,
                _ => {}
            }
        }
        let head = match provider {
            Provider::Codex => codex::head(&records),
            _ => claude::head(&records, is_whole),
        };
        if head.is_some() || is_whole {
            return head;
        }
        size *= 4;
    }
}

pub(super) fn last_time(provider: Provider, path: &Path) -> Option<String> {
    let recorded_time = match provider {
        Provider::Claude => claude::recorded_time,
        Provider::Codex => codex::recorded_time,
        Provider::Antigravity => antigravity::recorded_time,
    };
    let mut size = CHUNK;
    loop {
        let (bytes, is_whole) = read_end(path, size).ok()?;
        let lines = bytes.split_inclusive(|byte| *byte == b'\n');
        let complete = lines.skip(usize::from(!is_whole)).collect::<Vec<_>>();
        for line in complete.into_iter().rev() {
            match serde_json::from_slice::<Record>(line) {
                Ok(record) => {
                    if let Some(time) = recorded_time(&record) {
                        return instant(time).map(|_| time.to_owned());
                    }
                }
                Err(_) if line.ends_with(b"\n") => return None,
                Err(_) => {}
            }
        }
        if is_whole {
            return None;
        }
        size *= 4;
    }
}

fn is_compressed(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "zst")
}

fn read_start(path: &Path, size: usize) -> io::Result<(Vec<u8>, bool)> {
    let mut start = Vec::new();
    let is_whole = read_chunks(path, |chunk| {
        start.extend_from_slice(chunk);
        start.len() < size
    })?;
    Ok((start, is_whole))
}

fn read_end(path: &Path, size: usize) -> io::Result<(Vec<u8>, bool)> {
    let mut end = Vec::new();
    if !is_compressed(path) {
        let mut file = File::open(path)?;
        let length = file.metadata()?.len();
        let position = length.saturating_sub(size as u64);
        file.seek(SeekFrom::Start(position))?;
        file.take(length - position).read_to_end(&mut end)?;
        return Ok((end, position == 0));
    }

    let mut is_whole = true;
    read_chunks(path, |chunk| {
        end.extend_from_slice(chunk);
        if end.len() > size * 2 {
            end.drain(..end.len() - size);
            is_whole = false;
        }
        true
    })?;
    Ok((end, is_whole))
}

fn read_chunks(path: &Path, mut wants_more: impl FnMut(&[u8]) -> bool) -> io::Result<bool> {
    let mut source = BufReader::with_capacity(CHUNK, File::open(path)?);
    let mut buffer = vec![0; CHUNK];
    if !is_compressed(path) {
        return read_all(&mut source, &mut buffer, &mut wants_more);
    }
    while !source.fill_buf()?.is_empty() {
        let mut frame = StreamingDecoder::new(&mut source).map_err(io::Error::other)?;
        if !read_all(&mut frame, &mut buffer, &mut wants_more)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn read_all(
    source: &mut impl Read,
    buffer: &mut [u8],
    wants_more: &mut impl FnMut(&[u8]) -> bool,
) -> io::Result<bool> {
    loop {
        let length = source.read(buffer)?;
        if length == 0 {
            return Ok(true);
        }
        if !wants_more(&buffer[..length]) {
            return Ok(false);
        }
    }
}

pub(super) fn instant(time: &str) -> Option<(i64, u32)> {
    static TIME: LazyLock<Regex> = LazyLock::new(|| {
        let date = r"^([0-9]{4})-([0-9]{2})-([0-9]{2})T([0-9]{2}):([0-9]{2}):([0-9]{2})";
        let rest = r"(?:\.([0-9]{1,9}))?(?:Z|([+-][0-9]{2}):([0-9]{2}))$";
        Regex::new(&format!("{date}{rest}")).expect("the time pattern compiles")
    });
    let parts = TIME.captures(time)?;
    let number = |index: usize| -> i64 {
        let part = parts.get(index).map_or("0", |part| part.as_str());
        part.parse().unwrap_or_default()
    };
    let (year, month, day) = (number(1), number(2), number(3));
    let (hour, minute, second) = (number(4), number(5), number(6));
    let is_valid = (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour < 24
        && minute < 60
        && second <= 60;
    if !is_valid {
        return None;
    }

    let shifted_year = if month > 2 { year } else { year - 1 };
    let shifted_month = (month + 9) % 12;
    let leap_days = shifted_year / 4 - shifted_year / 100 + shifted_year / 400;
    let days = shifted_year * 365 + leap_days + (shifted_month * 153 + 2) / 5 + day;
    let is_negative = parts
        .get(8)
        .is_some_and(|hours| hours.as_str().starts_with('-'));
    let offset_minutes = if is_negative { -number(9) } else { number(9) };
    let offset = number(8) * 3600 + offset_minutes * 60;
    let fraction = parts.get(7).map_or("0", |part| part.as_str());
    let nanoseconds = format!("{fraction:0<9}").parse().ok()?;
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset;
    Some((seconds, nanoseconds))
}
