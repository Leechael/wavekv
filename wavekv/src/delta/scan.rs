//! The scan that picks the entries of one page.
//!
//! `formal/rattle` proves from this file that a page is the next part of what the peer is
//! owed, and that it ends within its limits and between two seqs. Its contracts for these
//! functions have to change with them.

use super::{Delta, PageInfo};
use crate::types::{Entry, NodeId};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Approximate on-wire cost of one entry, used only for page sizing.
pub(super) fn entry_weight(entry: &Entry) -> usize {
    // key + value + (node, seq, timestamp) + msgpack framing slack
    entry.key.len() + entry.value.as_ref().map_or(0, |v| v.len()) + 32
}

/// Compute the delta owed to a peer whose coverage is described by `acks`.
///
/// Walks `origin_index` in `(origin, seq)` order, seeking past whole origins the peer
/// has already covered instead of filtering them one entry at a time — so the cost is
/// `O(origins * log n + |delta|)`, not `O(n)`.
///
/// `start_after` resumes a paginated scan; pass `None` for a fresh query. The cursor names
/// an `(origin, seq)` and several keys may share one, so a page never ends between them: it
/// exceeds its budget instead, as the resumed scan would skip the rest.
pub fn compute_delta(
    data: &BTreeMap<String, Entry>,
    origin_index: &BTreeSet<(NodeId, u64, String)>,
    acks: &HashMap<NodeId, u64>,
    start_after: Option<(NodeId, u64)>,
    max_entries: usize,
    max_bytes: usize,
) -> Delta {
    let mut entries = Vec::new();
    let mut bytes = 0usize;
    let mut last_included: Option<(NodeId, u64)> = None;

    // Exclusive resume: begin just past the cursor.
    let start = match start_after {
        None => (NodeId::MIN, 0u64, String::new()),
        Some((origin, seq)) => match seq.checked_add(1) {
            Some(next) => (origin, next, String::new()),
            None => match origin.checked_add(1) {
                Some(next_origin) => (next_origin, 0, String::new()),
                None => {
                    return Delta {
                        entries,
                        page: None,
                    }
                }
            },
        },
    };
    let mut scan = origin_index.range(start..);

    loop {
        let Some(&(origin, seq, ref key)) = scan.next() else {
            // Scanned to the end: the delta is complete.
            return Delta {
                entries,
                page: None,
            };
        };

        let ack = acks.get(&origin).copied().unwrap_or(0);
        if seq <= ack {
            // This whole origin is covered up to `ack`; jump rather than scan.
            let next = match ack.checked_add(1) {
                Some(next) => (origin, next, String::new()),
                None => match origin.checked_add(1) {
                    Some(next_origin) => (next_origin, 0, String::new()),
                    None => {
                        return Delta {
                            entries,
                            page: None,
                        }
                    }
                },
            };
            scan = origin_index.range(next..);
            continue;
        }

        let Some(entry) = data.get(key) else {
            // origin_index is derived from data; a miss means the two drifted.
            debug_assert!(
                false,
                "origin_index references a key absent from data: {key}"
            );
            continue;
        };

        let weight = entry_weight(entry);
        // Always emit at least one entry, otherwise an oversized entry stalls the scan
        // forever at the same cursor.
        if last_included.is_some_and(|last| last != (origin, seq))
            && (entries.len() >= max_entries || bytes + weight > max_bytes)
        {
            return Delta {
                entries,
                page: Some(PageInfo {
                    cursor: last_included.unwrap_or((origin, seq)),
                    last: false,
                }),
            };
        }

        entries.push(entry.clone());
        bytes += weight;
        last_included = Some((origin, seq));
    }
}
