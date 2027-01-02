//! Tombstone collection and the state digest, through the public API. `formal/rattle` proves the
//! decisions, but not that `node.rs` and `digest.rs` use them with the right arguments.

use rand::{rngs::StdRng, Rng, SeedableRng};
use std::collections::{BTreeMap, HashMap};
use wavekv::node::Node;
use wavekv::sync::SyncEnvelope;
use wavekv::types::{Entry, Metadata};
use wavekv::StateDigest;

fn entry(key: &str, value: Option<&[u8]>, meta: (u32, u64, i64)) -> Entry {
    let meta = Metadata::new(meta.0, meta.1, meta.2);
    Entry::new(key.to_string(), value.map(<[u8]>::to_vec), meta)
}

fn hear(node: &Node, peer: u32, acks: &HashMap<u32, u64>, entries: Vec<Entry>) {
    let mut env = SyncEnvelope::new(peer, Vec::new());
    env.acks = acks.clone();
    env.entries = entries;
    node.write().apply_envelope(env).unwrap();
}

/// Nodes of different versions compare digests, so these values never change.
#[test]
fn digests_are_those_of_wavekv_2_2_0() {
    let long = vec![7; 300];
    let longer: Vec<u8> = (0..70_000).map(|i: u32| (i % 251) as u8).collect();
    let first = entry("a", None, (1, 1, 100));
    let cases = [
        (
            vec![],
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            vec![first.clone()],
            "5269be900487f38ac4861b1387ffecd474b2e2a78cf1ac5374f8230f9c67921a",
        ),
        (
            vec![
                entry("", Some(b""), (0, 0, 0)),
                first,
                entry(
                    "ab",
                    Some(b"\x00\xff"),
                    (0x0102_0304, 0x0102_0304_0506_0708, 9),
                ),
                entry("caf\u{e9}", Some(&long), (u32::MAX, u64::MAX, i64::MAX)),
                entry("z", Some(b"v"), (2, 3, -2)),
            ],
            "21bee825df51dcf4c3cce7074516692f7935ac02ab7cdf220e441a0af48974f1",
        ),
        (
            vec![entry("k", Some(&longer), (1, 1, 100))],
            "e27cdb1cbeb5e1f7064048e1092ba6a3784ddf30c2dac9cf90aa441207c41eb2",
        ),
    ];
    for (entries, expected) in cases {
        let data: BTreeMap<String, Entry> =
            entries.into_iter().map(|it| (it.key.clone(), it)).collect();
        assert_eq!(StateDigest::compute(&data).to_hex(), expected);
    }
}

#[test]
fn a_node_reports_the_digest_of_what_it_holds() {
    let node = Node::new(1, vec![2]);
    let entries = [
        entry("a", None, (2, 1, 100)),
        entry("b", Some(b"v"), (2, 2, 100)),
    ];
    for entry in entries.clone() {
        node.write().sync(entry).unwrap();
    }
    let data = entries.map(|it| (it.key.clone(), it)).into();
    assert!(node.state_digest() == StateDigest::compute(&data));
}

/// What one call may clear, said without a watermark: the tombstones that every peer covers.
fn covered(
    held: &HashMap<String, Entry>,
    peers: &[u32],
    acks: &HashMap<u32, HashMap<u32, u64>>,
) -> HashMap<String, Metadata> {
    let covers = |peer: &u32, meta: &Metadata| {
        let ack = acks.get(peer).and_then(|reported| reported.get(&meta.node));
        ack.is_some_and(|ack| *ack >= meta.seq)
    };
    held.iter()
        .filter(|(_, it)| it.value.is_none() && peers.iter().all(|peer| covers(peer, &it.meta)))
        .map(|(key, it)| (key.clone(), it.meta))
        .collect()
}

#[test]
fn random_calls_clear_what_every_peer_covers_twice_in_a_row() {
    let (mut cleared, mut waited) = (0, 0);
    for seed in 0..150 {
        let mut rng = StdRng::seed_from_u64(seed);
        let mut peers: Vec<u32> = (2..2 + rng.random_range(0..4)).collect();
        let node = Node::new(1, peers.clone());
        let mut acks: HashMap<u32, HashMap<u32, u64>> = HashMap::new();
        let mut before = HashMap::new();
        for step in 0..60 {
            let key = ["a", "b", "c", "d"][rng.random_range(0..4)].to_string();
            match rng.random_range(0..10) {
                0 => drop(node.write().put(key, b"v".to_vec()).unwrap()),
                1 | 2 => drop(node.write().delete(key).unwrap()),
                3 => {
                    let value = rng.random_bool(0.3).then_some(&b"w"[..]);
                    let meta = (rng.random_range(2..5), rng.random_range(1..9), step);
                    node.write().sync(entry(&key, value, meta)).unwrap();
                }
                4 if peers.len() > 1 && rng.random_bool(0.1) => {
                    let gone = peers.remove(0);
                    acks.remove(&gone);
                    node.write().remove_peer(gone).unwrap();
                }
                4..=6 if !peers.is_empty() => {
                    let peer = peers[rng.random_range(0..peers.len())];
                    let origins = (1..5).filter(|_| rng.random_bool(0.9));
                    let origins: Vec<u32> = origins.collect();
                    let reported = origins
                        .into_iter()
                        .map(|origin| (origin, rng.random_range(3..25)))
                        .collect();
                    hear(&node, peer, &reported, Vec::new());
                    acks.insert(peer, reported);
                }
                _ => {
                    let mut expected = node.read().get_all_including_tombstones();
                    let mut now = covered(&expected, &peers, &acks);
                    let due: Vec<String> = now
                        .iter()
                        .filter(|(key, meta)| peers.is_empty() || before.get(*key) == Some(*meta))
                        .map(|(key, _)| key.clone())
                        .collect();
                    for key in &due {
                        expected.remove(key);
                        now.remove(key);
                    }
                    let case = format!("seed {seed}, step {step}");
                    let removed = node.write().collect_tombstone_garbage().unwrap();
                    assert_eq!(removed, due.len(), "{case}");
                    assert!(
                        node.read().get_all_including_tombstones() == expected,
                        "{case}"
                    );
                    (cleared, waited) = (cleared + due.len(), waited + now.len());
                    before = now;
                }
            }
        }
    }
    assert!(cleared > 300 && waited > 300, "{cleared} and {waited}");
}

/// A peer sent the old value before it heard of the delete, and it arrives after the call that
/// finds the tombstone covered.
#[test]
fn a_late_message_between_two_calls_brings_nothing_back() {
    let old = entry("k", Some(b"old"), (2, 1, 10));
    let node = Node::new(1, vec![2]);
    let acks = HashMap::from([(2, 2)]);
    hear(&node, 2, &acks, vec![entry("k", None, (2, 2, 20))]);
    assert_eq!(node.write().collect_tombstone_garbage().unwrap(), 0);
    hear(&node, 2, &acks, vec![old]);
    assert!(node.read().get("k").is_none());
    assert_eq!(node.write().collect_tombstone_garbage().unwrap(), 1);
}

/// It comes back from a peer that has not collected it yet.
#[test]
fn a_tombstone_that_returns_waits_its_own_period() {
    let deleted = entry("k", None, (2, 2, 20));
    let node = Node::new(1, vec![2]);
    let acks = HashMap::from([(2, 2)]);
    for _ in 0..2 {
        hear(&node, 2, &acks, vec![deleted.clone()]);
        assert_eq!(node.write().collect_tombstone_garbage().unwrap(), 0);
        assert_eq!(node.write().collect_tombstone_garbage().unwrap(), 1);
    }
}

#[test]
fn a_collected_tombstone_stays_gone_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let open = || Node::new_with_persistence(1, vec![2], dir.path()).unwrap();
    let node = open();
    let acks = HashMap::from([(2, 2)]);
    hear(&node, 2, &acks, vec![entry("k", None, (2, 2, 20))]);
    node.persist().unwrap();
    assert_eq!(node.write().collect_tombstone_garbage().unwrap(), 0);
    assert_eq!(node.write().collect_tombstone_garbage().unwrap(), 1);
    drop(node);
    assert!(open().read().get_all_including_tombstones().is_empty());
}
