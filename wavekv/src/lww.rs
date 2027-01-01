//! The last-writer-wins rule: which of two entries for a key survives, and how a
//! local write is stamped so that it does.
//!
//! `formal/rattle` proves the order, `beats` and `stamp` from this file. Its contracts for
//! these functions have to change with them.

use crate::types::{Entry, Metadata};
use std::cmp::Ordering;

impl PartialOrd for Metadata {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Metadata {
    fn cmp(&self, other: &Self) -> Ordering {
        match self.timestamp.cmp(&other.timestamp) {
            Ordering::Equal => match self.node.cmp(&other.node) {
                Ordering::Equal => self.seq.cmp(&other.seq),
                node_ord => node_ord,
            },
            timestamp_ord => timestamp_ord,
        }
    }
}

/// Compare two entries using LWW (Last Write Wins) rules
pub fn compare_entries(entry1: &Entry, entry2: &Entry) -> Ordering {
    entry1.meta.cmp(&entry2.meta)
}

/// Whether `candidate` should replace what is currently held for its key.
///
/// The one place the LWW rule is spelled out, so a batch and a single merge
/// cannot drift apart on it.
pub(crate) fn beats(current: Option<&Entry>, candidate: &Entry) -> bool {
    match current {
        Some(current) => compare_entries(current, candidate) == std::cmp::Ordering::Less,
        None => true,
    }
}

/// The timestamp of a local write: wall time, but strictly above the entry held
/// for its key. A write must beat what its writer has already seen, or it would
/// win here while losing on every peer, which already covers the held entry.
pub(crate) fn stamp(now: i64, held: Option<&Entry>) -> i64 {
    match held {
        Some(existing) => now.max(existing.meta.timestamp.saturating_add(1)),
        None => now,
    }
}
