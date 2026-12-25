mod jsonl;
#[cfg(test)]
mod tests;

use std::fs::{self, File, Metadata};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom, Take};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use ruzstd::decoding::StreamingDecoder;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::model::Error;

use jsonl::parse_row;

const BUFFER_SIZE: usize = 64 * 1024;
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

#[derive(Debug)]
pub struct Snapshot {
    pub compression: Option<&'static str>,
    pub bytes_read: u64,
    pub rows: Vec<Row>,
    pub dropped: Option<DroppedLine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DroppedLine {
    pub line: u64,
    pub bytes: u64,
}

#[derive(Debug)]
pub struct Row {
    pub line: u64,
    pub value: Map<String, Value>,
    lossy_numbers: Vec<String>,
}

impl Row {
    pub fn loses_precision(&self, pointer: &str) -> bool {
        self.lossy_numbers.iter().any(|lossy| {
            lossy
                .strip_prefix(pointer)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    }
}

pub fn read_source(path: &Path, allow_partial: bool) -> Result<Snapshot, Error> {
    read_source_with(path, allow_partial, || {})
}

pub(crate) fn read_source_with(
    path: &Path,
    allow_partial: bool,
    before_check: impl FnOnce(),
) -> Result<Snapshot, Error> {
    let is_file = fs::metadata(path).map_err(|_| unreadable())?.is_file();
    if !is_file {
        return Err(unreadable());
    }
    let file = File::open(path).map_err(|_| unreadable())?;
    let opened = file.metadata().map_err(|_| unreadable())?;
    let boundary = opened.len();

    let mut stored = StoredRange::buffered(&file, boundary);
    let mut head = Vec::new();
    stored
        .by_ref()
        .take(ZSTD_MAGIC.len() as u64)
        .read_to_end(&mut head)
        .map_err(|_| unreadable())?;
    let has_zstd_name = path.extension().is_some_and(|extension| extension == "zst");
    let is_zstd = has_zstd_name || head == ZSTD_MAGIC;

    let mut rows = RowReader::new(allow_partial);
    let mut source = head.chain(stored.by_ref());
    let text_read = if is_zstd {
        read_frames(&mut source, &mut rows)
    } else {
        rows.read(&mut source)
    };
    let rest_read = io::copy(&mut source, &mut io::sink());
    let stored = stored.into_inner();
    if stored.has_failed || rest_read.is_err() {
        return Err(unreadable());
    }
    if stored.bytes.limit() > 0 {
        return Err(changed());
    }

    before_check();

    if !range_is_unchanged(&file, boundary, stored.digest)? {
        return Err(changed());
    }
    let current = fs::metadata(path).map_err(|_| changed())?;
    if !is_same_file(&opened, &current) || current.len() < boundary {
        return Err(changed());
    }
    text_read.map_err(|_| damaged())?;
    let (rows, dropped) = rows.finish()?;
    Ok(Snapshot {
        compression: is_zstd.then_some("zstd"),
        bytes_read: boundary,
        rows,
        dropped,
    })
}

struct StoredRange<'a> {
    bytes: Take<&'a File>,
    digest: Sha256,
    has_failed: bool,
}

impl<'a> StoredRange<'a> {
    fn buffered(file: &'a File, boundary: u64) -> BufReader<Self> {
        let range = Self {
            bytes: file.take(boundary),
            digest: Sha256::new(),
            has_failed: false,
        };
        BufReader::with_capacity(BUFFER_SIZE, range)
    }
}

impl Read for StoredRange<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.bytes.read(buffer);
        match &read {
            Ok(count) => self.digest.update(&buffer[..*count]),
            Err(error) => self.has_failed |= error.kind() != ErrorKind::Interrupted,
        }
        read
    }
}

fn range_is_unchanged(mut file: &File, boundary: u64, expected: Sha256) -> Result<bool, Error> {
    file.seek(SeekFrom::Start(0)).map_err(|_| unreadable())?;
    let mut range = StoredRange::buffered(file, boundary);
    let is_read = io::copy(&mut range, &mut io::sink()).is_ok();
    Ok(is_read && range.into_inner().digest.finalize() == expected.finalize())
}

fn read_frames(stored: &mut impl BufRead, rows: &mut RowReader) -> io::Result<()> {
    while !stored.fill_buf()?.is_empty() {
        let mut frame = StreamingDecoder::new(&mut *stored).map_err(io::Error::other)?;
        rows.read(&mut BufReader::with_capacity(BUFFER_SIZE, &mut frame))?;
        let recorded = frame.decoder.get_checksum_from_data();
        if recorded.is_some() && recorded != frame.decoder.get_calculated_checksum() {
            return Err(io::Error::other("the frame checksum differs"));
        }
    }
    Ok(())
}

fn is_same_file(left: &Metadata, right: &Metadata) -> bool {
    left.dev() == right.dev() && left.ino() == right.ino()
}

struct RowReader {
    allow_partial: bool,
    line: u64,
    pending: Vec<u8>,
    rows: Vec<Row>,
    dropped: Option<DroppedLine>,
    failure: Option<Error>,
}

impl RowReader {
    fn new(allow_partial: bool) -> Self {
        Self {
            allow_partial,
            line: 0,
            pending: Vec::new(),
            rows: Vec::new(),
            dropped: None,
            failure: None,
        }
    }

    fn read(&mut self, text: &mut impl BufRead) -> io::Result<()> {
        while self.failure.is_none() {
            if text.read_until(b'\n', &mut self.pending)? == 0 {
                return Ok(());
            }
            if self.pending.ends_with(b"\n") {
                self.end_line();
            }
        }
        io::copy(text, &mut io::sink())?;
        Ok(())
    }

    fn end_line(&mut self) {
        self.line += 1;
        match parse_row(&self.pending, self.line, self.allow_partial) {
            Ok(Some(row)) => self.rows.push(row),
            Ok(None) => {
                self.dropped = Some(DroppedLine {
                    line: self.line,
                    bytes: self.pending.len() as u64,
                });
            }
            Err(error) => self.failure = Some(error),
        }
        self.pending.clear();
    }

    fn finish(mut self) -> Result<(Vec<Row>, Option<DroppedLine>), Error> {
        if !self.pending.is_empty() {
            self.end_line();
        }
        if let Some(error) = self.failure {
            return Err(error);
        }
        if self.rows.is_empty() {
            return Err(Error::source("EMPTY_SOURCE", "the source has no record"));
        }
        Ok((self.rows, self.dropped))
    }
}

fn unreadable() -> Error {
    Error::source(
        "SOURCE_UNREADABLE",
        "the source is not a readable regular file",
    )
}

fn damaged() -> Error {
    Error::source(
        "DAMAGED_COMPRESSION",
        "the zstd data is damaged or incomplete",
    )
}

fn changed() -> Error {
    Error::source("SOURCE_CHANGED", "the source changed while it was read")
}

pub(crate) fn invalid_record(line: u64) -> Error {
    Error::source(
        "INVALID_RECORD",
        format!("line {line} is not a valid record"),
    )
}
