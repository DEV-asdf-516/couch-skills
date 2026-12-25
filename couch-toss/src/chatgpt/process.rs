use std::env;
use std::ffi::OsString;
use std::fs::File;
use std::io::{ErrorKind, Read, Seek};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use couch_handover::model::Error;

use super::blocked_transport;
use crate::clip;

const TIME_TO_EXIT: Duration = Duration::from_secs(10);

pub(super) enum Finished {
    Exited(Vec<u8>),
    Stopped,
    Running(u32),
}

pub(super) fn start(mut command: Command, output: &File) -> Result<Child, Error> {
    let failed = || blocked_transport("the claude program did not start");
    command
        .stdin(Stdio::null())
        .stdout(output.try_clone().map_err(|_| failed())?)
        .stderr(Stdio::null());
    let error = match command.spawn() {
        Ok(child) => return Ok(child),
        Err(error) => error,
    };
    let program: Option<OsString> = env::var_os("CLAUDE_CODE_EXECPATH");
    let Some(program) = program.filter(|_| error.kind() == ErrorKind::NotFound) else {
        return Err(failed());
    };
    let mut fallback = Command::new(program);
    fallback
        .args(command.get_args())
        .stdin(Stdio::null())
        .stdout(output.try_clone().map_err(|_| failed())?)
        .stderr(Stdio::null());
    if let Some(directory) = command.get_current_dir() {
        fallback
            .current_dir(directory)
            .env(clip::REPLIES_VARIABLE, directory);
    }
    fallback.spawn().map_err(|_| failed())
}

pub(super) fn wait(mut child: Child, mut output: File, time_limit: Duration) -> Finished {
    let process = child.id();
    let (sender, exit) = mpsc::channel();
    thread::spawn(move || {
        let _ = child.wait();
        let _ = sender.send(());
    });
    if exit.recv_timeout(time_limit).is_ok() {
        let mut events = Vec::new();
        let read = output
            .rewind()
            .and_then(|()| output.read_to_end(&mut events));
        return match read {
            Ok(_) => Finished::Exited(events),
            Err(_) => Finished::Stopped,
        };
    }
    let _ = Command::new("/bin/kill")
        .args(["-KILL", &process.to_string()])
        .stderr(Stdio::null())
        .status();
    match exit.recv_timeout(TIME_TO_EXIT) {
        Ok(()) => Finished::Stopped,
        Err(_) => Finished::Running(process),
    }
}
