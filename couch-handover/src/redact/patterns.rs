use std::ops::Range;

use regex::Regex;

pub(super) const PRIVATE_KEY: &str = concat!(
    r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----(?:",
    r"[\s\S]*?-----END [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----",
    r"|(?:(?:\s|\\[nrt]|[0-9]+→)*[A-Za-z-]+: [^\r\n\\]*)*",
    r"(?:(?:\s|\\[nrt]|[0-9]+→)*[A-Za-z0-9+/=]{40,})+",
    r"(?:(?:\s|\\[nrt]|[0-9]+→)*[A-Za-z0-9+/=]+)?)",
);

pub(super) const AUTHORIZATION_HEADER: &str = concat!(
    r#"(?i)(?:proxy-)?authorization(?:\\*["'`])?[ \t]*[:=][ \t]*(?:\\*["'`])?(?:"#,
    r"(?:digest|oauth|hawk|aws4-hmac-sha256)[ \t][^\r\n]*",
    r"|(?:basic|bearer|token|negotiate|ntlm|api-?key)[ \t]+[A-Za-z0-9._~+/=:|%@!*-]+",
    r"|(?:[A-Za-z][A-Za-z0-9_-]*[ \t]+)?[A-Za-z0-9._~+/=:|%@!*-]{8,})",
);

pub(super) const BEARER_TOKEN: &str = concat!(
    r"(?i)(?-u:\b)bearer[ \t]+(?:[A-Za-z0-9._~+/=-]{16,}",
    r"|[A-Za-z._~+/=-]*[0-9][A-Za-z0-9._~+/=-]*)",
);

pub(super) const API_KEY: &str = concat!(
    r"(?-u:\b)(?:sk-[A-Za-z0-9_-]{16,}",
    r"|[rs]k_(?:live|test)_[A-Za-z0-9]{10,}",
    r"|whsec_[A-Za-z0-9+/=]{16,}",
    r"|gh[pousr]_[A-Za-z0-9]{20,}",
    r"|github_pat_[A-Za-z0-9_]{20,}",
    r"|glpat-[A-Za-z0-9_-]{16,}",
    r"|xox[a-z]-[A-Za-z0-9-]{10,}",
    r"|xapp-[A-Za-z0-9-]{10,}",
    r"|(?:AKIA|ASIA)[A-Z0-9]{16}",
    r"|AIza[A-Za-z0-9_-]{35}",
    r"|ya29\.[A-Za-z0-9_-]{20,}",
    r"|GOCSPX-[A-Za-z0-9_-]{20,}",
    r"|npm_[A-Za-z0-9]{30,}",
    r"|hf_[A-Za-z0-9]{30,}",
    r"|pypi-[A-Za-z0-9_-]{30,}",
    r"|SG\.[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}",
    r"|eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]*)",
);

pub(super) const CREDENTIAL_NAME: &str = concat!(
    r"(?:password|passwd|passphrase|[_-]pwd|secret",
    r"|(?:api|access|private|secret)[_-]?key|secret[_-]?key[_-]?base",
    r"|token|credentials?)(?:[_-]?[0-9]+)?",
);

pub(super) fn assignment_pattern(name: &str) -> String {
    let quote = r#"(?:\\*["'`])?"#;
    format!(r"(?i)(?:{name}{quote}[ \t]*(?::=|=>|[:=])[ \t]*|--(?:[a-z0-9]+-)*{name}[ \t]+){quote}")
}

pub(super) fn assigned_values(assignment: &Regex, text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut values = Vec::new();
    let mut position = 0;
    while let Some(found) = assignment.find_at(text, position) {
        position = found.end();
        let start = found.end();
        let is_comparison_or_path = matches!(bytes.get(start), Some(b'=' | b':'));
        if is_comparison_or_path {
            continue;
        }
        let quote = bytes[start - 1];
        let end = if matches!(quote, b'"' | b'\'' | b'`') {
            quoted_end(bytes, start, quote)
        } else {
            unquoted_end(text, start)
        };
        if end > start {
            values.push(start..end);
            position = end;
        }
    }
    values
}

fn quoted_end(bytes: &[u8], start: usize, quote: u8) -> usize {
    let backslashes = |end: usize, floor: usize| {
        let before = bytes[floor..end].iter().rev();
        before.take_while(|byte| **byte == b'\\').count()
    };
    let level = backslashes(start - 1, 0);
    for (position, byte) in bytes.iter().enumerate().skip(start) {
        if *byte == b'\n' {
            return position;
        }
        if *byte == quote {
            let escapes = backslashes(position, start);
            if escapes <= level {
                return position - escapes;
            }
        }
    }
    bytes.len()
}

fn unquoted_end(text: &str, start: usize) -> usize {
    let value = text[start..]
        .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`'))
        .next()
        .unwrap_or_default();
    start + value.trim_end_matches('\\').len()
}

pub(super) fn built_in_regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a built-in redaction pattern compiles")
}
