use std::fs;
use std::path::Path;

use couch_handover::model::Error;
use couch_handover::output::write_output;

use super::{Material, Package, blocked_evidence};
use crate::outbound::sha256;
use crate::protocol::{Artifact, ArtifactKind};

pub(super) fn artifact_id(material: &Material, hash: &str) -> String {
    let prefix = match material.kind {
        ArtifactKind::TestLog => "e",
        _ => "a",
    };
    let identity = format!("{:?}\0{}\0{hash}", material.kind, material.path);
    format!("{prefix}-{}", &sha256(identity.as_bytes())[..12])
}

pub(super) fn write_artifact(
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

pub(super) fn read_artifact(directory: &Path, artifact: &Artifact) -> Result<Vec<u8>, Error> {
    let bytes = fs::read(directory.join(&artifact.file)).map_err(|_| blocked_evidence())?;
    if sha256(&bytes) != artifact.sha256 {
        return Err(blocked_evidence());
    }
    Ok(bytes)
}

pub(super) fn split(bytes: &[u8], most: u64) -> Vec<&[u8]> {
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
