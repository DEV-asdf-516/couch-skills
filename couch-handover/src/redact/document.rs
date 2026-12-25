use serde_json::{Map, Value, json};

use super::Redactor;
use crate::model::{Counts, Error};

impl Redactor {
    pub fn document(&self, document: &mut Value) -> Result<(), Error> {
        let mut walk = Walk {
            redactor: self,
            counts: Counts::default(),
            has_changed: false,
        };
        let mut records = 0;
        let Some(sections) = document.as_object_mut() else {
            return Ok(());
        };
        for (name, section) in sections.iter_mut() {
            match (name.as_str(), section) {
                ("statistics", _) => {}
                ("events", Value::Array(events)) => {
                    for event in events {
                        walk.has_changed = false;
                        walk.event(event)?;
                        records += u64::from(walk.has_changed);
                    }
                }
                (name, section) => walk.metadata(name, section),
            }
        }
        document["statistics"]["redacted_records"] = json!(records);
        document["statistics"]["redactions"] = json!(walk.counts);
        Ok(())
    }
}

struct Walk<'a> {
    redactor: &'a Redactor,
    counts: Counts,
    has_changed: bool,
}

impl Walk<'_> {
    fn metadata(&mut self, name: &str, value: &mut Value) {
        const FIXED: [&str; 10] = [
            "exporter_version",
            "toon_spec_version",
            "provider",
            "compression",
            "source_host",
            "support_status",
            "relation",
            "status",
            "code",
            "kind",
        ];
        match value {
            Value::String(text) if !FIXED.contains(&name) => self.string(text, &[]),
            Value::Array(items) => items.iter_mut().for_each(|item| self.metadata(name, item)),
            Value::Object(fields) => fields
                .iter_mut()
                .for_each(|(name, field)| self.metadata(name, field)),
            _ => {}
        }
    }

    fn event(&mut self, event: &mut Value) -> Result<(), Error> {
        let line = event["source_ref"]["line"].clone();
        let Some(fields) = event.as_object_mut() else {
            return Ok(());
        };
        for (name, field) in fields.iter_mut() {
            if name != "content" {
                self.metadata(name, field);
                continue;
            }
            self.content(field).map_err(|KeyCollision| {
                Error::document(
                    "REDACTION_KEY_COLLISION",
                    format!("redaction makes two keys of one object equal, line {line}"),
                )
            })?;
        }
        Ok(())
    }

    fn content(&mut self, content: &mut Value) -> Result<(), KeyCollision> {
        match content {
            Value::Object(fields) => self.labelled(fields),
            Value::Array(blocks) => blocks.iter_mut().try_for_each(|block| self.content(block)),
            other => self.provider_value(other, &[]),
        }
    }

    fn labelled(&mut self, fields: &mut Map<String, Value>) -> Result<(), KeyCollision> {
        const FIXED: [&str; 1] = ["type"];
        const LABELS: [&str; 12] = [
            "type",
            "text",
            "media_type",
            "file_name",
            "body_omitted",
            "name",
            "input",
            "status",
            "output",
            "trigger",
            "summary",
            "tool_name",
        ];
        let mut redacted = Map::new();
        for (key, mut value) in std::mem::take(fields) {
            if !LABELS.contains(&key.as_str()) {
                self.provider_field(key, value, &[], &mut redacted)?;
                continue;
            }
            match (key.as_str(), &mut value) {
                (name, Value::String(_)) if FIXED.contains(&name) => {}
                ("output" | "summary", Value::Array(_)) => self.content(&mut value)?,
                _ => self.provider_value(&mut value, &[])?,
            }
            redacted.insert(key, value);
        }
        *fields = redacted;
        Ok(())
    }

    fn provider_value(
        &mut self,
        value: &mut Value,
        key_rules: &[usize],
    ) -> Result<(), KeyCollision> {
        match value {
            Value::String(text) => self.string(text, key_rules),
            Value::Array(items) => {
                for item in items {
                    self.provider_value(item, key_rules)?;
                }
            }
            Value::Object(fields) => {
                let recorded: Vec<String> = fields.keys().cloned().collect();
                let mut redacted = Map::new();
                for (key, value) in std::mem::take(fields) {
                    self.provider_field(key, value, key_rules, &mut redacted)?;
                }
                if redacted.keys().ne(recorded.iter()) {
                    let mut entries: Vec<(String, Value)> = redacted.into_iter().collect();
                    entries.sort_by(|(left, _), (right, _)| left.cmp(right));
                    redacted = entries.into_iter().collect();
                }
                *fields = redacted;
            }
            _ => {}
        }
        Ok(())
    }

    fn provider_field(
        &mut self,
        mut key: String,
        mut value: Value,
        key_rules: &[usize],
        fields: &mut Map<String, Value>,
    ) -> Result<(), KeyCollision> {
        let mut key_rules = key_rules.to_vec();
        for (index, rule) in self.redactor.rules.iter().enumerate() {
            if rule.key.as_ref().is_some_and(|name| name.is_match(&key)) {
                key_rules.push(index);
            }
        }
        self.provider_value(&mut value, &key_rules)?;
        self.string(&mut key, &[]);
        match fields.insert(key, value) {
            None => Ok(()),
            Some(_) => Err(KeyCollision),
        }
    }

    fn string(&mut self, text: &mut String, key_rules: &[usize]) {
        if let Some(redacted) = self.redactor.redact(text, key_rules, &mut self.counts) {
            *text = redacted;
            self.has_changed = true;
        }
    }
}

struct KeyCollision;
