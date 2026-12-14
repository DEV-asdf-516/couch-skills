use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::Duration;

use couch_handover::model::Error;
use couch_handover::output::write_output;

use crate::store;

pub const REPLIES_VARIABLE: &str = "COUCH_TOSS_REPLIES";

const LOCK: &str = "clipboard.lock";
const RETIRED_PREFIX: &str = "clipboard.old-";
const HOLDER: &str = "holder";
const TAKEOVER_AGE: Duration = Duration::from_secs(60);
const RETIRED_AGE: Duration = Duration::from_secs(600);
const POLL_INTERVAL: Duration = Duration::from_millis(200);

#[cfg(target_os = "macos")]
const CLIPBOARD_PROGRAMS: &[(&str, &[&str])] = &[("pbpaste", &[])];
#[cfg(not(target_os = "macos"))]
const CLIPBOARD_PROGRAMS: &[(&str, &[&str])] = &[
    ("wl-paste", &["--no-newline"]),
    ("xclip", &["-selection", "clipboard", "-o"]),
];

struct Held {
    name: String,
    age: Duration,
}

pub fn arm(machine: &Path, holder: &str) -> Result<(), Error> {
    store::create_directory(machine)?;
    let lock = machine.join(LOCK);
    loop {
        match held(&lock)? {
            None if acquire(machine, holder)? => return remove_retired(machine),
            Some(held) if held.age > TAKEOVER_AGE => retire(machine, &held)?,
            _ => sleep(POLL_INTERVAL),
        }
    }
}

pub fn save(machine: &Path, holder: &str, request_id: &str, replies: &Path) -> Result<bool, Error> {
    let is_request_id = request_id.starts_with("req-")
        && request_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    if !is_request_id {
        return Err(Error::usage("USAGE", "the request ID is not valid"));
    }
    let text = read_clipboard()?;
    if !carries(&text, request_id) {
        return Ok(false);
    }
    write_output(&text, &replies.join(reply_file(request_id)), true, &[])?;

    let lock = machine.join(LOCK);
    if let Some(held) = held(&lock)?
        && fs::read_to_string(lock.join(HOLDER)).is_ok_and(|name| name == holder)
    {
        retire(machine, &held)?;
    }
    Ok(true)
}

pub fn reply_file(request_id: &str) -> String {
    format!("{request_id}-reply.txt")
}

fn carries(text: &[u8], request_id: &str) -> bool {
    let text = String::from_utf8_lossy(text);
    text.match_indices(request_id).any(|(start, _)| {
        let next = text[start + request_id.len()..].chars().next();
        next.is_none_or(|next| !next.is_ascii_alphanumeric() && next != '-')
    })
}

fn held(lock: &Path) -> Result<Option<Held>, Error> {
    let metadata = match fs::symlink_metadata(lock) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(lock_failed()),
    };
    let modified = metadata.modified().map_err(|_| lock_failed())?;
    Ok(Some(Held {
        name: format!(
            "{RETIRED_PREFIX}{}-{}-{}",
            metadata.ino(),
            metadata.mtime(),
            metadata.mtime_nsec()
        ),
        age: modified.elapsed().unwrap_or_default(),
    }))
}

fn acquire(machine: &Path, holder: &str) -> Result<bool, Error> {
    let mut new = tempfile::Builder::new()
        .prefix(".clipboard-")
        .tempdir_in(machine)
        .map_err(|_| lock_failed())?;
    fs::write(new.path().join(HOLDER), holder).map_err(|_| lock_failed())?;
    match fs::rename(new.path(), machine.join(LOCK)) {
        Ok(()) => {
            new.disable_cleanup(true);
            Ok(true)
        }
        Err(error) if is_occupied(&error) => Ok(false),
        Err(_) => Err(lock_failed()),
    }
}

fn retire(machine: &Path, held: &Held) -> Result<(), Error> {
    match fs::rename(machine.join(LOCK), machine.join(&held.name)) {
        Ok(()) => Ok(()),
        Err(error) if is_occupied(&error) || error.kind() == ErrorKind::NotFound => Ok(()),
        Err(_) => Err(lock_failed()),
    }
}

fn remove_retired(machine: &Path) -> Result<(), Error> {
    for entry in fs::read_dir(machine).map_err(|_| lock_failed())? {
        let path: PathBuf = entry.map_err(|_| lock_failed())?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if !name.starts_with(RETIRED_PREFIX) {
            continue;
        }
        if held(&path)?.is_some_and(|held| held.age > RETIRED_AGE) {
            let removed = fs::remove_dir_all(&path);
            if removed.is_err_and(|error| error.kind() != ErrorKind::NotFound) {
                return Err(lock_failed());
            }
        }
    }
    Ok(())
}

fn is_occupied(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::AlreadyExists | ErrorKind::DirectoryNotEmpty
    )
}

fn read_clipboard() -> Result<Vec<u8>, Error> {
    for (program, arguments) in CLIPBOARD_PROGRAMS {
        let output = Command::new(program)
            .args(*arguments)
            .env("LC_ALL", "en_US.UTF-8")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        match output {
            Ok(output) if output.status.success() => return Ok(output.stdout),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            _ => return Err(clipboard_failed("the clipboard program failed")),
        }
    }
    Err(clipboard_failed("no clipboard program was found"))
}

fn clipboard_failed(message: &str) -> Error {
    Error::output("CLIPBOARD_FAILED", message)
}

fn lock_failed() -> Error {
    Error::output("LOCK_FAILED", "the clipboard lock could not be changed")
}
