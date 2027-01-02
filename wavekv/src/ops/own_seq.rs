//! Which seqs of its own a node has used, as far as its state can tell.
//!
//! `formal/rattle` proves from this file that after a start `next_seq` is above all of them.
//! Its contracts have to change with it.

use super::CoreState;
use crate::types::NodeId;

impl CoreState {
    pub fn ack_for(&self, origin: NodeId) -> u64 {
        self.acks.get(&origin).copied().unwrap_or(0)
    }

    /// Raise `next_seq` above every seq that this node is known to have used.
    pub(crate) fn recover_next_seq(&mut self) {
        // `max_own_seq` scans the live index, which is not a record of what we authored:
        // an entry we wrote is evicted when a peer wins the key under LWW, or when its
        // tombstone is collected. Our own ack survives both — it advances on every local
        // write and never regresses — so it is the lower bound the index cannot supply.
        // Underestimating here reissues a seq that peers already cover, and they filter
        // the new write out as "already seen" with no error anywhere.
        let max_own = self.max_own_seq().max(self.ack_for(self.id));
        if max_own > 0 {
            self.next_seq = self.next_seq.max(max_own + 1);
        }
    }
}
