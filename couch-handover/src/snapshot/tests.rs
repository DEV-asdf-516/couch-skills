use std::fs;
use std::io::Write;

use ruzstd::encoding::{CompressionLevel, compress_to_vec};

use super::jsonl::{PARSER_DEPTH_LIMIT, is_kept_exactly};
use super::*;
use crate::model::Error;

const TWO_ROWS: &[u8] = b"{\"a\":1}\n{\"a\":2}\n";

fn source(bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.jsonl");
    fs::write(&path, bytes).unwrap();
    (dir, path)
}

fn parse_lines(bytes: &[u8], allow_partial: bool) -> Result<Snapshot, Error> {
    let (_dir, path) = source(bytes);
    read_source(&path, allow_partial)
}

fn code(bytes: &[u8], allow_partial: bool) -> &'static str {
    parse_lines(bytes, allow_partial).unwrap_err().code
}

#[test]
fn appended_bytes_are_ignored() {
    let (_dir, path) = source(TWO_ROWS);
    let snapshot = read_source_with(&path, false, || {
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"{\"a\":3}\n{\"broken").unwrap();
    })
    .unwrap();
    assert_eq!(snapshot.rows.len(), 2);
    assert_eq!(snapshot.bytes_read, TWO_ROWS.len() as u64);
}

#[test]
fn replaced_shrunk_edited_and_removed_sources_fail() {
    let (dir, path) = source(TWO_ROWS);
    let replace = || {
        let other = dir.path().join("other.jsonl");
        fs::write(&other, TWO_ROWS).unwrap();
        fs::rename(&other, &path).unwrap();
    };
    assert_eq!(
        read_source_with(&path, false, replace).unwrap_err().code,
        "SOURCE_CHANGED"
    );

    let shrink = || fs::write(&path, &TWO_ROWS[..8]).unwrap();
    assert_eq!(
        read_source_with(&path, false, shrink).unwrap_err().code,
        "SOURCE_CHANGED"
    );

    fs::write(&path, TWO_ROWS).unwrap();
    let edit = || fs::write(&path, b"{\"a\":1}\n{\"a\":9}\n").unwrap();
    assert_eq!(
        read_source_with(&path, true, edit).unwrap_err().code,
        "SOURCE_CHANGED"
    );

    let remove = || fs::remove_file(&path).unwrap();
    assert_eq!(
        read_source_with(&path, false, remove).unwrap_err().code,
        "SOURCE_CHANGED"
    );
}

#[test]
fn a_line_error_does_not_hide_a_changed_or_damaged_source() {
    let broken = b"{\"a\":1}\n{\"a\"\n{\"a\":2}\n";
    let (_dir, path) = source(broken);
    let edit = || fs::write(&path, b"{\"a\":1}\n{\"a\"\n{\"a\":9}\n").unwrap();
    assert_eq!(
        read_source_with(&path, false, edit).unwrap_err().code,
        "SOURCE_CHANGED"
    );

    let frame = compress_to_vec(&broken[..], CompressionLevel::Fastest);
    assert_eq!(code(&frame, false), "INVALID_RECORD");
    let damaged = [&frame[..], b"rest"].concat();
    assert_eq!(code(&damaged, false), "DAMAGED_COMPRESSION");
    assert_eq!(
        code(&frame[..frame.len() - 1], false),
        "DAMAGED_COMPRESSION"
    );

    let (_dir, path) = source(&damaged);
    let edit = || fs::write(&path, vec![0; damaged.len()]).unwrap();
    assert_eq!(
        read_source_with(&path, false, edit).unwrap_err().code,
        "SOURCE_CHANGED"
    );
}

#[test]
fn empty_broken_and_partial_lines_have_their_own_codes() {
    assert_eq!(code(b"", true), "EMPTY_SOURCE");
    assert_eq!(
        code(b"{\"a\":1}\n{\"a\"\n{\"a\":2}\n", true),
        "INVALID_RECORD"
    );
    assert_eq!(code(b"{\"a\":1}\n\n{\"a\":2}\n", true), "INVALID_RECORD");
    assert_eq!(code(b"{\"a\":1}\n[1]\n", true), "INVALID_RECORD");
    assert_eq!(code(b"{\"a\":1}\n{\"a\"", false), "PARTIAL_LAST_LINE");

    let error = parse_lines(b"{\"a\":1}\n{\"secret text\n{}\n", false).unwrap_err();
    assert_eq!(error.message, "line 2 is not a valid record");

    let partial = parse_lines(b"{\"a\":1}\n{\"a\"", true).unwrap();
    assert_eq!(partial.rows.len(), 1);
    assert_eq!(partial.dropped, Some(DroppedLine { line: 2, bytes: 4 }));

    let unterminated = parse_lines(b"{\"a\":1}\n{\"a\":2}", false).unwrap();
    assert_eq!(unterminated.rows.len(), 2);
    assert_eq!(unterminated.dropped, None);
}

#[test]
fn a_source_that_is_not_a_regular_file_fails() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        read_source(dir.path(), false).unwrap_err().code,
        "SOURCE_UNREADABLE"
    );
    let missing = dir.path().join("missing");
    assert_eq!(
        read_source(&missing, false).unwrap_err().code,
        "SOURCE_UNREADABLE"
    );
}

#[test]
fn lines_nested_above_the_parser_limit_fail() {
    let nested = |levels: usize| {
        let arrays = levels - 1;
        format!("{{\"a\":{}{}}}\n", "[".repeat(arrays), "]".repeat(arrays)).into_bytes()
    };
    assert!(parse_lines(&nested(PARSER_DEPTH_LIMIT), false).is_ok());
    assert_eq!(
        code(&nested(PARSER_DEPTH_LIMIT + 1), false),
        "DEPTH_EXCEEDED"
    );
}

#[test]
fn numbers_are_judged_by_their_text() {
    let kept = [
        "0",
        "-0",
        "-0.0",
        "1.0",
        "1e3",
        "0.1",
        "1.50",
        "1e20",
        "100000000000000000000",
        "9223372036854775807",
        "-9223372036854775808",
        "18446744073709551615",
        "0.30000000000000004",
        "1.7976931348623157e308",
        "5e-324",
    ];
    for token in kept {
        assert!(is_kept_exactly(token), "{token}");
    }
    let lost = [
        "18446744073709551616",
        "-9223372036854775809",
        "12345678901234567890123",
        "0.12345678901234567890",
        "9007199254740993.0",
        "1e400",
        "1e-400",
    ];
    for token in lost {
        assert!(!is_kept_exactly(token), "{token}");
    }
}

#[test]
fn lossy_numbers_are_located_by_pointer() {
    let line =
        br#"{"a\/b":[1,{"k":12345678901234567890123}],"s":"99999999999999999999999","z":-12e400}"#;
    let snapshot = parse_lines(line, false).unwrap();
    let row = &snapshot.rows[0];
    assert!(row.loses_precision("/a~1b"));
    assert!(row.loses_precision("/a~1b/1/k"));
    assert!(row.loses_precision("/z"));
    assert!(!row.loses_precision("/a~1b/0"));
    assert!(!row.loses_precision("/s"));
    assert!(!row.loses_precision("/a"));
}
