mod blocks;
mod graph;
mod mapping;
mod origin;
mod records;
mod rules;
#[cfg(test)]
mod tests;

use super::{Adapted, UnknownTypes};
use crate::model::Error;
use crate::snapshot::Snapshot;

use graph::Graph;
pub(super) use records::release_bodies;
use records::{Identity, find_unknown_types};
pub use records::{
    ancestors, head, is_record, recorded_cwd, recorded_time, session_id, start_call, started_agents,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct Context<'a> {
    pub branch: Option<&'a str>,
    pub allow_unknown: bool,
    pub earlier: &'a [&'a Snapshot],
    pub later: &'a [&'a Snapshot],
}

pub fn adapt(snapshot: &Snapshot, context: Context) -> Result<Adapted, Error> {
    let rows = &snapshot.rows;
    let mut unknown = UnknownTypes::default();
    for row in rows {
        find_unknown_types(row, &mut unknown)?;
    }
    unknown.check(context.allow_unknown)?;

    let graph = Graph::build(rows)?;
    let identity = Identity::of(rows)?;
    let path = graph.active_path(context.branch)?;
    let copied = graph.copied_into(context.later)?;
    let earlier_rows = context.earlier.iter().flat_map(|read| &read.rows);

    mapping::map(rows, unknown, identity, &graph, path, copied, earlier_rows)
}
