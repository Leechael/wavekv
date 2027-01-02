//! Delta computation over the live data map (RFC 0001 sections 3.1, 3.7).
//!
//! A delta is `{ e in data : e.meta.seq > acks[e.meta.node] }`. Because each entry is
//! itself a one-element LWW map, a delta is a valid mini-state: applying it is a merge,
//! hence idempotent, commutative, and tolerant of loss, duplication and reordering.
//!
//! The full dump degenerates into "delta against an all-zero ack map", so bootstrap and
//! steady state share one code path — deleting v1's least-tested branch.

mod scan;

pub use scan::compute_delta;

use crate::types::{Entry, NodeId};
use serde::{Deserialize, Serialize};

/// Resume information for a delta that did not fit in one message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageInfo {
    /// Inclusive cursor: the last `(origin, seq)` carried by this page.
    pub cursor: (NodeId, u64),
    /// True on the final page. Per rule R2, a receiver may adopt the envelope's acks
    /// only from an unpaged envelope or from the final page.
    pub last: bool,
}

/// Result of a delta query.
#[derive(Debug, Clone)]
pub struct Delta {
    pub entries: Vec<Entry>,
    /// `None` when the delta is complete; `Some(page)` when it was truncated and the
    /// requester must ask again from `page.cursor`.
    pub page: Option<PageInfo>,
}

impl Delta {
    /// Whether the receiver is permitted to adopt the sender's ack map after merging
    /// this delta (rule R2).
    pub fn permits_ack_adoption(&self) -> bool {
        match &self.page {
            None => true,
            Some(page) => page.last,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::scan::entry_weight;
    use super::*;
    use crate::types::Metadata;
    use std::collections::{BTreeMap, BTreeSet, HashMap};

    fn entry(key: &str, node: NodeId, seq: u64) -> Entry {
        Entry::new(
            key.to_string(),
            Some(vec![0u8; 4]),
            Metadata::new(node, seq, seq as i64),
        )
    }

    type Index = BTreeSet<(NodeId, u64, String)>;

    fn build(entries: Vec<Entry>) -> (BTreeMap<String, Entry>, Index) {
        let mut data = BTreeMap::new();
        let mut index = BTreeSet::new();
        for e in entries {
            index.insert((e.meta.node, e.meta.seq, e.key.clone()));
            data.insert(e.key.clone(), e);
        }
        (data, index)
    }

    fn acks(pairs: &[(NodeId, u64)]) -> HashMap<NodeId, u64> {
        pairs.iter().copied().collect()
    }

    #[test]
    fn an_empty_ack_map_yields_the_whole_live_state() {
        let (data, index) = build(vec![entry("a", 1, 1), entry("b", 2, 7)]);
        let delta = compute_delta(&data, &index, &HashMap::new(), None, 100, 1 << 20);
        assert_eq!(
            delta.entries.len(),
            2,
            "bootstrap is just a delta against zero"
        );
        assert!(delta.permits_ack_adoption());
    }

    #[test]
    fn covered_origins_are_skipped() {
        let (data, index) = build(vec![entry("a", 1, 1), entry("b", 1, 2), entry("c", 2, 5)]);
        let delta = compute_delta(&data, &index, &acks(&[(1, 2)]), None, 100, 1 << 20);
        let keys: Vec<_> = delta.entries.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(keys, vec!["c"]);
    }

    #[test]
    fn seq_holes_are_not_treated_as_gaps() {
        // Origin 1 wrote seq 1..3 but only seq 3 survived; the rest were superseded.
        let (data, index) = build(vec![entry("k", 1, 3)]);
        let delta = compute_delta(&data, &index, &acks(&[(1, 0)]), None, 100, 1 << 20);
        assert_eq!(
            delta.entries.len(),
            1,
            "a hole is a superseded write, not missing data"
        );
    }

    /// The byte budget, pinned to an exact boundary.
    ///
    /// Entry-count paging was covered; the byte arithmetic was not, and "roughly the
    /// right number of entries came back" is satisfied by almost any weighting. Sizing
    /// each entry to weigh exactly 100 and setting the budget to exactly 200 makes the
    /// page break observable to the byte: two entries fit, the third does not, and the
    /// case `bytes + weight == max_bytes` is exercised rather than stepped over.
    #[test]
    fn the_byte_budget_breaks_the_page_at_an_exact_boundary() {
        // entry_weight = key.len() + value.len() + 32 = 2 + 66 + 32 = 100
        let sized = |key: &str, seq: u64| {
            Entry::new(
                key.to_string(),
                Some(vec![0u8; 66]),
                Metadata::new(1, seq, seq as i64),
            )
        };
        assert_eq!(
            entry_weight(&sized("ab", 1)),
            100,
            "the fixture below is calibrated to this weight"
        );

        let (data, index) = build(vec![
            sized("ab", 1),
            sized("cd", 2),
            sized("ef", 3),
            sized("gh", 4),
        ]);

        // Budget 200 admits exactly two: the second lands on `bytes + weight == 200`,
        // which must still fit, and the third would reach 300, which must not.
        let delta = compute_delta(&data, &index, &HashMap::new(), None, usize::MAX, 200);
        assert_eq!(
            delta.entries.len(),
            2,
            "an entry landing exactly on the budget still fits"
        );
        assert!(
            !delta.permits_ack_adoption(),
            "a truncated page is not final"
        );

        // Resuming picks up exactly where it stopped, still two at a time.
        let page = delta.page.expect("the scan was truncated");
        let next = compute_delta(
            &data,
            &index,
            &HashMap::new(),
            Some(page.cursor),
            usize::MAX,
            200,
        );
        assert_eq!(next.entries.len(), 2);
        assert_eq!(
            next.entries.first().map(|e| e.key.as_str()),
            Some("ef"),
            "the resumed page starts after the last included entry"
        );
    }

    #[test]
    fn pagination_resumes_without_loss_or_repetition() {
        let all: Vec<Entry> = (1..=10).map(|i| entry(&format!("k{i}"), 1, i)).collect();
        let (data, index) = build(all);

        let mut seen = Vec::new();
        let mut cursor = None;
        loop {
            let delta = compute_delta(&data, &index, &HashMap::new(), cursor, 3, 1 << 20);
            seen.extend(delta.entries.iter().map(|e| e.meta.seq));
            match delta.page {
                Some(page) => {
                    assert!(!page.last);
                    assert!(
                        !delta.permits_ack_adoption(),
                        "R2: no adoption mid-pagination"
                    );
                    cursor = Some(page.cursor);
                }
                None => break,
            }
        }
        assert_eq!(seen, (1..=10).collect::<Vec<_>>());
    }

    /// The cursor names an `(origin, seq)`, so a page that ended between two keys sharing
    /// one would make the resumed scan skip the second.
    #[test]
    fn a_page_does_not_end_between_keys_that_share_a_seq() {
        let (data, index) = build(vec![
            entry("a", 1, 1),
            entry("b", 1, 2),
            entry("c", 1, 2),
            entry("d", 1, 2),
            entry("e", 1, 3),
        ]);
        let keys = |delta: &Delta| -> Vec<String> {
            delta.entries.iter().map(|e| e.key.clone()).collect()
        };
        for (max_entries, max_bytes) in [(2, usize::MAX), (usize::MAX, 80)] {
            let page = |cursor| {
                compute_delta(
                    &data,
                    &index,
                    &HashMap::new(),
                    cursor,
                    max_entries,
                    max_bytes,
                )
            };
            let first = page(None);
            assert_eq!(keys(&first), ["a", "b", "c", "d"]);
            let cursor = first.page.expect("one entry is left").cursor;
            assert_eq!(cursor, (1, 2));
            let rest = page(Some(cursor));
            assert_eq!(keys(&rest), ["e"]);
            assert!(rest.page.is_none());
        }
    }

    #[test]
    fn an_oversized_entry_still_makes_progress() {
        let big = Entry::new(
            "big".to_string(),
            Some(vec![0u8; 1000]),
            Metadata::new(1, 1, 1),
        );
        let (data, index) = build(vec![big, entry("small", 1, 2)]);
        let delta = compute_delta(&data, &index, &HashMap::new(), None, 100, 10);
        assert_eq!(
            delta.entries.len(),
            1,
            "a single entry over the byte budget must still be emitted, not stall"
        );
        assert!(delta.page.is_some());
    }

    #[test]
    fn scanning_is_stable_across_interleaved_origins() {
        let (data, index) = build(vec![
            entry("a", 1, 1),
            entry("b", 2, 1),
            entry("c", 1, 2),
            entry("d", 3, 9),
        ]);
        let delta = compute_delta(&data, &index, &acks(&[(1, 1), (3, 9)]), None, 100, 1 << 20);
        let mut keys: Vec<_> = delta.entries.iter().map(|e| e.key.as_str()).collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["b", "c"]);
    }
}
