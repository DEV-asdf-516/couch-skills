use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::directory::{check_directory, check_export, replace_directory};
use super::*;
use crate::partition;
use crate::tokens::Tokenizer;

fn names(directory: &Path) -> Vec<String> {
    fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[test]
fn a_target_created_after_the_check_is_not_replaced() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("out.toon");
    assert!(check_target(&target, &[]).unwrap().is_none());
    fs::write(&target, "other").unwrap();

    let error = replace_target(b"document", &target, false, &[], None).unwrap_err();
    assert_eq!(error.code, "OUTPUT_EXISTS");
    assert_eq!(fs::read(&target).unwrap(), b"other");
    assert_eq!(names(directory.path()), ["out.toon"]);
}

#[test]
fn a_target_that_becomes_a_symlink_or_the_source_is_not_replaced_with_force() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::write(&source, "source").unwrap();
    let sources = [FileIdentity::of_source(&source).unwrap()];
    let target = directory.path().join("out.toon");

    symlink(&source, &target).unwrap();
    let error = replace_target(b"document", &target, true, &sources, None).unwrap_err();
    assert_eq!(error.code, "OUTPUT_NOT_REGULAR");

    fs::remove_file(&target).unwrap();
    fs::hard_link(&source, &target).unwrap();
    let error = replace_target(b"document", &target, true, &sources, None).unwrap_err();
    assert_eq!(error.code, "OUTPUT_IS_SOURCE");
    assert_eq!(fs::read(&source).unwrap(), b"source");
    assert_eq!(names(directory.path()).len(), 2);
}

fn export(text: &str) -> Vec<OutputFile> {
    let document = serde_json::json!({"events": [{"seq": 1, "content": text}]});
    let boundaries = [partition::Boundary::Turn];
    let parts = partition::split(document, &boundaries, 1000, Tokenizer::O200kBase);
    parts.unwrap().files
}

#[test]
fn a_directory_swapped_or_edited_after_the_check_is_not_replaced() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("handover");
    let other = directory.path().join("other");
    let files = export("old");
    write_directory(&files, &target, false, &[]).unwrap();
    write_directory(&files, &other, false, &[]).unwrap();
    let checked = check_directory(&target, &[]).unwrap().unwrap();

    for file in &files {
        let path = target.join(&file.name);
        fs::write(&path, "edited").unwrap();
        let new = temporary_directory(&target).unwrap();
        let error = replace_directory(new, &target, &[], &checked).unwrap_err();
        assert_eq!(error.code, "OUTPUT_EXISTS");
        let error = check_export(&target, &checked).unwrap_err();
        assert_eq!(error.code, "OUTPUT_EXISTS");
        assert_eq!(fs::read(&path).unwrap(), b"edited");
        fs::write(&path, &file.bytes).unwrap();
    }

    fs::rename(&target, directory.path().join("moved")).unwrap();
    fs::rename(&other, &target).unwrap();
    let new = temporary_directory(&target).unwrap();
    let error = replace_directory(new, &target, &[], &checked).unwrap_err();
    assert_eq!(error.code, "OUTPUT_EXISTS");
    let kept = fs::read(target.join(&files[0].name)).unwrap();
    assert_eq!(kept, files[0].bytes);

    let mut left = names(directory.path());
    left.sort();
    assert_eq!(left, ["handover", "moved"]);
}
