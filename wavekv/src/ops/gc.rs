//! Which tombstones a GC call removes, and which it only marks for the next call.
//!
//! `formal/rattle` proves from this file that a tombstone stays until every peer has
//! acknowledged it, and for one more call, unless there is no peer. Its contracts have to
//! change with it.

use super::{CoreState, Marks};
use crate::types::{Metadata, NodeId};
use std::collections::HashMap;

impl CoreState {
    /// Every member but `id`.
    pub(crate) fn others(&self, id: NodeId) -> Vec<NodeId> {
        let mut others = Vec::new();
        for member in &self.members {
            if *member != id {
                others.push(*member);
            }
        }
        others
    }

    /// The lowest ack for `origin` among these peers, if each of them reported one.
    fn watermark(&self, peers: &[NodeId], origin: NodeId) -> Option<u64> {
        let mut low = u64::MAX;
        for peer in peers {
            let reported = *self.peer_acks.get(peer)?.get(&origin)?;
            low = low.min(reported);
        }
        Some(low)
    }

    fn is_covered(&self, peers: &[NodeId], meta: &Metadata) -> bool {
        match self.watermark(peers, meta.node) {
            Some(low) => low >= meta.seq,
            None => false,
        }
    }

    /// The keys to clear now. `marks` has the tombstones that the last call found covered,
    /// and then those that this one finds.
    pub(crate) fn due(&self, peers: &[NodeId], marks: &mut Marks) -> Vec<String> {
        let mut due = Vec::new();
        if peers.is_empty() {
            // A single-node cluster has nobody to resurrect from.
            for (key, entry) in self.data.iter() {
                if entry.value.is_none() {
                    due.push(key.clone());
                }
            }
            return due;
        }
        let mut found = HashMap::new();
        for (key, entry) in self.data.iter() {
            if entry.value.is_none() && self.is_covered(peers, &entry.meta) {
                if marks.get(key) == Some(&entry.meta) {
                    due.push(key.clone());
                }
                found.insert(key.clone(), entry.meta);
            }
        }
        *marks = found;
        due
    }
}
