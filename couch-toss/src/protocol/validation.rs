use std::collections::BTreeSet;

use couch_handover::model::Error;

use super::is_repository_path;
use super::messages::{Message, ReviewResponse, SessionReady, Verdict, VerificationStatus};
use crate::ledger::{Ledger, ReviewerStatus};

#[derive(Debug, Clone)]
pub struct Expected<'a> {
    pub run_id: &'a str,
    pub round: u32,
    pub request_id: &'a str,
    pub snapshot_id: &'a str,
    pub ledger: &'a Ledger,
    pub artifacts: BTreeSet<String>,
    pub uninspected_artifacts: BTreeSet<String>,
    pub unpassed_checks: BTreeSet<String>,
}

pub fn check_reply_size(text: &str, max_reply_bytes: u64) -> Result<(), Error> {
    if text.len() as u64 <= max_reply_bytes {
        return Ok(());
    }
    Err(Error::document(
        "MESSAGE_TOO_LARGE",
        format!("the reply is larger than {max_reply_bytes} bytes"),
    ))
}

pub fn parse_response(text: &str, expected: &Expected) -> Result<ReviewResponse, Error> {
    let Message::ReviewResponse(response) = Message::decode(text)? else {
        return Err(wrong_type("REVIEW_RESPONSE"));
    };
    expected.check_identity(
        &response.run_id,
        response.round,
        &response.request_id,
        &response.snapshot_id,
    )?;
    check_texts(&response)?;
    check_ids(&response, expected)?;
    check_verdict(&response, expected)?;
    Ok(response)
}

pub fn parse_ready(text: &str, expected: &Expected) -> Result<SessionReady, Error> {
    let Message::SessionReady(ready) = Message::decode(text)? else {
        return Err(wrong_type("SESSION_READY"));
    };
    expected.check_identity(
        &ready.run_id,
        ready.round,
        &ready.request_id,
        &ready.snapshot_id,
    )?;
    Ok(ready)
}

impl Expected<'_> {
    fn check_identity(
        &self,
        run_id: &str,
        round: u32,
        request_id: &str,
        snapshot_id: &str,
    ) -> Result<(), Error> {
        for (name, matches) in [
            ("run_id", run_id == self.run_id),
            ("round", round == self.round),
            ("request_id", request_id == self.request_id),
            ("snapshot_id", snapshot_id == self.snapshot_id),
        ] {
            if !matches {
                return Err(Error::document(
                    "MESSAGE_MISMATCH",
                    format!("{name} does not match the request"),
                ));
            }
        }
        Ok(())
    }
}

fn check_texts(response: &ReviewResponse) -> Result<(), Error> {
    for finding in &response.findings {
        check_filled("findings", &[&finding.id, &finding.issue, &finding.fix])?;
        if !is_repository_path(&finding.path) {
            return Err(Error::document(
                "INVALID_PATH",
                "a path in findings is not relative to the repository",
            ));
        }
        if finding.line == 0 {
            return Err(Error::document(
                "INVALID_VALUE",
                "a line in findings is not a number from 1",
            ));
        }
    }
    for request in &response.requests {
        check_filled("requests", &[&request.id, &request.target, &request.reason])?;
    }
    Ok(())
}

fn check_filled(array: &str, texts: &[&String]) -> Result<(), Error> {
    if texts.iter().any(|text| text.trim().is_empty()) {
        return Err(Error::document(
            "EMPTY_FIELD",
            format!("a field in {array} is empty"),
        ));
    }
    Ok(())
}

fn check_ids(response: &ReviewResponse, expected: &Expected) -> Result<(), Error> {
    let ledger = expected.ledger;
    let mut findings = BTreeSet::new();
    for resolved in &response.resolved {
        let known = ledger
            .find(&resolved.id)
            .ok_or_else(|| unknown_reference("an id in resolved is not a finding of this run"))?;
        check_unique("resolved", findings.insert(known.id.as_str()))?;
    }
    for finding in &response.findings {
        let known = ledger.find(&finding.id);
        if known.is_some_and(|known| known.status != ReviewerStatus::Open) {
            return Err(Error::document(
                "DUPLICATE_ID",
                "an id in findings belongs to a closed finding; a new finding needs a new id",
            ));
        }
        let id = known.map_or(finding.id.as_str(), |known| known.id.as_str());
        check_unique("findings and resolved", findings.insert(id))?;
    }
    let mut requests = BTreeSet::new();
    for request in &response.requests {
        check_unique("requests", requests.insert(&request.id))?;
    }
    let mut artifacts = BTreeSet::new();
    for verification in &response.verification {
        if !expected.artifacts.contains(&verification.artifact_id) {
            return Err(unknown_reference(
                "an artifact_id in verification was not sent",
            ));
        }
        check_unique("verification", artifacts.insert(&verification.artifact_id))?;
    }
    Ok(())
}

fn check_unique(array: &str, is_new: bool) -> Result<(), Error> {
    if is_new {
        return Ok(());
    }
    Err(Error::document(
        "DUPLICATE_ID",
        format!("an id occurs twice in {array}"),
    ))
}

fn check_verdict(response: &ReviewResponse, expected: &Expected) -> Result<(), Error> {
    let needs_context = response.verdict == Verdict::NeedContext;
    if needs_context == response.requests.is_empty() {
        return Err(Error::document(
            "VERDICT_MISMATCH",
            "NEED_CONTEXT and only NEED_CONTEXT has entries in requests",
        ));
    }
    let mut after = expected.ledger.clone();
    after.apply(response);
    let has_open_finding = after.open().next().is_some();
    match response.verdict {
        Verdict::NeedContext => Ok(()),
        Verdict::ChangesRequested if has_open_finding => Ok(()),
        Verdict::ChangesRequested => Err(Error::document(
            "VERDICT_MISMATCH",
            "CHANGES_REQUESTED needs an open finding",
        )),
        Verdict::Approve if has_open_finding => Err(Error::document(
            "APPROVED_WITH_OPEN_FINDING",
            "APPROVE is not valid while a finding is open",
        )),
        Verdict::Approve if !expected.unpassed_checks.is_empty() => Err(Error::document(
            "APPROVED_WITHOUT_CHECK",
            "APPROVE is not valid while a required check has not passed",
        )),
        Verdict::Approve => {
            let is_inspected = |id: &String| {
                response.verification.iter().any(|verification| {
                    verification.artifact_id == *id
                        && verification.status == VerificationStatus::Inspected
                })
            };
            if expected.uninspected_artifacts.iter().all(is_inspected) {
                return Ok(());
            }
            Err(Error::document(
                "APPROVED_WITHOUT_INSPECTION",
                "APPROVE is not valid while a required artifact is not INSPECTED",
            ))
        }
    }
}

fn wrong_type(expected: &str) -> Error {
    Error::document("WRONG_TYPE", format!("type must be {expected}"))
}

fn unknown_reference(message: &str) -> Error {
    Error::document("UNKNOWN_REFERENCE", message)
}
