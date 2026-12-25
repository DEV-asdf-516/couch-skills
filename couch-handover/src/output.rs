mod clipboard;
mod directory;
#[cfg(test)]
mod tests;

use std::fs::{self, File, Metadata, Permissions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tempfile::TempDir;

use crate::model::{Error, Warning};

pub use clipboard::copy_to_clipboard;
pub use directory::{OutputFile, write_directory};

pub const DEFAULT_STEM: &str = "./handover";
const TEMPORARY_PREFIX: &str = ".couch-handover-";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileIdentity {
    device: u64,
    inode: u64,
}

impl FileIdentity {
    pub fn of_source(path: &Path) -> Result<Self, Error> {
        let metadata = fs::metadata(path)
            .map_err(|_| Error::source("SOURCE_CHANGED", "the source changed while it was read"))?;
        Ok(Self::of(&metadata))
    }

    fn of(metadata: &Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        }
    }
}

pub fn write_output(
    bytes: &[u8],
    target: &Path,
    force: bool,
    sources: &[FileIdentity],
) -> Result<String, Error> {
    let checked = check_target(target, sources)?;
    let exists = checked.is_some();
    if exists && holds(target, bytes)? {
        return Ok(sha256(bytes));
    }
    if exists && !force {
        return Err(already_exists());
    }
    replace_target(bytes, target, force, sources, checked)?;
    Ok(sha256(bytes))
}

fn check_target(target: &Path, sources: &[FileIdentity]) -> Result<Option<FileIdentity>, Error> {
    let metadata = match fs::symlink_metadata(target) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(write_failed()),
    };
    if !metadata.is_file() {
        return Err(Error::output(
            "OUTPUT_NOT_REGULAR",
            "the output path is a symlink or not a regular file",
        ));
    }
    let identity = FileIdentity::of(&metadata);
    if sources.contains(&identity) {
        return Err(Error::output(
            "OUTPUT_IS_SOURCE",
            "the output path is one of the source files",
        ));
    }
    Ok(Some(identity))
}

fn holds(target: &Path, bytes: &[u8]) -> Result<bool, Error> {
    let file = File::open(target).map_err(|_| write_failed())?;
    let limit = bytes.len() as u64 + 1;
    let mut current = Vec::new();
    file.take(limit)
        .read_to_end(&mut current)
        .map_err(|_| write_failed())?;
    Ok(current == bytes)
}

fn replace_target(
    bytes: &[u8],
    target: &Path,
    force: bool,
    sources: &[FileIdentity],
    checked: Option<FileIdentity>,
) -> Result<(), Error> {
    let mut temporary = tempfile::Builder::new()
        .prefix(TEMPORARY_PREFIX)
        .permissions(Permissions::from_mode(0o600))
        .tempfile_in(parent_of(target))
        .map_err(|_| write_failed())?;
    temporary
        .write_all(bytes)
        .and_then(|()| temporary.as_file().sync_all())
        .map_err(|_| write_failed())?;

    let replaces = if force {
        let current = check_target(target, sources)?;
        if current != checked {
            return Err(already_exists());
        }
        current.is_some()
    } else {
        false
    };
    let moved = if replaces {
        temporary.persist(target)
    } else {
        temporary.persist_noclobber(target)
    };
    match moved {
        Ok(_) => Ok(()),
        Err(failure) if failure.error.kind() == ErrorKind::AlreadyExists => Err(already_exists()),
        Err(_) => Err(write_failed()),
    }
}

pub fn access_warning(paths: &[PathBuf]) -> Option<Warning> {
    let is_open = |path: &&PathBuf| {
        fs::symlink_metadata(path).is_ok_and(|metadata| metadata.mode() & 0o077 != 0)
    };
    let count = paths.iter().filter(is_open).count() as u64;
    (count > 0).then_some(Warning {
        code: "OUTPUT_NOT_PRIVATE",
        file: None,
        line: None,
        block: None,
        subject: None,
        count,
        text: "the permissions of the output give access to other users",
    })
}

fn temporary_directory(target: &Path) -> Result<TempDir, Error> {
    tempfile::Builder::new()
        .prefix(TEMPORARY_PREFIX)
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(parent_of(target))
        .map_err(|_| write_failed())
}

fn parent_of(target: &Path) -> &Path {
    match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

fn rename_failed(error: &io::Error) -> Error {
    match error.kind() {
        ErrorKind::AlreadyExists | ErrorKind::DirectoryNotEmpty | ErrorKind::NotADirectory => {
            already_exists()
        }
        _ => write_failed(),
    }
}

pub fn write_stdout(bytes: &[u8]) -> Result<(), Error> {
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(bytes)
        .and_then(|()| stdout.flush())
        .map_err(|_| Error::output("OUTPUT_FAILED", "stdout could not be written"))
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn already_exists() -> Error {
    Error::output(
        "OUTPUT_EXISTS",
        "the output exists and differs; --force replaces it",
    )
}

fn not_verified() -> Error {
    Error::output(
        "OUTPUT_NOT_VERIFIED",
        "the output directory is not an unchanged export; --force does not replace it",
    )
}

fn write_failed() -> Error {
    Error::output("OUTPUT_FAILED", "the output could not be written")
}
