use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

use couch_handover::model::Error;
use couch_handover::output::write_output;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::records::{SessionRecord, Stored};
use super::unreadable;

pub fn create_directory(path: &Path) -> Result<(), Error> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|_| {
            Error::output(
                "OUTPUT_FAILED",
                format!("{} could not be created", path.display()),
            )
        })
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, Error> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(unreadable(path)),
    };
    let value = serde_json::from_slice(&bytes).map_err(|_| unreadable(path))?;
    Ok(Some(value))
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), Error> {
    write_output(&json(value)?, path, true, &[])?;
    Ok(())
}

pub(super) fn json<T: Serialize>(value: &T) -> Result<Vec<u8>, Error> {
    let mut bytes = serde_json::to_vec(value)
        .map_err(|_| Error::document("ENCODE_FAILED", "the state could not be encoded"))?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub(super) fn names(directory: &Path) -> Result<Vec<String>, Error> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(unreadable(directory)),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| unreadable(directory))?;
        let is_directory = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if let (true, Ok(name)) = (is_directory, entry.file_name().into_string()) {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

pub(super) fn write_session(
    path: &Path,
    change: impl FnOnce(Option<SessionRecord>) -> Option<SessionRecord>,
) -> Result<Option<SessionRecord>, Error> {
    let current = read_json::<Stored<SessionRecord>>(path)?;
    let version = current.as_ref().map_or(0, |stored| stored.version);
    let record = change(current.map(|stored| stored.value));
    if let Some(value) = record.clone() {
        let stored = Stored {
            version: version + 1,
            value,
        };
        write_json(path, &stored)?;
    }
    Ok(record)
}

pub(super) fn open_lock(path: &Path) -> Result<File, Error> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
        .map_err(|_| lock_failed(path))
}

pub(super) fn try_lock(path: &Path) -> Result<Option<File>, Error> {
    let file = open_lock(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(_)) => Err(lock_failed(path)),
    }
}

pub(super) fn lock_failed(path: &Path) -> Error {
    Error::output(
        "LOCK_FAILED",
        format!("{} could not be locked", path.display()),
    )
}
