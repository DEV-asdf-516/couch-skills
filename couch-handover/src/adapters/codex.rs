mod blocks;
mod entry;
mod mapping;
mod records;
mod rules;
#[cfg(test)]
mod tests;
mod thread;

use super::{Adapted, UnknownTypes};
use crate::model::Error;
use crate::snapshot::Snapshot;

use entry::{Entry, check_format, find_unknown_types};
pub(super) use records::release_bodies;
pub use records::{
    ancestor, head, is_record, recorded_cwd, recorded_time, session_id, started_agents,
};
use thread::Thread;

#[derive(Debug, Clone, Copy, Default)]
pub struct Context {
    pub allow_unknown: bool,
    pub end_ordinal: Option<u64>,
    pub is_base_read: bool,
}

pub fn adapt(snapshots: &[Snapshot], context: Context) -> Result<Adapted, Error> {
    let mut entries = Vec::with_capacity(snapshots.len());
    for snapshot in snapshots {
        let rows = snapshot.rows.iter().map(Entry::of);
        entries.push(rows.collect::<Result<Vec<_>, _>>()?);
    }
    check_format(&entries)?;
    let mut unknown = UnknownTypes::default();
    for entry in entries.iter().flatten() {
        find_unknown_types(entry, &mut unknown)?;
    }
    unknown.check(context.allow_unknown)?;

    let thread = Thread::join(&entries, context)?;
    mapping::map(&entries, unknown, &thread)
}
