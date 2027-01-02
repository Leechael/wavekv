//! How the core state takes an entry, raises an ack and recovers its own last seq.
//!
//! `formal/rattle` proves from this file which fields each function changes, and how. Its
//! contracts for these functions have to change with them.

use super::CoreState;
use crate::types::{Entry, NodeId};
use std::ops::Bound;

impl CoreState {
    pub(super) fn index_remove_for_key(&mut self, key: &str) {
        if let Some(existing) = self.data.get(key) {
            self.origin_index
                .remove(&(existing.meta.node, existing.meta.seq, key.to_string()));
        }
    }

    /// Hold `entry` for its key, whatever was held before.
    pub(super) fn set(&mut self, entry: Entry) {
        // A seq we authored is spent the moment it is written, and must never be
        // handed out again. The live index cannot testify to that — a peer
        // winning this key under LWW evicts our `(id, seq)` from it — but the
        // WAL record replayed here can, so bump on the way past. During normal
        // operation `alloc_entry_meta` has already advanced `next_seq`, making
        // this a no-op; it earns its keep only on replay. Over-counting (say, an
        // entry that claims our id but is not ours) skips a seq, which is
        // harmless; under-counting reissues one, which is silent write loss.
        if entry.meta.node == self.id {
            self.next_seq = self.next_seq.max(entry.meta.seq.saturating_add(1));
        }
        self.index_remove_for_key(&entry.key);
        self.origin_index
            .insert((entry.meta.node, entry.meta.seq, entry.key.clone()));
        self.data.insert(entry.key.clone(), entry);
        // Deliberately does NOT touch `acks`. Holding entry (n, s) does not
        // mean covering (n, s): an unseen (n, s') with s' < s may still be
        // needed. Acks move only via own writes or R1 batch-then-ack adoption.
    }

    /// Hold nothing for `key`.
    pub(super) fn clear(&mut self, key: &str) {
        self.index_remove_for_key(key);
        self.data.remove(key);
    }

    /// Raise `acks[origin]` monotonically. Lowering an ack is never done implicitly;
    /// see [`CoreState::reset_ack`] for the deliberate repair path.
    pub fn bump_ack(&mut self, origin: NodeId, seq: u64) {
        let slot = self.acks.entry(origin).or_insert(0);
        *slot = (*slot).max(seq);
    }

    /// Highest seq this node has ever authored, recovered from the live index.
    /// Replaces v1's scan over every log bucket plus the data map (RFC 3.7).
    pub fn max_own_seq(&self) -> u64 {
        let start = Bound::Included((self.id, 0, String::new()));
        let end = match self.id.checked_add(1) {
            Some(next) => Bound::Excluded((next, 0, String::new())),
            None => Bound::Unbounded,
        };
        self.origin_index
            .range((start, end))
            .next_back()
            .map(|(_, seq, _)| *seq)
            .unwrap_or(0)
    }
}
