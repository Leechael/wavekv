//! `compute_delta` against a plain model: filter the store, sort it, cut it into pages.

use rand::{rngs::StdRng, Rng, SeedableRng};
use std::collections::HashMap;
use wavekv::delta::compute_delta;
use wavekv::ops::{CoreState, StateOp};
use wavekv::types::{Entry, Metadata};

const NODES: [u32; 4] = [0, 1, 2, u32::MAX];
const SEQS: [u64; 7] = [0, 1, 2, 3, 4, u64::MAX - 1, u64::MAX];

fn weight(entry: &Entry) -> usize {
    entry.key.len() + entry.value.as_ref().map_or(0, Vec::len) + 32
}

fn slot(entry: &Entry) -> (u32, u64) {
    (entry.meta.node, entry.meta.seq)
}

/// A store where keys are overwritten, and several keys have the same (node, seq).
fn random_state(rng: &mut StdRng, id: u32) -> CoreState {
    let mut state = CoreState::new(id, Vec::new());
    for _ in 0..rng.random_range(0..30) {
        let key = "k".repeat(rng.random_range(0..3)) + ["a", "b", "c", "d"][rng.random_range(0..4)];
        let value = rng
            .random_bool(0.7)
            .then(|| vec![7; rng.random_range(0..40)]);
        let node = NODES[rng.random_range(0..4)];
        let seq = SEQS[rng.random_range(0..7)];
        let meta = Metadata::new(node, seq, 0);
        state.execute(StateOp::Set(Entry::new(key, value, meta)));
    }
    state
}

#[test]
fn pages_give_what_is_above_the_acks_once_and_in_order() {
    for seed in 0..3000 {
        let mut rng = StdRng::seed_from_u64(seed);
        let state = random_state(&mut rng, 1);
        let mut acks = HashMap::new();
        for node in NODES {
            if rng.random_bool(0.7) {
                acks.insert(node, SEQS[rng.random_range(0..7)]);
            }
        }
        let mut owed: Vec<Entry> = state.data().values().cloned().collect();
        owed.retain(|it| it.meta.seq > acks.get(&it.meta.node).copied().unwrap_or(0));
        owed.sort_by(|a, b| (slot(a), &a.key).cmp(&(slot(b), &b.key)));

        let max_entries = rng.random_range(0..6);
        let max_bytes = rng.random_range(0..250);
        let mut cursor = None;
        loop {
            // The model of one page: entries of one (node, seq) stay together, the first ones
            // always fit, and it ends before the first entry that is over a limit.
            let mut count = 0;
            let mut bytes = 0;
            for entry in &owed {
                let same = count > 0 && slot(&owed[count - 1]) == slot(entry);
                if count > 0 && !same && (count >= max_entries || bytes + weight(entry) > max_bytes)
                {
                    break;
                }
                count += 1;
                bytes += weight(entry);
            }
            let (data, index) = (state.data(), state.origin_index());
            let delta = compute_delta(data, index, &acks, cursor, max_entries, max_bytes);
            assert!(delta.entries == owed[..count], "seed {seed}");
            owed.drain(..count);
            let Some(page) = delta.page else {
                assert!(
                    owed.is_empty(),
                    "seed {seed}: the last page is not complete"
                );
                break;
            };
            assert!(!page.last && !owed.is_empty(), "seed {seed}");
            assert_eq!(page.cursor, slot(delta.entries.last().unwrap()));
            cursor = Some(page.cursor);
        }
    }
}

#[test]
fn max_own_seq_is_the_highest_in_the_store() {
    for seed in 0..3000 {
        let id = NODES[seed as usize % 4];
        let state = random_state(&mut StdRng::seed_from_u64(seed), id);
        let own = state.data().values().filter(|it| it.meta.node == id);
        let highest = own.map(|it| it.meta.seq).max().unwrap_or(0);
        assert_eq!(state.max_own_seq(), highest, "seed {seed}");
    }
}
