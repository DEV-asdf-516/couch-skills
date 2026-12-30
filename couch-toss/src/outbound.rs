use std::sync::LazyLock;

use couch_handover::model::Error;
use couch_handover::redact::Redactor;
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

mod binary;

pub const APPROVALS_FILE: &str = "approvals.json";

const MOST_LINES: usize = 5;
const PATCH_HEADER: &str = "diff --git ";

const CREDENTIAL_FILE: &str = concat!(
    r"(?i)(?:^|/)(?:\.env(?:\.[^/]*)?|\.envrc|\.netrc|_netrc|\.npmrc|\.pypirc|\.pgpass|\.htpasswd",
    r"|\.git-credentials|\.dockercfg|\.docker/config\.json|\.aws/(?:credentials|config)",
    r"|id_(?:rsa|dsa|ecdsa|ed25519)|credentials(?:\.[^/]*)?|secrets?\.(?:json|ya?ml|toml)",
    r"|service[-_]?account[^/]*\.json|[^/]*\.(?:pem|key|p12|pfx|jks|keystore|kdbx|ppk))",
    r"(?::[0-9]+-[0-9]+)?$",
);
const CREDENTIAL_TEMPLATE: &str = r"(?i)\.(?:example|sample|template)(?::[0-9]+-[0-9]+)?$";
const EMAIL_ADDRESS: &str =
    r"[A-Za-z0-9][A-Za-z0-9._%+-]*@(?:[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?\.)+[A-Za-z]{2,}";
const PHONE_NUMBER: &str = concat!(
    r"(?:^|[^0-9A-Za-z])(?:",
    r"\+[1-9][0-9]{0,2}[ .-]\(?[0-9]{1,4}\)?(?:[ .-]?[0-9]{2,4}){2,3}|\+[1-9][0-9]{9,14}",
    r"|\(?01[016789]\)?[ .-][0-9]{3,4}[ .-]?[0-9]{4}",
    r"|\(?0(?:2|[3-6][1-5]|70|50[0-9])(?:\)[ ]?|[ .-])[0-9]{3,4}[ .-][0-9]{4}",
    r"|(?:\([2-9][0-9]{2}\)[ ]?|[2-9][0-9]{2}[ .-])[0-9]{3}[.-][0-9]{4}",
    r")(?:$|[^0-9A-Za-z])",
    r"|(?:^|[^0-9A-Za-z.])01[016789][0-9]{7,8}(?:$|[^0-9A-Za-z])",
);

const MARKER: &str = "[REDACTED:";
const ASSIGNMENT_MARKER: &str = "[REDACTED:credential-assignment]";
const LEAST_LITERAL: usize = 8;
const QUOTES: [char; 3] = ['"', '\'', '`'];

const SETTINGS_FILE: &str =
    r"(?i)(?:(?:^|/)\.env(?:\.[^/]*)?|\.(?:env|ini|cfg|conf|properties|toml))(?::[0-9]+-[0-9]+)?$";
const STRUCTURED_FILE: &str = r"(?i)\.(?:ya?ml|json[c5l]?)(?::[0-9]+-[0-9]+)?$";
const CODE_FILE: &str = concat!(
    r"(?i)\.(?:rs|[cm]?[jt]s|[jt]sx|pyi?|go|java|kts?|scala|groovy|gradle|c|cc|cpp|cxx|h|hh|hpp|mm?",
    r"|cs|fs|vb|swift|rb|php|p[lm]|lua|r|dart|exs?|erl|hs|mli?|clj|jl|zig|nim|sql|css|scss|less",
    r"|html?|vue|svelte|astro|proto|graphql)(?::[0-9]+-[0-9]+)?$",
);
const SHELL_ASSIGNMENT: &str = r"(?:[A-Za-z0-9_-]=|--[A-Za-z0-9_-]+[ \t]+)$";
const DECLARED_STRING: &str = concat!(
    r#"^(?:[^="`;,(){}]*=[ \t]*)?"#,
    r#"(?:(?:br?|rb?|u8?|fr?|rf|cr?|L|@\$?|\$@?)#*)?(["'`])"#,
);
const REFERENCE: &str = concat!(
    r#"\$?\{\{[^{}"'`]*\}\}"#,
    r"|\$\{[A-Za-z_][A-Za-z0-9_.]*:?[-=+](?P<literal>[^{}]*)\}",
    r#"|\$\{[^{}"'`]*\}"#,
);
const VARIABLE: &str = r"^\$(?:env:)?[A-Za-z_][A-Za-z0-9_]*$";
const BLOCK_SCALAR: &str = r"^[|>][0-9+-]*$";

const RESERVED_DOMAINS: [&str; 7] = [
    "example.com",
    "example.org",
    "example.net",
    "example",
    "invalid",
    "test",
    "localhost",
];

static REDACTOR: LazyLock<Redactor> = LazyLock::new(Redactor::built_in);
static FILE_RULES: LazyLock<[Regex; 2]> =
    LazyLock::new(|| [CREDENTIAL_FILE, CREDENTIAL_TEMPLATE].map(built_in));
static FILE_KINDS: LazyLock<[(FileKind, Regex); 3]> = LazyLock::new(|| {
    [
        (FileKind::Settings, built_in(SETTINGS_FILE)),
        (FileKind::Structured, built_in(STRUCTURED_FILE)),
        (FileKind::Code, built_in(CODE_FILE)),
    ]
});
static SHELL_ASSIGNMENTS: LazyLock<Regex> = LazyLock::new(|| built_in(SHELL_ASSIGNMENT));
static DECLARED_STRINGS: LazyLock<Regex> = LazyLock::new(|| built_in(DECLARED_STRING));
static REFERENCES: LazyLock<Regex> = LazyLock::new(|| built_in(REFERENCE));
static VARIABLES: LazyLock<Regex> = LazyLock::new(|| built_in(VARIABLE));
static BLOCK_SCALARS: LazyLock<Regex> = LazyLock::new(|| built_in(BLOCK_SCALAR));
static EMAIL_ADDRESSES: LazyLock<Regex> = LazyLock::new(|| built_in(EMAIL_ADDRESS));
static PHONE_NUMBERS: LazyLock<Regex> = LazyLock::new(|| built_in(PHONE_NUMBER));

enum Content<'a> {
    Text(&'a [u8]),
    Image(&'a [u8]),
    Opaque,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileKind {
    Settings,
    Structured,
    Code,
    Other,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approvals {
    entries: Vec<Approval>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    path: String,
    sha256: String,
}

impl Approvals {
    pub fn allow(&mut self, path: &str, sha256: &str) -> Result<(), Error> {
        let is_hash = sha256.len() == 64
            && sha256
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        if path.is_empty() || !is_hash {
            return Err(Error::usage(
                "INVALID_APPROVAL",
                "an approval needs the path and the SHA-256 that BLOCKED_SECRET names",
            ));
        }
        if !self.holds(path, sha256) {
            self.entries.push(Approval {
                path: path.to_owned(),
                sha256: sha256.to_owned(),
            });
        }
        Ok(())
    }

    fn holds(&self, path: &str, sha256: &str) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.path == path && entry.sha256 == sha256)
    }
}

struct Part<'a> {
    names: Vec<String>,
    bytes: &'a [u8],
    is_patch: bool,
}

pub fn scan(path: &str, bytes: &[u8], approvals: &Approvals) -> Result<(), Error> {
    let mut problems = Vec::new();
    for part in parts(path, bytes) {
        let found = part.hits();
        let name = part.name();
        let hash = sha256(part.bytes);
        if !found.is_empty() && !approvals.holds(name, &hash) {
            problems.push(format!("{name}: {} (sha256 {hash})", found.join(", ")));
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    Err(Error::document("BLOCKED_SECRET", problems.join("; ")))
}

// Match a single finding in the stored scanner output. Rendered reports may
// have redactions and must never be used as the source of an approval.
pub(crate) fn reported(message: &str, path: &str, hash: &str) -> bool {
    let suffix = format!(" (sha256 {hash})");
    message.split("; ").any(|item| {
        item.strip_suffix(&suffix)
            .and_then(|hit| hit.rsplit_once(": "))
            .is_some_and(|(name, _)| name == path)
    })
}

pub fn unscanned(path: &str, bytes: &[u8]) -> Vec<String> {
    let parts = parts(path, bytes).into_iter();
    parts
        .filter(|part| !matches!(part.content(), Content::Text(_)))
        .map(|part| part.name().to_owned())
        .collect()
}

pub fn screen(text: &str) -> String {
    let text = REDACTOR.text(text);
    let text = EMAIL_ADDRESSES.replace_all(&text, "[REDACTED:email-address]");
    let text = PHONE_NUMBERS.replace_all(&text, |found: &Captures| {
        let found = &found[0];
        let start = found.find(|c: char| c.is_ascii_digit() || c == '+' || c == '(');
        let end = found.rfind(|c: char| c.is_ascii_digit()).map(|end| end + 1);
        let (start, end) = (start.unwrap_or(0), end.unwrap_or(found.len()));
        format!(
            "{}[REDACTED:phone-number]{}",
            &found[..start],
            &found[end..]
        )
    });
    text.into_owned()
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Part<'_> {
    fn name(&self) -> &str {
        &self.names[0]
    }

    fn content(&self) -> Content<'_> {
        let is_text = |bytes: &[u8]| !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok();
        if !self.is_patch && binary::is_image(self.bytes) {
            return Content::Image(&[]);
        }
        let marker = b"\nGIT binary patch\n";
        let start = self.is_patch.then(|| {
            let mut windows = self.bytes.windows(marker.len());
            windows.position(|window| window == marker)
        });
        if let Some(end) = start.flatten().map(|start| start + marker.len()) {
            let (header, hunks) = self.bytes.split_at(end);
            let hunks = std::str::from_utf8(hunks);
            return match is_text(header) && hunks.is_ok_and(binary::holds_only_images) {
                true => Content::Image(header),
                false => Content::Opaque,
            };
        }
        match is_text(self.bytes) {
            true => Content::Text(self.bytes),
            false => Content::Opaque,
        }
    }

    fn hits(&self) -> Vec<String> {
        let mut hits = Vec::new();
        let [credential_file, template] = &*FILE_RULES;
        let is_credential_file =
            |name: &String| credential_file.is_match(name) && !template.is_match(name);
        if self.names.iter().any(is_credential_file) {
            hits.push("credential-file-name".to_owned());
        }
        let text = match self.content() {
            Content::Text(text) | Content::Image(text) => text,
            Content::Opaque => {
                hits.push("binary-not-scanned".to_owned());
                if self.bytes.contains(&0) {
                    return hits;
                }
                self.bytes
            }
        };
        let text = String::from_utf8_lossy(text);
        let lines: Vec<_> = text
            .lines()
            .map(|line| match self.is_patch {
                true => line.strip_prefix(['+', '-', ' ']).unwrap_or(line),
                false => line,
            })
            .collect();
        let text = lines.join("\n");
        let redacted = REDACTOR.text(&text);
        if redacted != text {
            let kind = self.kind();
            let is_hit = |line: &str| holds_credential(line, kind);
            let by_line: Vec<_> = lines.iter().map(|line| REDACTOR.text(line)).collect();
            let spans_lines = redacted != by_line.join("\n");
            if spans_lines || lines.iter().any(|line| is_hit(line)) {
                hits.push(describe("credential", &lines, is_hit));
            }
        }
        let personal_data = [
            ("email-address", holds_email_address as fn(&str) -> bool),
            ("phone-number", |line| PHONE_NUMBERS.is_match(line)),
        ];
        for (rule, is_hit) in personal_data {
            if lines.iter().any(|line| is_hit(line)) {
                hits.push(describe(rule, &lines, is_hit));
            }
        }
        hits
    }

    fn kind(&self) -> FileKind {
        let is_kind = |pattern: &Regex| self.names.iter().any(|name| pattern.is_match(name));
        let known = FILE_KINDS.iter().find(|(_, pattern)| is_kind(pattern));
        known.map_or(FileKind::Other, |(kind, _)| *kind)
    }
}

fn holds_credential(line: &str, kind: FileKind) -> bool {
    let redacted = REDACTOR.text(line);
    if redacted == line {
        return false;
    }
    let found = redacted.matches(MARKER).count();
    if line.contains(MARKER) || redacted.matches(ASSIGNMENT_MARKER).count() != found {
        return true;
    }
    let mut kept = redacted.split(ASSIGNMENT_MARKER).peekable();
    let mut start = kept.next().map_or(0, str::len);
    while let Some(next) = kept.next() {
        let rest = &line[start..];
        let length = match kept.peek() {
            Some(_) => rest.find(next),
            None => rest.strip_suffix(next).map(str::len),
        };
        let Some(length) = length.filter(|length| *length > 0) else {
            return true;
        };
        if is_literal(&line[..start], rest, length, kind) {
            return true;
        }
        start += length + next.len();
    }
    false
}

fn is_literal(before: &str, rest: &str, length: usize, kind: FileKind) -> bool {
    let (value, after) = rest.split_at(length);
    if value.ends_with('\\') {
        return true;
    }
    if let Some(quote) = before
        .chars()
        .next_back()
        .filter(|one| QUOTES.contains(one))
    {
        if closes_string(before, rest, quote) {
            return false;
        }
        return after.is_empty() || is_long(value);
    }
    let is_shell_assignment = SHELL_ASSIGNMENTS.is_match(before);
    match kind {
        FileKind::Settings => is_long_setting(before, rest),
        FileKind::Structured if !is_shell_assignment => is_long_setting(before, rest),
        FileKind::Structured => is_long_word(rest),
        FileKind::Code => is_declared_string(rest),
        FileKind::Other => is_declared_string(rest) || (is_shell_assignment && is_long_word(rest)),
    }
}

fn closes_string(before: &str, rest: &str, quote: char) -> bool {
    let head = &before[..before.len() - quote.len_utf8()];
    let count = |text: &str| {
        let escaped = text.matches(&format!("\\{quote}")).count();
        text.matches(quote).count() - escaped
    };
    let follows_string = rest.trim_start().starts_with([
        '+', ',', ')', ';', ']', '}', '.', '?', ':', '&', '|', '%', '<',
    ]);
    !head.ends_with('\\') && follows_string && count(head) % 2 == 1 && count(rest).is_multiple_of(2)
}

fn is_declared_string(rest: &str) -> bool {
    let Some(opening) = DECLARED_STRINGS.captures(rest) else {
        return false;
    };
    let text = &rest[opening[0].len()..];
    let end = text.find(&opening[1]);
    end.is_none_or(|end| text[..end].ends_with('\\') || is_long(&text[..end]))
}

fn is_long_word(rest: &str) -> bool {
    let text = REFERENCES.replace_all(rest, "$literal");
    let word = text.split(char::is_whitespace).next().unwrap_or_default();
    is_long(word.trim_end_matches(QUOTES))
}

fn is_long_setting(before: &str, rest: &str) -> bool {
    let text = REFERENCES.replace_all(rest, "$literal");
    let mut value = text.split(" #").next().unwrap_or_default().trim();
    if before.contains('{') {
        value = value.split([',', '}']).next().unwrap_or_default().trim();
    }
    if before.trim_end().ends_with(':') {
        value = value.strip_suffix(',').unwrap_or(value);
    }
    let is_mapping = value.starts_with('{') && value.contains([':', '=']);
    BLOCK_SCALARS.is_match(value) || (!is_mapping && is_long(value))
}

fn is_long(value: &str) -> bool {
    let literal = REFERENCES.replace_all(value, "$literal");
    let is_call = literal.starts_with("$(");
    let name = literal.trim_end_matches(['"', '\'', '`', ';', ',', ')']);
    !is_call && !VARIABLES.is_match(name) && literal.chars().count() >= LEAST_LITERAL
}

fn holds_email_address(line: &str) -> bool {
    EMAIL_ADDRESSES.find_iter(line).any(|address| {
        let (user, domain) = address.as_str().split_once('@').unwrap_or_default();
        let domain = domain.to_ascii_lowercase();
        let is_reserved = RESERVED_DOMAINS.iter().any(|reserved| {
            let parent = domain.strip_suffix(reserved);
            parent.is_some_and(|parent| parent.is_empty() || parent.ends_with('.'))
        });
        let has_path = line[address.end()..]
            .strip_prefix(':')
            .is_some_and(|path| path.starts_with(|first: char| !first.is_whitespace()));
        let is_ssh_user =
            (user == "git" && has_path) || line[..address.start()].ends_with("ssh://");
        !is_reserved && !is_ssh_user
    })
}

fn describe(rule: &str, lines: &[&str], is_hit: impl Fn(&str) -> bool) -> String {
    let numbered = lines.iter().enumerate();
    let hits: Vec<_> = numbered
        .filter(|(_, line)| is_hit(line))
        .map(|(index, _)| (index + 1).to_string())
        .collect();
    let shown = hits[..hits.len().min(MOST_LINES)].join(", ");
    match hits.len() {
        0 => rule.to_owned(),
        count if count > MOST_LINES => format!("{rule} in {count} lines, first {shown}"),
        _ => format!("{rule} in line {shown}"),
    }
}

fn parts<'a>(path: &str, bytes: &'a [u8]) -> Vec<Part<'a>> {
    if !bytes.starts_with(PATCH_HEADER.as_bytes()) {
        return vec![Part {
            names: vec![path.to_owned()],
            bytes,
            is_patch: false,
        }];
    }
    let mut starts = vec![0];
    for (index, _) in bytes.iter().enumerate().filter(|(_, byte)| **byte == b'\n') {
        if bytes[index + 1..].starts_with(PATCH_HEADER.as_bytes()) {
            starts.push(index + 1);
        }
    }
    let ends = starts[1..].iter().copied().chain([bytes.len()]);
    let sections = starts.iter().zip(ends);
    sections
        .map(|(start, end)| {
            let bytes = &bytes[*start..end];
            Part {
                names: patched_names(bytes),
                bytes,
                is_patch: true,
            }
        })
        .collect()
}

fn patched_names(section: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(section);
    let head = text.lines().take_while(|line| !line.starts_with("@@"));
    let mut renamed = Vec::new();
    for line in head {
        if let Some(name) = line.strip_prefix("rename to ") {
            renamed.insert(0, name.trim_matches('"').to_owned());
        }
        if let Some(name) = line.strip_prefix("rename from ") {
            renamed.push(name.trim_matches('"').to_owned());
        }
    }
    if !renamed.is_empty() {
        return renamed;
    }
    let names = text.lines().next().unwrap_or_default();
    let names = names.strip_prefix(PATCH_HEADER).unwrap_or(names);
    let middle = names.len() / 2;
    let name = names.get(middle + 1..).unwrap_or(names).trim_matches('"');
    vec![name.strip_prefix("b/").unwrap_or(name).to_owned()]
}

fn built_in(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the pattern is valid")
}
