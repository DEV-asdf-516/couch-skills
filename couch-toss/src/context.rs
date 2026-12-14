use std::collections::BTreeSet;
use std::path::Path;

use couch_handover::model::Error;

use crate::evidence::{Manifest, Material, Package, Submission};
use crate::ledger::Ledger;
use crate::outbound::{self, sha256};
use crate::protocol::{
    ArtifactKind, ContextItem, ContextKind, ContextRequest, ContextResponse, ContextStatus,
    Finding, is_repository_path,
};
use crate::snapshot::{self, Trees};

#[derive(Debug, Clone, Copy)]
pub struct Reviewed<'a> {
    pub run_id: &'a str,
    pub round: u32,
    pub request_id: &'a str,
    pub submission: Submission<'a>,
    pub manifest: &'a Manifest,
    pub manifest_directory: &'a Path,
    pub delivered: &'a BTreeSet<String>,
    pub ledger: &'a Ledger,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub response: ContextResponse,
    pub manifest: Manifest,
}

enum Found {
    Content(Material),
    Refused(String),
}

pub fn resolve(
    requests: &[ContextRequest],
    reviewed: &Reviewed,
    package: &Package,
) -> Result<Answer, Error> {
    let whole = Submission {
        reviewed_tree: None,
        ..reviewed.submission
    };
    let wants_everything = requests
        .iter()
        .any(|request| request.kind == ContextKind::FullPatch);
    let (mut manifest, mut delivered) = if wants_everything {
        let manifest = Manifest::build(&whole, package)?;
        let delivered = manifest.content_hashes();
        (manifest, delivered)
    } else {
        (Manifest::of(&whole, package)?, reviewed.delivered.clone())
    };

    manifest.snapshot_id = reviewed.manifest.snapshot_id.clone();
    let mut items = Vec::new();
    for request in requests {
        let mut item = ContextItem {
            id: request.id.clone(),
            status: ContextStatus::Provided,
            artifact_id: None,
            sha256: None,
            reason: None,
        };
        if request.kind == ContextKind::FullPatch {
            let patch = manifest.artifacts.first();
            item.artifact_id = patch.map(|patch| patch.id.clone());
            items.push(item);
            continue;
        }
        match find(request, reviewed)? {
            Found::Refused(reason) => {
                item.status = ContextStatus::Refused;
                item.reason = Some(reason);
            }
            Found::Content(material) => {
                let hash = sha256(&material.bytes);
                item.sha256 = Some(hash.clone());
                let is_explicit = request.kind == ContextKind::Evidence && material.required;
                let is_in_answer = manifest.content_hashes().contains(&hash);
                if is_in_answer || (delivered.contains(&hash) && !is_explicit) {
                    item.status = ContextStatus::AlreadyDelivered;
                } else if let Err(error) =
                    outbound::scan(&material.path, &material.bytes, package.approvals)
                {
                    item.status = ContextStatus::Refused;
                    item.sha256 = None;
                    item.reason = Some(error.code.to_owned());
                } else {
                    item.artifact_id = Some(manifest.add(material, package)?);
                    delivered.insert(hash);
                }
            }
        }
        items.push(item);
    }

    let mut findings = Vec::new();
    if wants_everything {
        findings.extend(reviewed.ledger.open().map(|finding| Finding {
            id: finding.id.clone(),
            severity: finding.severity,
            path: finding.path.clone(),
            line: finding.line,
            issue: finding.issue.clone(),
            fix: finding.fix.clone(),
        }));
    }
    Ok(Answer {
        response: ContextResponse {
            run_id: reviewed.run_id.to_owned(),
            round: reviewed.round,
            request_id: package.request_id.to_owned(),
            previous_request_id: reviewed.request_id.to_owned(),
            snapshot_id: manifest.snapshot_id.clone(),
            control: None,
            items,
            artifacts: manifest.artifacts.clone(),
            splits: manifest.splits.clone(),
            base: wants_everything.then(|| manifest.base.clone()),
            findings,
        },
        manifest,
    })
}

fn find(request: &ContextRequest, reviewed: &Reviewed) -> Result<Found, Error> {
    let refused = |reason: &str| Ok(Found::Refused(reason.to_owned()));
    if request.kind == ContextKind::Evidence {
        let known = reviewed
            .manifest
            .find(reviewed.manifest_directory, &request.target)?;
        return match known {
            Some(material) if material.bytes.is_empty() => refused("the evidence is empty"),
            Some(material) => Ok(Found::Content(material)),
            None => refused("the manifest holds no such evidence"),
        };
    }
    let (path, range) = match request.kind {
        ContextKind::FileRange => match parse_range(&request.target) {
            Some((path, range)) => (path, Some(range)),
            None => return refused("the target is not path:first-last"),
        },
        _ => (request.target.as_str(), None),
    };
    if !is_repository_path(path) {
        return refused("the path is outside the repository");
    }
    let submission = &reviewed.submission;
    let objects = snapshot::objects_directory(submission.run_directory);
    let trees = Trees {
        root: &submission.scope.root,
        objects: &objects,
    };
    let Some(entry) = trees.entry(&submission.state.tree, path)? else {
        return refused("the reviewed state holds no such file");
    };
    if entry.is_symlink() {
        return refused("the path is a symbolic link, which is not followed");
    }
    if !entry.is_file() {
        return refused("the path is not a file");
    }
    let mut bytes = trees.blob(&entry)?;
    if let Some((first, last)) = range {
        let lines = bytes.split_inclusive(|byte| *byte == b'\n');
        bytes = lines
            .skip(first - 1)
            .take(last - first + 1)
            .flatten()
            .copied()
            .collect();
    }
    if bytes.is_empty() {
        return refused("the file or range is empty");
    }
    Ok(Found::Content(Material {
        kind: ArtifactKind::FileContent,
        path: request.target.clone(),
        bytes,
        required: false,
    }))
}

fn parse_range(target: &str) -> Option<(&str, (usize, usize))> {
    let (path, range) = target.rsplit_once(':')?;
    let (first, last) = range.split_once('-')?;
    let range: (usize, usize) = (first.parse().ok()?, last.parse().ok()?);
    (range.0 >= 1 && range.0 <= range.1).then_some((path, range))
}
