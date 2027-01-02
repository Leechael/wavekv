//! A reopened store holds what it held before, from its log and from snapshot and log.

use rand::{rngs::StdRng, Rng, SeedableRng};
use std::collections::HashMap;
use std::path::Path;
use wavekv::node::Node;
use wavekv::sync::SyncEnvelope;
use wavekv::types::{Entry, Metadata, NodeId};

fn open(dir: &Path, peers: &[NodeId]) -> Node {
    Node::new_with_persistence(1, peers.to_vec(), dir).unwrap()
}

fn peers(node: &Node) -> Vec<NodeId> {
    let mut peers = node.read().get_peers();
    peers.sort_unstable();
    peers
}

/// Every id in `acks` is a member, as in a cluster where all nodes know each other.
fn hear(node: &Node, peer: NodeId, acks: HashMap<NodeId, u64>) {
    let mut env = SyncEnvelope::new(peer, Vec::new());
    env.acks = acks;
    node.write().apply_envelope(env).unwrap();
}

#[test]
fn a_collected_tombstone_stays_gone_after_a_reopen() {
    for snapshot_first in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let node = open(dir.path(), &[2]);
        if snapshot_first {
            node.persist().unwrap();
        }
        node.write().put("k".to_string(), b"v".to_vec()).unwrap();
        node.write().delete("k".to_string()).unwrap();
        hear(&node, 2, HashMap::from([(1, 2)]));
        assert_eq!(node.write().collect_tombstone_garbage().unwrap(), 0);
        assert_eq!(node.write().collect_tombstone_garbage().unwrap(), 1);
        drop(node);

        let node = open(dir.path(), &[2]);
        assert!(node.read().get_all_including_tombstones().is_empty());
    }
}

#[test]
fn a_peer_added_and_removed_stays_removed_after_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let node = open(dir.path(), &[2]);
    assert!(node.write().add_peer(3).unwrap());
    assert!(node.write().remove_peer(3).unwrap());
    drop(node);
    assert_eq!(peers(&open(dir.path(), &[2])), [2]);
}

/// A node that forgets a peer no longer waits for its acks, and collects tombstones too early.
#[test]
fn a_configured_peer_removed_and_added_again_is_known_after_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let node = open(dir.path(), &[2, 3]);
    assert!(node.write().remove_peer(3).unwrap());
    assert!(node.write().add_peer(3).unwrap());
    drop(node);
    assert_eq!(peers(&open(dir.path(), &[2, 3])), [2, 3]);
}

#[test]
fn random_histories_survive_reopening() {
    let mut collected = 0;
    for seed in 0..25 {
        let mut rng = StdRng::seed_from_u64(seed);
        let dir = tempfile::tempdir().unwrap();
        let wal = dir.path().join("node_1.wal");
        let mut node = open(dir.path(), &[2, 3]);
        for step in 0..60 {
            let key = ["a", "b", "c"][rng.random_range(0..3)].to_string();
            let peer = rng.random_range(2..5);
            match rng.random_range(0..14) {
                0 => drop(node.write().put(key, b"v".to_vec()).unwrap()),
                1..=3 => drop(node.write().delete(key).unwrap()),
                4 => {
                    let value = rng.random_bool(0.5).then(|| b"w".to_vec());
                    let meta = Metadata::new(peer, rng.random_range(1..9), step);
                    node.write().sync(Entry::new(key, value, meta)).unwrap();
                }
                5 => drop(node.write().add_peer(peer).unwrap()),
                6 => drop(node.write().remove_peer(peer).unwrap()),
                7 | 8 => {
                    let known = peers(&node);
                    for &peer in &known {
                        let members = known.iter().chain(&[1]);
                        hear(&node, peer, members.map(|id| (*id, 100)).collect());
                    }
                }
                9..=11 => collected += node.write().collect_tombstone_garbage().unwrap(),
                choice => {
                    let before = node.read().get_all_including_tombstones();
                    let members = peers(&node);
                    if choice == 13 {
                        let log = std::fs::read(&wal).unwrap();
                        node.persist().unwrap();
                        if rng.random_bool(0.5) {
                            // It stopped after writing the snapshot and before cutting the log.
                            drop(node);
                            std::fs::write(&wal, log).unwrap();
                        }
                    }
                    node = open(dir.path(), &[2, 3]);
                    let case = format!("seed {seed}, step {step}");
                    let after = node.read().get_all_including_tombstones();
                    assert!(after == before, "{case}: {after:?}, before {before:?}");
                    assert_eq!(peers(&node), members, "{case}");
                }
            }
        }
    }
    assert!(collected > 40, "{collected}");
}
