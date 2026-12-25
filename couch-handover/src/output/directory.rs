use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::{
    FileIdentity, already_exists, check_target, not_verified, rename_failed, sha256,
    temporary_directory, write_failed,
};
use crate::model::Error;
use crate::partition;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ExistingDirectory {
    identity: FileIdentity,
    hashes: BTreeMap<String, String>,
    has_other_files: bool,
}

pub fn write_directory(
    files: &[OutputFile],
    target: &Path,
    force: bool,
    sources: &[FileIdentity],
) -> Result<(), Error> {
    let without_final_slash: PathBuf = target.components().collect();
    let target = without_final_slash.as_path();
    let existing = check_directory(target, sources)?;
    if let Some(existing) = &existing {
        if holds_all(existing, files) {
            return Ok(());
        }
        if existing.has_other_files {
            return Err(Error::output(
                "OUTPUT_HAS_OTHER_FILES",
                "the output directory holds files that are not parts; --force does not replace it",
            ));
        }
        if !existing.hashes.is_empty() {
            check_export(target, existing)?;
            if !force {
                return Err(already_exists());
            }
        }
    }

    let new = temporary_directory(target)?;
    for file in files {
        write_new_file(&new.path().join(&file.name), &file.bytes)?;
    }
    match existing.filter(|existing| !existing.hashes.is_empty()) {
        Some(existing) => replace_directory(new, target, sources, &existing),
        None => move_directory(new, target),
    }
}

fn move_directory(mut new: TempDir, target: &Path) -> Result<(), Error> {
    fs::rename(new.path(), target).map_err(|error| rename_failed(&error))?;
    new.disable_cleanup(true);
    Ok(())
}

pub(super) fn replace_directory(
    new: TempDir,
    target: &Path,
    sources: &[FileIdentity],
    checked: &ExistingDirectory,
) -> Result<(), Error> {
    let mut retired = temporary_directory(target)?;
    let old = retired.path().join("old");
    fs::rename(target, &old).map_err(|_| write_failed())?;
    let replaced = match check_directory(&old, sources) {
        Ok(Some(current)) if current == *checked => move_directory(new, target),
        Ok(_) => Err(already_exists()),
        Err(error) => Err(error),
    };
    if replaced.is_err() && fs::rename(&old, target).is_err() {
        retired.disable_cleanup(true);
    }
    replaced
}

pub(super) fn check_directory(
    target: &Path,
    sources: &[FileIdentity],
) -> Result<Option<ExistingDirectory>, Error> {
    let metadata = match fs::symlink_metadata(target) {
        Ok(metadata) if metadata.is_dir() => metadata,
        Ok(_) => {
            return Err(Error::output(
                "OUTPUT_NOT_REGULAR",
                "the output path is a symlink or not a directory",
            ));
        }
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(write_failed()),
    };
    let mut existing = ExistingDirectory {
        identity: FileIdentity::of(&metadata),
        hashes: BTreeMap::new(),
        has_other_files: false,
    };
    for entry in fs::read_dir(target).map_err(|_| write_failed())? {
        let entry = entry.map_err(|_| write_failed())?;
        match entry.file_name().into_string() {
            Ok(name) if partition::is_output_name(&name) => {
                check_target(&entry.path(), sources)?;
                let bytes = fs::read(entry.path()).map_err(|_| write_failed())?;
                existing.hashes.insert(name, sha256(&bytes));
            }
            _ => existing.has_other_files = true,
        }
    }
    Ok(Some(existing))
}

fn holds_all(existing: &ExistingDirectory, files: &[OutputFile]) -> bool {
    existing.hashes.len() == files.len()
        && files
            .iter()
            .all(|file| existing.hashes.get(&file.name) == Some(&sha256(&file.bytes)))
}

pub(super) fn check_export(directory: &Path, existing: &ExistingDirectory) -> Result<(), Error> {
    let mut files = Vec::new();
    for (name, hash) in &existing.hashes {
        let bytes = fs::read(directory.join(name)).map_err(|_| write_failed())?;
        if sha256(&bytes) != *hash {
            return Err(already_exists());
        }
        files.push(OutputFile {
            name: name.clone(),
            bytes,
        });
    }
    partition::check_unchanged(&files).map_err(|_| not_verified())
}

fn write_new_file(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_all()))
        .map_err(|_| write_failed())
}
