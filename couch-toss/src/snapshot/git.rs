use std::ffi::OsString;
use std::io::{Seek, Write};
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
use std::process::{Command, Stdio};

use couch_handover::model::Error;

pub(super) struct Git<'a> {
    root: &'a Path,
    private: Option<Private<'a>>,
}

struct Private<'a> {
    objects: &'a Path,
    alternates: OsString,
    directory: tempfile::TempDir,
}

impl<'a> Git<'a> {
    pub(super) fn reading(root: &'a Path) -> Self {
        Self {
            root,
            private: None,
        }
    }

    pub(super) fn writing(root: &'a Path, objects: &'a Path) -> Result<Self, Error> {
        let mut shared = Self::reading(root).run(
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "objects",
            ],
            None,
        )?;
        shared.pop();
        let mut alternates = vec![b'"'];
        for byte in shared {
            if matches!(byte, b'"' | b'\\') {
                alternates.push(b'\\');
            }
            alternates.push(byte);
        }
        alternates.push(b'"');
        let directory = tempfile::tempdir_in(objects)
            .map_err(|_| Error::output("OUTPUT_FAILED", "the run directory is not writable"))?;
        Ok(Self {
            root,
            private: Some(Private {
                objects,
                alternates: OsString::from_vec(alternates),
                directory,
            }),
        })
    }

    pub(super) fn run(&self, arguments: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>, Error> {
        let failed = || failed(arguments[0]);
        let mut command = Command::new("git");
        command
            .args(["--literal-pathspecs", "-c", "core.hooksPath=/dev/null"])
            .args(["-c", "core.fsmonitor=false", "-c", "core.safecrlf=false"])
            .args(["-c", "core.quotepath=false"])
            .args(arguments)
            .current_dir(self.root)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        if let Some(private) = &self.private {
            command
                .env("GIT_INDEX_FILE", private.directory.path().join("index"))
                .env("GIT_OBJECT_DIRECTORY", private.objects)
                .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &private.alternates);
            if let Some(input) = input {
                let mut file =
                    tempfile::tempfile_in(private.directory.path()).map_err(|_| failed())?;
                file.write_all(input)
                    .and_then(|()| file.rewind())
                    .map_err(|_| failed())?;
                command.stdin(file);
            }
        }
        let output = command
            .output()
            .map_err(|_| Error::source("GIT_NOT_FOUND", "the git program did not start"))?;
        if !output.status.success() {
            return Err(failed());
        }
        Ok(output.stdout)
    }

    pub(super) fn lines(&self, arguments: &[&str]) -> Result<Vec<String>, Error> {
        let output = self.run(arguments, None)?;
        let text = String::from_utf8_lossy(&output);
        Ok(text.lines().map(str::to_owned).collect())
    }

    pub(super) fn commit(&self, name: &str) -> Option<String> {
        let name = format!("{name}^{{commit}}");
        let arguments = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &name,
        ];
        self.lines(&arguments).ok()?.into_iter().next()
    }

    pub(super) fn tree(&self, name: &str) -> Result<String, Error> {
        let name = format!("{name}^{{tree}}");
        let lines = self.lines(&["rev-parse", "--verify", "--quiet", &name])?;
        lines.into_iter().next().ok_or_else(|| failed("rev-parse"))
    }

    pub(super) fn write_tree(&self) -> Result<String, Error> {
        let lines = self.lines(&["write-tree"])?;
        lines.into_iter().next().ok_or_else(|| failed("write-tree"))
    }
}

pub(super) fn failed(command: &str) -> Error {
    Error::source("GIT_FAILED", format!("git {command} failed"))
}
