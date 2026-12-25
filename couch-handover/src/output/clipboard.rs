use std::io::{ErrorKind, Write};
use std::process::{Child, Command, Stdio};

use crate::model::Error;

#[cfg(target_os = "macos")]
const CLIPBOARD_PROGRAMS: &[(&str, &[&str])] = &[("pbcopy", &[])];
#[cfg(not(target_os = "macos"))]
const CLIPBOARD_PROGRAMS: &[(&str, &[&str])] =
    &[("wl-copy", &[]), ("xclip", &["-selection", "clipboard"])];

pub fn copy_to_clipboard(bytes: &[u8]) -> Result<(), Error> {
    let mut child = start_clipboard_program()?;
    let written = child
        .stdin
        .take()
        .is_some_and(|mut stdin| stdin.write_all(bytes).is_ok());
    let finished = child.wait().is_ok_and(|status| status.success());
    if written && finished {
        Ok(())
    } else {
        Err(clipboard_failed("the clipboard program failed"))
    }
}

fn start_clipboard_program() -> Result<Child, Error> {
    for (program, arguments) in CLIPBOARD_PROGRAMS {
        let started = Command::new(program)
            .args(*arguments)
            .env("LC_ALL", "en_US.UTF-8")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match started {
            Ok(child) => return Ok(child),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(_) => return Err(clipboard_failed("the clipboard program did not start")),
        }
    }
    Err(clipboard_failed("no clipboard program was found"))
}

fn clipboard_failed(message: &str) -> Error {
    Error::output("CLIPBOARD_FAILED", message)
}
