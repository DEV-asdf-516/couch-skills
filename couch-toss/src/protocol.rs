mod messages;
mod validation;

use couch_handover::encode::{Format, decode_document, encode_document};
use couch_handover::hybrid;
use couch_handover::model::Error;
use couch_handover::tokens::Tokenizer;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

pub use messages::{
    Artifact, ArtifactKind, Budget, Check, CheckStatus, ContextItem, ContextKind, ContextRequest,
    ContextResponse, ContextStatus, Continuation, Control, FileReference, Finding, Message,
    Resolution, Resolved, ResolvedStatus, ReviewRequest, ReviewResponse, RotationReason,
    SessionInit, SessionReady, Severity, Split, UserMessage, Verdict, Verification,
    VerificationMethod, VerificationStatus, WorkStatus,
};
pub use validation::{Expected, check_reply_size, parse_ready, parse_response};

pub const VERSION: u32 = 1;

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

pub fn is_repository_path(path: &str) -> bool {
    !path.contains(['\0', '\\'])
        && path
            .split('/')
            .all(|name| !name.trim().is_empty() && name != "." && name != "..")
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
