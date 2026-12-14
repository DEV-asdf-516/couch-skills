use std::collections::BTreeSet;

use couch_handover::encode::{Format, decode_document, encode_document};
use couch_handover::hybrid;
use couch_handover::model::Error;
use couch_handover::tokens::Tokenizer;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::ledger::{Ledger, LedgerFinding, ReviewerStatus};

pub const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Message {
    SessionInit(SessionInit),
    SessionReady(SessionReady),
    ReviewRequest(ReviewRequest),
    ReviewResponse(ReviewResponse),
    ContextResponse(ContextResponse),
    Continuation(Box<Continuation>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionInit {
    pub run_id: String,
    pub round: u32,
    pub request_id: String,
    pub snapshot_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionReady {
    pub run_id: String,
    pub round: u32,
    pub request_id: String,
    pub snapshot_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum Control {
    MoreParts { part: u32, parts: u32 },
    FormatCorrection { error: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewRequest {
    pub run_id: String,
    pub round: u32,
    pub request_id: String,
    pub snapshot_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<Control>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_snapshot_id: Option<String>,
    pub base: String,
    pub code_state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub criteria: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scope: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub out_of_scope: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resolutions: Vec<Resolution>,
    pub checks: Vec<Check>,
    pub artifacts: Vec<Artifact>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub splits: Vec<Split>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resolution {
    pub id: String,
    pub status: WorkStatus,
    pub evidence: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WorkStatus {
    Fixed,
    Disputed,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub name: String,
    pub status: CheckStatus,
    pub evidence_id: Option<String>,
    pub code_state: String,
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CheckStatus {
    Pass,
    Fail,
    NotRun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub id: String,
    pub kind: ArtifactKind,
    pub path: String,
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
    pub required: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ArtifactKind {
    FullPatch,
    DeltaPatch,
    CodePatch,
    Data,
    TestLog,
    FileContent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Split {
    pub artifact_id: String,
    pub path: String,
    pub sha256: String,
    pub part: u32,
    pub parts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewResponse {
    pub run_id: String,
    pub round: u32,
    pub request_id: String,
    pub snapshot_id: String,
    pub verdict: Verdict,
    pub findings: Vec<Finding>,
    pub resolved: Vec<Resolved>,
    pub requests: Vec<ContextRequest>,
    pub verification: Vec<Verification>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Verdict {
    Approve,
    ChangesRequested,
    NeedContext,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub id: String,
    pub severity: Severity,
    pub path: String,
    pub line: u32,
    pub issue: String,
    pub fix: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Severity {
    P0,
    P1,
    P2,
    P3,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resolved {
    pub id: String,
    pub status: ResolvedStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResolvedStatus {
    Resolved,
    Withdrawn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextRequest {
    pub id: String,
    pub kind: ContextKind,
    pub target: String,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ContextKind {
    FileRange,
    File,
    Evidence,
    FullPatch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verification {
    pub artifact_id: String,
    pub status: VerificationStatus,
    pub method: VerificationMethod,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VerificationStatus {
    Inspected,
    NotInspected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VerificationMethod {
    PatchReview,
    DataReview,
    Recalculation,
    Execution,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextResponse {
    pub run_id: String,
    pub round: u32,
    pub request_id: String,
    pub previous_request_id: String,
    pub snapshot_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<Control>,
    pub items: Vec<ContextItem>,
    pub artifacts: Vec<Artifact>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub splits: Vec<Split>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextItem {
    pub id: String,
    pub status: ContextStatus,
    pub artifact_id: Option<String>,
    pub sha256: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ContextStatus {
    Provided,
    AlreadyDelivered,
    Refused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Continuation {
    pub workflow_id: String,
    pub rotation_id: String,
    pub root_session_id: String,
    pub source_session_id: String,
    pub source_generation: u64,
    pub reason: RotationReason,
    pub observed_context_tokens: Option<u64>,
    pub worktree: String,
    pub code_state: Option<String>,
    pub run_id: Option<String>,
    pub provider: String,
    pub project_url: Option<String>,
    pub chat_url: Option<String>,
    pub round: Option<u32>,
    pub phase: String,
    pub snapshot_id: Option<String>,
    pub request_id: Option<String>,
    pub request_state: Option<String>,
    pub next_action: String,
    pub goal: Option<String>,
    pub scope: Vec<String>,
    pub constraints: Vec<String>,
    pub findings: Vec<LedgerFinding>,
    pub checks_to_repeat: Vec<String>,
    pub budgets: Vec<Budget>,
    pub messages: Vec<UserMessage>,
    pub omitted_turns: Vec<u64>,
    pub references: Vec<FileReference>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RotationReason {
    EntryContext,
    ContextLimit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub name: String,
    pub used: u64,
    pub limit: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserMessage {
    pub turn: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileReference {
    pub name: String,
    pub path: String,
    pub sha256: String,
}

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

impl Message {
    pub fn encode(&self) -> Result<String, Error> {
        encode(self)
    }

    pub fn decode(text: &str) -> Result<Self, Error> {
        decode(text)
    }
}

pub fn new_request_id() -> String {
    format!("req-{}", Uuid::new_v4())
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

pub fn is_repository_path(path: &str) -> bool {
    !path.contains(['\0', '\\'])
        && path
            .split('/')
            .all(|name| !name.trim().is_empty() && name != "." && name != "..")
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

pub(crate) fn encode(document: &impl Serialize) -> Result<String, Error> {
    let failed = || Error::document("ENCODE_FAILED", "the document could not be encoded");
    let Ok(Value::Object(fields)) = serde_json::to_value(document) else {
        return Err(failed());
    };
    let mut versioned = serde_json::Map::new();
    versioned.insert("v".to_owned(), json!(VERSION));
    versioned.extend(fields);
    let encoded = encode_document(Value::Object(versioned), Format::Toon, Tokenizer::O200kBase)?;
    String::from_utf8(encoded.bytes).map_err(|_| failed())
}

pub(crate) fn decode<T: for<'de> Deserialize<'de>>(text: &str) -> Result<T, Error> {
    if text.starts_with('{') || text.starts_with(hybrid::HEADER) {
        return Err(Error::document(
            "MESSAGE_NOT_TOON",
            "the document is JSON or hybrid text; only TOON is accepted",
        ));
    }
    let invalid = || {
        Error::document(
            "INVALID_TOON",
            "the text is not one complete strict TOON document",
        )
    };
    let Value::Object(mut fields) = decode_document(text).map_err(|_| invalid())? else {
        return Err(invalid());
    };
    if fields.shift_remove("v") != Some(json!(VERSION)) {
        return Err(Error::document(
            "UNKNOWN_VERSION",
            format!("v must be {VERSION}"),
        ));
    }
    serde_json::from_value(Value::Object(fields)).map_err(|error| broken_field(&error.to_string()))
}

fn broken_field(problem: &str) -> Error {
    if problem.starts_with("missing field") {
        return Error::document("MISSING_FIELD", problem);
    }
    let allowed = problem
        .rsplit_once(", expected ")
        .map_or("another value", |(_, allowed)| allowed);
    if problem.starts_with("unknown field") {
        return Error::document("UNKNOWN_FIELD", format!("a field is not {allowed}"));
    }
    Error::document("INVALID_VALUE", format!("a value is not {allowed}"))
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
