#![allow(dead_code)]

use std::fs::{self, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread;
use std::time::Duration;

use tempfile::TempDir;

pub struct Workspace {
    _directory: TempDir,
    path: PathBuf,
}

impl Workspace {
    pub fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().canonicalize().unwrap();
        for name in ["home", "bin", "repository"] {
            fs::create_dir(path.join(name)).unwrap();
        }
        let workspace = Self {
            _directory: directory,
            path,
        };
        let git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|directory| directory.join("git"))
            .find(|program| program.is_file())
            .unwrap();
        workspace.add_program("git", &format!("exec '{}' \"$@\"", git.display()));
        let log = workspace.path("started");
        for name in ["claude", "osascript", "open", "pbcopy", "pbpaste"] {
            workspace.add_program(name, &format!("echo {name} >> '{}'", log.display()));
        }
        workspace.git(&["init", "--quiet"]);
        let excludes = workspace.path("excludes");
        fs::write(&excludes, "").unwrap();
        workspace.git(&["config", "core.excludesFile", excludes.to_str().unwrap()]);
        workspace
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    pub fn repository(&self) -> PathBuf {
        self.path("repository")
    }

    pub fn state(&self) -> PathBuf {
        self.repository().join(".git/couch-toss")
    }

    pub fn add_program(&self, name: &str, script: &str) {
        let path = self.path("bin").join(name);
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o755)).unwrap();
    }

    pub fn started_programs(&self) -> String {
        fs::read_to_string(self.path("started")).unwrap_or_default()
    }

    pub fn command(&self, program: impl AsRef<Path>) -> Command {
        let mut command = Command::new(program.as_ref());
        command
            .env_clear()
            .env("HOME", self.path("home"))
            .env("PATH", self.path("bin"))
            .current_dir(self.repository());
        command
    }

    pub fn git(&self, arguments: &[&str]) {
        let mut command = self.command(self.path("bin/git"));
        command
            .args([
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(arguments);
        let mut attempts = 0;
        let output = loop {
            match command.output() {
                Err(error) if error.kind() == ErrorKind::ExecutableFileBusy && attempts < 100 => {
                    attempts += 1;
                    thread::sleep(Duration::from_millis(10));
                }
                result => break result.unwrap(),
            }
        };
        assert!(output.status.success(), "{}", stderr(&output));
    }
}

pub fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

pub fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().mode() & 0o777
}
