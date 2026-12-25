use std::fs::{self, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use couch_handover::model::Error;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::outbound::sha256;
use crate::snapshot::{self, Scope, capture};
use crate::store;

const CHECKS: &str = "checks";
pub(super) const CHECK_SOURCE: &str = "couch-toss check";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckResult {
    pub name: String,
    pub command: Vec<String>,
    pub exit_code: Option<i32>,
    pub before: String,
    pub after: String,
    pub log: String,
    pub sha256: String,
    pub finished_at: u64,
}

impl CheckResult {
    pub fn has_passed(&self) -> bool {
        self.exit_code == Some(0) && self.before == self.after
    }
}

pub fn check_file(run_id: &str, name: &str) -> String {
    snapshot::run_path(run_id, &format!("{CHECKS}/{name}.json"))
}

pub fn run_check(scope: &Scope, name: &str, run_directory: &Path) -> Result<CheckResult, Error> {
    let check = scope
        .checks
        .iter()
        .find(|check| check.name == name)
        .ok_or_else(|| {
            Error::selection(
                "CHECK_NOT_IN_SCOPE",
                "the scope lists no check of this name",
            )
        })?;
    let objects = snapshot::objects_directory(run_directory);
    let before = capture(scope, &objects)?;

    let log_failed = || Error::output("OUTPUT_FAILED", "the check log could not be written");
    store::create_directory(&run_directory.join(CHECKS))?;
    let log = format!("{CHECKS}/{name}-{}.log", Uuid::new_v4());
    let output = OpenOptions::new()
        .append(true)
        .create_new(true)
        .mode(0o600)
        .open(run_directory.join(&log))
        .map_err(|_| log_failed())?;
    let errors = output.try_clone().map_err(|_| log_failed())?;
    let status = Command::new(&check.command[0])
        .args(&check.command[1..])
        .current_dir(&scope.root)
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(errors)
        .status()
        .map_err(|_| {
            Error::source(
                "CHECK_NOT_STARTED",
                "the program of the check did not start",
            )
        })?;

    let after = capture(scope, &objects)?;
    let content = fs::read(run_directory.join(&log)).map_err(|_| log_failed())?;
    Ok(CheckResult {
        name: name.to_owned(),
        command: check.command.clone(),
        exit_code: status.code(),
        before: before.tree,
        after: after.tree,
        log,
        sha256: sha256(&content),
        finished_at: store::unix_time(),
    })
}
