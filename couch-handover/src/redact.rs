mod document;
mod patterns;

use std::collections::HashSet;
use std::fs;
use std::ops::Range;
use std::path::Path;

use regex::Regex;
use serde::Deserialize;

use crate::model::{Counts, Error};

use patterns::{
    API_KEY, AUTHORIZATION_HEADER, BEARER_TOKEN, CREDENTIAL_NAME, PRIVATE_KEY, assigned_values,
    assignment_pattern, built_in_regex,
};

#[derive(Debug)]
pub struct Redactor {
    rules: Vec<Rule>,
    pub user_rules: u64,
    pub is_disabled: bool,
}

#[derive(Debug)]
struct Rule {
    id: String,
    pattern: Option<Regex>,
    assignment: Option<Regex>,
    key: Option<Regex>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UserRule {
    id: String,
    pattern: Option<String>,
    key: Option<String>,
}

impl Redactor {
    pub fn load(rule_file: Option<&Path>, is_disabled: bool) -> Result<Self, Error> {
        let mut redactor = Self::built_in();
        redactor.is_disabled = is_disabled;
        let Some(path) = rule_file else {
            return Ok(redactor);
        };
        let bytes = fs::read(path)
            .map_err(|_| invalid_rules("the --redact-rules file cannot be read".to_owned()))?;
        let user_rules: Vec<UserRule> = serde_json::from_slice(&bytes).map_err(|_| {
            invalid_rules(
                "the --redact-rules file is not a JSON array of {id, pattern} or {id, key} rules"
                    .to_owned(),
            )
        })?;

        let mut ids: HashSet<String> = redactor.rules.iter().map(|rule| rule.id.clone()).collect();
        let mut rules = Vec::new();
        for (index, user_rule) in user_rules.into_iter().enumerate() {
            let position = index + 1;
            if !ids.insert(user_rule.id.clone()) {
                return Err(invalid_rules(format!(
                    "redaction rule {position} repeats a rule id"
                )));
            }
            let rule = user_rule.compile();
            rules.push(
                rule.ok_or_else(|| {
                    invalid_rules(format!("redaction rule {position} is not valid"))
                })?,
            );
        }
        redactor.user_rules = rules.len() as u64;
        rules.append(&mut redactor.rules);
        redactor.rules = rules;
        Ok(redactor)
    }

    pub fn built_in() -> Self {
        let pattern = |id: &str, pattern: &str| Rule {
            id: id.to_owned(),
            pattern: Some(built_in_regex(pattern)),
            assignment: None,
            key: None,
        };
        Self {
            rules: vec![
                pattern("private-key", PRIVATE_KEY),
                pattern("authorization-header", AUTHORIZATION_HEADER),
                pattern("bearer-token", BEARER_TOKEN),
                pattern("api-key", API_KEY),
                Rule {
                    id: "credential-assignment".to_owned(),
                    pattern: None,
                    assignment: Some(built_in_regex(&assignment_pattern(CREDENTIAL_NAME))),
                    key: None,
                },
                Rule {
                    id: "credential-key".to_owned(),
                    pattern: None,
                    assignment: None,
                    key: Some(built_in_regex(&format!(
                        "(?i)(?:{CREDENTIAL_NAME}|authorization)$"
                    ))),
                },
            ],
            user_rules: 0,
            is_disabled: false,
        }
    }

    pub fn text(&self, text: &str) -> String {
        self.redact(text, &[], &mut Counts::default())
            .unwrap_or_else(|| text.to_owned())
    }

    fn redact(&self, text: &str, key_rules: &[usize], counts: &mut Counts) -> Option<String> {
        if self.is_disabled {
            return None;
        }
        let mut taken: Vec<(Range<usize>, &str)> = Vec::new();
        for (index, rule) in self.rules.iter().enumerate() {
            let found = rule.find(text, key_rules.contains(&index));
            let free = uncovered(&taken, found);
            if free.is_empty() {
                continue;
            }
            counts.add(&rule.id, free.len() as u64);
            taken.extend(free.into_iter().map(|range| (range, rule.id.as_str())));
            taken.sort_by_key(|(range, _)| range.start);
        }
        if taken.is_empty() {
            return None;
        }

        let mut redacted = String::new();
        let mut position = 0;
        for (range, id) in taken {
            redacted.push_str(&text[position..range.start]);
            redacted.push_str(&format!("[REDACTED:{id}]"));
            position = range.end;
        }
        redacted.push_str(&text[position..]);
        Some(redacted)
    }
}

impl UserRule {
    fn compile(self) -> Option<Rule> {
        let is_plain_id = (1..=64).contains(&self.id.len())
            && self
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
        if !is_plain_id {
            return None;
        }
        match (self.pattern, self.key) {
            (Some(pattern), None) => {
                let pattern = Regex::new(&pattern).ok()?;
                (!pattern.is_match("")).then_some(Rule {
                    id: self.id,
                    pattern: Some(pattern),
                    assignment: None,
                    key: None,
                })
            }
            (None, Some(key)) if !key.is_empty() => {
                let name = regex::escape(&key);
                let assignment = assignment_pattern(&format!("(?:^|[^A-Za-z0-9_-]){name}"));
                Some(Rule {
                    id: self.id,
                    pattern: None,
                    assignment: Some(Regex::new(&assignment).ok()?),
                    key: Some(Regex::new(&format!("(?i)^{name}$")).ok()?),
                })
            }
            _ => None,
        }
    }
}

impl Rule {
    fn find(&self, text: &str, is_under_key: bool) -> Vec<Range<usize>> {
        if is_under_key {
            return std::iter::once(0..text.len()).collect();
        }
        if let Some(pattern) = &self.pattern {
            return pattern.find_iter(text).map(|found| found.range()).collect();
        }
        let assignment = self.assignment.as_ref();
        assignment.map_or_else(Vec::new, |assignment| assigned_values(assignment, text))
    }
}

fn uncovered(taken: &[(Range<usize>, &str)], found: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut free = Vec::new();
    let mut first = 0;
    for range in found {
        while first < taken.len() && taken[first].0.end <= range.start {
            first += 1;
        }
        let mut start = range.start;
        for (covered, _) in &taken[first..] {
            if covered.start >= range.end {
                break;
            }
            if start < covered.start {
                free.push(start..covered.start);
            }
            start = start.max(covered.end);
        }
        if start < range.end {
            free.push(start..range.end);
        }
    }
    free
}

fn invalid_rules(message: String) -> Error {
    Error::usage("INVALID_REDACT_RULES", message)
}
