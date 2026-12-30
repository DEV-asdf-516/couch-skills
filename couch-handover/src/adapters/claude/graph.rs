use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::super::{identifier, text};
use super::blocks::message_blocks;
use crate::model::Error;
use crate::snapshot::{Row, Snapshot};

pub(super) struct Graph<'a> {
    rows: &'a [Row],
    pub(super) by_uuid: HashMap<&'a str, usize>,
    parents: HashSet<&'a str>,
    last: Option<usize>,
    pub(super) duplicates: HashSet<usize>,
}

impl<'a> Graph<'a> {
    pub(super) fn build(rows: &'a [Row]) -> Result<Self, Error> {
        let mut graph = Self {
            rows,
            by_uuid: HashMap::new(),
            parents: HashSet::new(),
            last: None,
            duplicates: HashSet::new(),
        };
        for (index, row) in rows.iter().enumerate() {
            let Some(uuid) = identifier(row, "uuid")? else {
                continue;
            };
            let parent = identifier(row, "parentUuid")?;
            let Some(&first) = graph.by_uuid.get(uuid) else {
                graph.parents.extend(parent);
                graph.by_uuid.insert(uuid, index);
                graph.last = Some(index);
                continue;
            };
            if !is_copy(&rows[first], row) {
                return Err(Error::source(
                    "DUPLICATE_CONFLICT",
                    format!(
                        "lines {} and {} share a uuid but differ",
                        rows[first].line, row.line
                    ),
                ));
            }
            graph.duplicates.insert(index);
        }
        Ok(graph)
    }

    pub(super) fn copied_into(&self, later: &[&Snapshot]) -> Result<HashSet<usize>, Error> {
        let mut copied = HashSet::new();
        for row in later.iter().flat_map(|snapshot| &snapshot.rows) {
            let uuid = text(&row.value, "uuid");
            let Some(&index) = uuid.and_then(|uuid| self.by_uuid.get(uuid)) else {
                continue;
            };
            if !is_copy_across_sessions(&self.rows[index], row) {
                return Err(Error::source(
                    "DUPLICATE_CONFLICT",
                    format!(
                        "line {} of an ancestor and line {} of a later session share a uuid but differ",
                        self.rows[index].line, row.line
                    ),
                ));
            }
            copied.insert(index);
        }
        Ok(copied)
    }

    pub(super) fn active_path(&self, branch: Option<&str>) -> Result<HashSet<usize>, Error> {
        let recorded_leaf = self.recorded_leaf()?;
        if let Some(branch) = branch {
            let selected = self.by_uuid.get_key_value(branch).filter(|(uuid, index)| {
                !self.parents.contains(*uuid) || recorded_leaf == Some(**index)
            });
            let Some((_, &leaf)) = selected else {
                return Err(Error::selection(
                    "BRANCH_NOT_FOUND",
                    "--branch does not name a leaf row of this session",
                ));
            };
            return self.path_to(leaf);
        }

        let Some(tail) = self.last else {
            return Ok(HashSet::new());
        };
        let tail = self.terminal(tail)?;
        let path = self.path_to(tail)?;
        match recorded_leaf {
            Some(leaf) if !path.contains(&leaf) => Err(Error::selection(
                "AMBIGUOUS_BRANCH",
                format!(
                    "the recorded leaf is not on the last path; select one with --branch: {}, {}",
                    self.uuid(leaf),
                    self.uuid(tail)
                ),
            )),
            _ => Ok(path),
        }
    }

    // A deferred attachment can be flushed after the assistant rows that
    // reference it. The usual case needs no reverse index. In the rare
    // out-of-order case, offer only leaves that --branch can actually select.
    fn terminal(&self, tail: usize) -> Result<usize, Error> {
        if !self.parents.contains(self.uuid(tail)) {
            return Ok(tail);
        }
        let mut children = HashMap::<&str, Vec<usize>>::new();
        for &index in self.by_uuid.values() {
            if let Some(parent) = text(&self.rows[index].value, "parentUuid") {
                children.entry(parent).or_default().push(index);
            }
        }
        let mut pending = vec![tail];
        let mut leaves = Vec::new();
        let mut visited = HashSet::new();
        while let Some(index) = pending.pop() {
            if !visited.insert(index) {
                return Err(self.broken_link(index));
            }
            match children.get(self.uuid(index)) {
                Some(next) => pending.extend(next),
                None => leaves.push(index),
            }
        }
        if let [leaf] = leaves.as_slice() {
            return Ok(*leaf);
        }
        leaves.sort_unstable();
        let choices = leaves
            .iter()
            .map(|&i| self.uuid(i))
            .collect::<Vec<_>>()
            .join(", ");
        Err(Error::selection(
            "AMBIGUOUS_BRANCH",
            format!("several leaves follow the last row; select one with --branch: {choices}"),
        ))
    }

    fn recorded_leaf(&self) -> Result<Option<usize>, Error> {
        let last_prompt = self
            .rows
            .iter()
            .rfind(|row| text(&row.value, "type") == Some("last-prompt"));
        let Some(row) = last_prompt else {
            return Ok(None);
        };
        let leaf = identifier(row, "leafUuid")?;
        Ok(leaf.and_then(|uuid| self.by_uuid.get(uuid)).copied())
    }

    fn path_to(&self, leaf: usize) -> Result<HashSet<usize>, Error> {
        let mut path = HashSet::new();
        let mut current = Some(leaf);
        while let Some(index) = current {
            if !path.insert(index) {
                return Err(self.broken_link(index));
            }
            let next = self.parent(index)?;
            let is_logical_link = identifier(&self.rows[index], "parentUuid")?.is_none();
            current = next.filter(|next| !(is_logical_link && path.contains(next)));
        }

        let messages: HashSet<&str> = path.iter().filter_map(|i| self.message_id(*i)).collect();
        let siblings = (0..self.rows.len())
            .filter(|index| self.is_first_copy(*index))
            .filter(|index| {
                self.message_id(*index)
                    .is_some_and(|id| messages.contains(id))
            });
        path.extend(siblings);

        let mut calls = HashSet::new();
        for index in &path {
            calls.extend(self.block_ids(*index, "assistant", "id")?);
        }
        for index in (0..self.rows.len()).filter(|index| self.is_first_copy(*index)) {
            let results = self.block_ids(index, "user", "tool_use_id")?;
            if results.iter().any(|id| calls.contains(id)) {
                path.insert(index);
            }
        }
        Ok(path)
    }

    pub(super) fn parent(&self, index: usize) -> Result<Option<usize>, Error> {
        if let Some(parent) = identifier(&self.rows[index], "parentUuid")? {
            let found = self.by_uuid.get(parent).copied();
            return found.map(Some).ok_or_else(|| self.broken_link(index));
        }
        self.logical_parent(index)
    }

    fn logical_parent(&self, index: usize) -> Result<Option<usize>, Error> {
        let row = &self.rows[index];
        if text(&row.value, "subtype") != Some("compact_boundary") {
            return Ok(None);
        }
        let logical = identifier(row, "logicalParentUuid")?;
        Ok(logical.and_then(|uuid| self.by_uuid.get(uuid)).copied())
    }

    fn is_first_copy(&self, index: usize) -> bool {
        self.rows[index].value.contains_key("uuid") && !self.duplicates.contains(&index)
    }

    fn message_id(&self, index: usize) -> Option<&'a str> {
        let row = &self.rows[index].value;
        if text(row, "type") != Some("assistant") {
            return None;
        }
        text(row.get("message")?.as_object()?, "id")
    }

    fn block_ids(&self, index: usize, record_type: &str, key: &str) -> Result<Vec<&'a str>, Error> {
        let row = &self.rows[index];
        if text(&row.value, "type") != Some(record_type) {
            return Ok(Vec::new());
        }
        let blocks = message_blocks(row)?;
        Ok(blocks
            .iter()
            .filter_map(|block| text(block.fields?, key))
            .collect())
    }

    fn uuid(&self, index: usize) -> &str {
        text(&self.rows[index].value, "uuid").unwrap_or_default()
    }

    fn broken_link(&self, index: usize) -> Error {
        Error::source(
            "BROKEN_PARENT_LINK",
            format!(
                "the parent of line {} is missing or forms a cycle",
                self.rows[index].line
            ),
        )
    }
}

fn is_copy(left: &Row, right: &Row) -> bool {
    ["type", "message", "attachment"]
        .iter()
        .all(|key| left.value.get(*key) == right.value.get(*key))
}

fn is_copy_across_sessions(ancestor: &Row, later: &Row) -> bool {
    let message_without_usage = |row: &Row| {
        let mut message = row.value.get("message").cloned();
        if let Some(Value::Object(fields)) = &mut message {
            fields.remove("usage");
        }
        message
    };
    ["type", "attachment"]
        .iter()
        .all(|key| ancestor.value.get(*key) == later.value.get(*key))
        && message_without_usage(ancestor) == message_without_usage(later)
}
