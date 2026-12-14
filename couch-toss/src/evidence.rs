use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use couch_handover::model::Error;
use couch_handover::output::write_output;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::outbound::{self, Approvals, sha256};
use crate::protocol::{Artifact, ArtifactKind, Check, CheckStatus, Split};
use crate::snapshot::{self, CodeState, Entry, Scope, Trees, capture};
use crate::store;

const CHECKS: &str = "checks";
const CHECK_SOURCE: &str = "couch-toss check";
const DATA_EXTENSIONS: [&str; 12] = [
    "json", "jsonl", "ndjson", "csv", "tsv", "log", "xml", "dat", "parquet", "sqlite", "db", "bin",
];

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

#[derive(Debug, Clone, Copy)]
pub struct Submission<'a> {
    pub scope: &'a Scope,
    pub state: &'a CodeState,
    pub reviewed_tree: Option<&'a str>,
    pub checks: &'a [CheckResult],
    pub run_directory: &'a Path,
}

#[derive(Debug, Clone, Copy)]
pub struct Package<'a> {
    pub request_id: &'a str,
    pub directory: &'a Path,
    pub max_message_bytes: u64,
    pub approvals: &'a Approvals,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub request_id: String,
    pub snapshot_id: String,
    pub base: String,
    pub code_state: String,
    pub checks: Vec<Check>,
    pub artifacts: Vec<Artifact>,
    pub splits: Vec<Split>,
    pub withheld: Vec<Artifact>,
    pub out_of_scope: Vec<String>,
    pub not_scanned: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Material {
    pub kind: ArtifactKind,
    pub path: String,
    pub bytes: Vec<u8>,
    pub required: bool,
}

impl Manifest {
    pub fn build(submission: &Submission, package: &Package) -> Result<Self, Error> {
        let mut manifest = Self::of(submission, package)?;
        for material in submission.changes(package.max_message_bytes)? {
            manifest.add(material, package)?;
        }
        for result in submission.current_results() {
            let material = submission.log(result)?;
            if result.has_passed() || material.bytes.is_empty() {
                manifest.withhold(&material, package)?;
            } else {
                manifest.add(material, package)?;
            }
        }
        Ok(manifest)
    }

    pub(crate) fn of(submission: &Submission, package: &Package) -> Result<Self, Error> {
        let checks = submission.checks()?;
        store::create_directory(package.directory)?;
        Ok(Self {
            request_id: package.request_id.to_owned(),
            snapshot_id: submission.snapshot_id(&checks),
            base: submission.scope.base.clone(),
            code_state: submission.state.tree.clone(),
            checks,
            artifacts: Vec::new(),
            splits: Vec::new(),
            withheld: Vec::new(),
            out_of_scope: submission.state.out_of_scope.clone(),
            not_scanned: Vec::new(),
        })
    }

    pub(crate) fn add(&mut self, material: Material, package: &Package) -> Result<String, Error> {
        let Material {
            kind,
            path,
            bytes,
            required,
        } = material;
        outbound::scan(&path, &bytes, package.approvals)?;
        let whole = Material {
            kind,
            path: path.clone(),
            bytes: Vec::new(),
            required,
        };
        let pieces = split(&bytes, package.max_message_bytes);
        let hash = sha256(&bytes);
        let mut first_id = None;
        for (index, piece) in pieces.iter().enumerate() {
            let part = (pieces.len() > 1).then_some((index + 1, pieces.len()));
            let artifact = write_artifact(&whole, piece, part, package)?;
            if let Some((part, parts)) = part {
                self.splits.push(Split {
                    artifact_id: artifact.id.clone(),
                    path: path.clone(),
                    sha256: hash.clone(),
                    part: part as u32,
                    parts: parts as u32,
                });
            }
            first_id.get_or_insert(artifact.id.clone());
            self.artifacts.push(artifact);
        }
        self.not_scanned.extend(outbound::unscanned(&path, &bytes));
        first_id.ok_or_else(blocked_evidence)
    }

    fn withhold(&mut self, material: &Material, package: &Package) -> Result<(), Error> {
        let artifact = write_artifact(material, &material.bytes, None, package)?;
        self.withheld.push(artifact);
        Ok(())
    }

    pub fn find(&self, directory: &Path, target: &str) -> Result<Option<Material>, Error> {
        let mut known = self.artifacts.iter().chain(&self.withheld);
        let Some(found) = known.find(|known| known.id == target || known.path == target) else {
            return Ok(None);
        };
        let bytes = match self
            .splits
            .iter()
            .find(|split| split.artifact_id == found.id)
        {
            None => read_artifact(directory, found)?,
            Some(whole) => {
                let parts = self.artifacts.iter().filter(|artifact| {
                    self.splits.iter().any(|split| {
                        split.artifact_id == artifact.id
                            && split.path == whole.path
                            && split.sha256 == whole.sha256
                    })
                });
                let mut bytes = Vec::new();
                for part in parts {
                    bytes.extend(read_artifact(directory, part)?);
                }
                if sha256(&bytes) != whole.sha256 {
                    return Err(blocked_evidence());
                }
                bytes
            }
        };
        Ok(Some(Material {
            kind: found.kind,
            path: found.path.clone(),
            bytes,
            required: found.required,
        }))
    }

    pub fn verify(&self, directory: &Path, approvals: &Approvals) -> Result<(), Error> {
        for artifact in &self.artifacts {
            let material = self.find(directory, &artifact.id)?;
            let material = material.ok_or_else(blocked_evidence)?;
            outbound::scan(&material.path, &material.bytes, approvals)?;
        }
        Ok(())
    }

    pub fn messages(&self, max_message_bytes: u64) -> Vec<Vec<&Artifact>> {
        let mut messages: Vec<Vec<&Artifact>> = Vec::new();
        let mut free = 0;
        for artifact in &self.artifacts {
            match messages.last_mut().filter(|_| artifact.bytes <= free) {
                Some(message) => message.push(artifact),
                None => {
                    messages.push(vec![artifact]);
                    free = max_message_bytes;
                }
            }
            free = free.saturating_sub(artifact.bytes);
        }
        messages
    }

    pub fn content_hashes(&self) -> BTreeSet<String> {
        let is_whole = |artifact: &&Artifact| {
            !self
                .splits
                .iter()
                .any(|split| split.artifact_id == artifact.id)
        };
        let whole = self.artifacts.iter().filter(is_whole);
        whole
            .map(|artifact| artifact.sha256.clone())
            .chain(self.splits.iter().map(|split| split.sha256.clone()))
            .collect()
    }
}

impl Submission<'_> {
    fn changes(&self, max_message_bytes: u64) -> Result<Vec<Material>, Error> {
        let objects = snapshot::objects_directory(self.run_directory);
        let trees = Trees {
            root: &self.scope.root,
            objects: &objects,
        };
        let to = self.state.tree.as_str();
        let (from, kind, path) = match self.reviewed_tree {
            Some(reviewed) => (reviewed, ArtifactKind::DeltaPatch, "delta.patch"),
            None => (
                self.scope.base.as_str(),
                ArtifactKind::FullPatch,
                "changes.patch",
            ),
        };
        let required = |kind, path: &str, bytes| Material {
            kind,
            path: path.to_owned(),
            bytes,
            required: true,
        };
        let patch = trees.patch(from, to)?;
        if patch.is_empty() {
            return match self.reviewed_tree {
                Some(_) => Ok(Vec::new()),
                None => Err(snapshot::nothing_to_review()),
            };
        }
        if patch.len() as u64 <= max_message_bytes {
            return Ok(vec![required(kind, path, patch)]);
        }
        let mut data = Vec::new();
        for (path, entry) in trees.changed_files(from, to)? {
            if is_data(&path, &entry) {
                let bytes = trees.blob(&entry)?;
                if !bytes.is_empty() {
                    data.push(required(ArtifactKind::Data, &path, bytes));
                }
            }
        }
        if data.is_empty() {
            return Ok(vec![required(kind, path, patch)]);
        }
        let paths: Vec<_> = data.iter().map(|material| material.path.clone()).collect();
        let code_tree = trees.tree_without(from, to, &paths)?;
        let code = trees.patch(from, &code_tree)?;
        let mut changes = Vec::new();
        if !code.is_empty() {
            changes.push(required(ArtifactKind::CodePatch, "code.patch", code));
        }
        changes.extend(data);
        Ok(changes)
    }

    fn current_results(&self) -> impl Iterator<Item = &CheckResult> {
        self.scope.checks.iter().filter_map(|check| {
            self.checks.iter().find(|result| {
                result.name == check.name
                    && result.command == check.command
                    && result.after == self.state.tree
            })
        })
    }

    fn log(&self, result: &CheckResult) -> Result<Material, Error> {
        let bytes = fs::read(self.run_directory.join(&result.log));
        let bytes = bytes.map_err(|_| blocked_evidence())?;
        if sha256(&bytes) != result.sha256 {
            return Err(blocked_evidence());
        }
        Ok(Material {
            kind: ArtifactKind::TestLog,
            path: format!("{}.log", result.name),
            bytes,
            required: !result.has_passed(),
        })
    }

    fn checks(&self) -> Result<Vec<Check>, Error> {
        let mut checks = Vec::new();
        for check in &self.scope.checks {
            let result = self
                .current_results()
                .find(|result| result.name == check.name);
            let (status, evidence_id) = match result {
                None => (CheckStatus::NotRun, None),
                Some(result) => {
                    let status = match result.has_passed() {
                        true => CheckStatus::Pass,
                        false => CheckStatus::Fail,
                    };
                    let log = self.log(result)?;
                    (status, Some(artifact_id(&log, &result.sha256)))
                }
            };
            checks.push(Check {
                name: check.name.clone(),
                status,
                evidence_id,
                code_state: self.state.tree.clone(),
                source: CHECK_SOURCE.to_owned(),
            });
        }
        Ok(checks)
    }

    fn snapshot_id(&self, checks: &[Check]) -> String {
        let evidence: Vec<_> = checks
            .iter()
            .map(|check| (&check.name, check.status, &check.evidence_id))
            .collect();
        let parts = serde_json::json!([self.scope.base, self.state.tree, evidence]);
        format!("snap-{}", &sha256(parts.to_string().as_bytes())[..32])
    }
}

fn is_data(path: &str, entry: &Entry) -> bool {
    let extension = path.rsplit_once('.').map(|(_, extension)| extension);
    entry.is_file()
        && extension.is_some_and(|extension| {
            DATA_EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(extension))
        })
}

fn artifact_id(material: &Material, hash: &str) -> String {
    let prefix = match material.kind {
        ArtifactKind::TestLog => "e",
        _ => "a",
    };
    let identity = format!("{:?}\0{}\0{hash}", material.kind, material.path);
    format!("{prefix}-{}", &sha256(identity.as_bytes())[..12])
}

fn write_artifact(
    material: &Material,
    bytes: &[u8],
    part: Option<(usize, usize)>,
    package: &Package,
) -> Result<Artifact, Error> {
    let hash = sha256(bytes);
    let mut id = artifact_id(material, &hash);
    let mut label = String::new();
    if let Some((part, parts)) = part {
        id = format!("{id}-{part}");
        label = format!("part{part}of{parts}-");
    }
    let name = material.path.rsplit('/').next().unwrap_or_default();
    let name: String = name
        .chars()
        .map(|c| match c.is_ascii_alphanumeric() || "._-".contains(c) {
            true => c,
            false => '_',
        })
        .collect();
    let file = format!("{}-{id}-{label}{name}", package.request_id);
    write_output(bytes, &package.directory.join(&file), true, &[])?;
    Ok(Artifact {
        id,
        kind: material.kind,
        path: material.path.clone(),
        file,
        bytes: bytes.len() as u64,
        sha256: hash,
        required: material.required,
    })
}

fn read_artifact(directory: &Path, artifact: &Artifact) -> Result<Vec<u8>, Error> {
    let bytes = fs::read(directory.join(&artifact.file)).map_err(|_| blocked_evidence())?;
    if sha256(&bytes) != artifact.sha256 {
        return Err(blocked_evidence());
    }
    Ok(bytes)
}

fn split(bytes: &[u8], most: u64) -> Vec<&[u8]> {
    let most = usize::try_from(most).unwrap_or(usize::MAX);
    let mut pieces = Vec::new();
    let mut rest = bytes;
    while rest.len() > most {
        let line_end = rest[..most].iter().rposition(|byte| *byte == b'\n');
        let is_start = |index: &usize| rest[*index] & 0b1100_0000 != 0b1000_0000;
        let end = line_end
            .map(|index| index + 1)
            .or_else(|| (most.saturating_sub(3).max(1)..=most).rev().find(is_start))
            .unwrap_or(most);
        let (piece, next) = rest.split_at(end);
        pieces.push(piece);
        rest = next;
    }
    if !rest.is_empty() {
        pieces.push(rest);
    }
    pieces
}

fn blocked_evidence() -> Error {
    Error::source(
        "BLOCKED_EVIDENCE",
        "stored evidence is missing or does not match its hash",
    )
}
