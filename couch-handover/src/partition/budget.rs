use std::ops::Range;

use serde_json::{Map, Value};

use super::{Boundary, EVENTS, REPEATED_FIELDS};
use crate::encode::{Smallest, encode_json, encode_smallest, verify_failed};
use crate::model::Error;
use crate::tokens::Tokenizer;

const MOST_ESTIMATED_BUDGETS: usize = 4;

pub(super) struct Splitter<'a> {
    fields: &'a Map<String, Value>,
    pub(super) events: &'a [Value],
    boundaries: &'a [Boundary],
    estimated_ends: Vec<usize>,
    budget: usize,
    tokenizer: Tokenizer,
}

impl<'a> Splitter<'a> {
    pub(super) fn new(
        fields: &'a Map<String, Value>,
        boundaries: &'a [Boundary],
        budget: usize,
        tokenizer: Tokenizer,
    ) -> Result<Self, Error> {
        let events = fields.get(EVENTS).and_then(Value::as_array);
        let events = events.ok_or_else(verify_failed)?;
        if events.len() != boundaries.len() {
            return Err(verify_failed());
        }
        let mut estimated_ends = Vec::with_capacity(events.len() + 1);
        let mut total = 0;
        estimated_ends.push(total);
        for event in events {
            total += tokenizer.count(&encode_json(event)?);
            estimated_ends.push(total);
        }
        Ok(Self {
            fields,
            events,
            boundaries,
            estimated_ends,
            budget,
            tokenizer,
        })
    }

    pub(super) fn next_part(
        &self,
        number: usize,
        start: usize,
    ) -> Result<(usize, Smallest), Error> {
        for level in [Boundary::Turn, Boundary::ToolGroup, Boundary::Event] {
            if let Some(found) = self.longest_part(number, start, level)? {
                return Ok(found);
            }
        }

        let end = self.events.len().min(start + 1);
        let part = self.encode(number, start..end)?;
        let tokens = part.choice.chosen_tokens();
        if tokens <= self.budget {
            return Ok((end, part));
        }
        let subject = match self.events.get(start) {
            Some(event) => format!(
                "event {} ({} line {}) alone",
                event["seq"],
                event["source_ref"]["file"].as_str().unwrap_or("-"),
                event["source_ref"]["line"]
            ),
            None => "a part without events".to_owned(),
        };
        Err(Error::document(
            "TOKEN_BUDGET_EXCEEDED",
            format!(
                "{subject} needs {tokens} tokens, more than --split-tokens {}; nothing is cut",
                self.budget
            ),
        ))
    }

    fn longest_part(
        &self,
        number: usize,
        start: usize,
        level: Boundary,
    ) -> Result<Option<(usize, Smallest)>, Error> {
        let estimate = |end: usize| self.estimated_ends[end] - self.estimated_ends[start];
        let most_estimated = self.budget.saturating_mul(MOST_ESTIMATED_BUDGETS);
        let is_allowed = |end: &usize| self.boundaries.get(*end).is_none_or(|b| *b >= level);
        let ends: Vec<usize> = (start + 1..=self.events.len())
            .take_while(|end| estimate(*end) <= most_estimated)
            .filter(is_allowed)
            .collect();

        let mut longest: Option<(usize, Smallest)> = None;
        let mut unfit = ends.len();
        let mut step = 1;
        let mut probe = ends
            .partition_point(|end| estimate(*end) <= self.budget)
            .saturating_sub(1);
        while longest.as_ref().map_or(0, |(index, _)| index + 1) < unfit {
            let part = self.encode(number, start..ends[probe])?;
            if part.choice.chosen_tokens() <= self.budget {
                longest = Some((probe, part));
            } else {
                unfit = probe;
            }
            probe = match &longest {
                None => unfit.saturating_sub(step),
                Some((index, _)) if unfit == ends.len() => (index + step).min(unfit - 1),
                Some((index, _)) => index + (unfit - index) / 2,
            };
            step *= 2;
        }
        Ok(longest.map(|(index, part)| (ends[index], part)))
    }

    fn encode(&self, number: usize, range: Range<usize>) -> Result<Smallest, Error> {
        let mut part = part_head(self.fields, number);
        part.insert(EVENTS.to_owned(), self.events[range].into());
        encode_smallest(&Value::Object(part), self.tokenizer)
    }
}

pub(super) fn part_head(document: &Map<String, Value>, number: usize) -> Map<String, Value> {
    let mut head: Map<String, Value> = REPEATED_FIELDS
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), document.get(*name)?.clone())))
        .collect();
    head.insert("part".to_owned(), number.into());
    head
}
