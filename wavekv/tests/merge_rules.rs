//! What the callers of the merge core have to keep. `formal/rattle` proves the decisions
//! themselves, but not that `node.rs` and `ops.rs` use them with the right arguments.

use std::collections::HashMap;
use wavekv::admission::{Limits, NodeConfig};
use wavekv::delta::PageInfo;
use wavekv::node::Node;
use wavekv::ops::{CoreState, StateOp};
use wavekv::sync::{SyncEnvelope, SyncMessage};
use wavekv::types::{Entry, Metadata};

const PEER: u32 = 2;

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn entry(key: &str, value: Option<&str>, seq: u64, timestamp: i64) -> Entry {
    Entry::new(
        key.to_string(),
        value.map(|text| text.as_bytes().to_vec()),
        Metadata::new(PEER, seq, timestamp),
    )
}

fn envelope(entries: Vec<Entry>) -> SyncEnvelope {
    let mut env = SyncEnvelope::new(PEER, Vec::new());
    env.entries = entries;
    env
}

#[test]
fn sync_keeps_the_held_entry_if_it_is_newer() {
    let node = Node::new(1, vec![PEER]);
    let newer = entry("k", Some("new"), 2, 20);
    assert!(node.write().sync(newer.clone()).unwrap());
    assert!(!node.write().sync(entry("k", Some("old"), 1, 10)).unwrap());
    assert!(!node.write().sync(newer.clone()).unwrap());
    assert!(node.read().get("k") == Some(newer));
}

#[test]
fn a_batch_keeps_the_newest_version_in_any_order() {
    for stamps in [[20, 30], [30, 20]] {
        let node = Node::new(1, vec![PEER]);
        node.write().sync(entry("k", Some("10"), 10, 10)).unwrap();
        let versions = stamps.map(|at| entry("k", Some(&at.to_string()), at as u64, at));
        node.write().merge_push(envelope(versions.into())).unwrap();
        let held = node.read().get("k").unwrap();
        assert_eq!(held.meta.timestamp, 30);
        let again = node.write().apply_envelope(envelope(vec![held])).unwrap();
        assert_eq!(again.merged, 0, "the held entry itself is no change");
    }
}

#[test]
fn an_older_value_never_brings_a_deleted_key_back() {
    let deleted = entry("k", None, 2, 20);
    let old = entry("k", Some("old"), 1, 10);
    for pushes in [
        vec![vec![deleted.clone(), old.clone()]],
        vec![vec![deleted], vec![old]],
    ] {
        let node = Node::new(1, vec![PEER]);
        let case = format!("{} pushes", pushes.len());
        for entries in pushes {
            node.write().merge_push(envelope(entries)).unwrap();
        }
        assert!(node.read().get("k").is_none(), "{case}");
    }
}

#[test]
fn a_newer_entry_with_an_equal_value_is_taken() {
    let node = Node::new(1, vec![PEER]);
    node.write().sync(entry("k", Some("v"), 1, 10)).unwrap();
    let newer = entry("k", Some("v"), 2, 20);
    node.write().sync(newer.clone()).unwrap();
    assert_eq!(node.read().get("k").unwrap().meta, newer.meta);
}

#[test]
fn only_the_last_version_of_a_key_counts_as_stored() {
    let limits = Limits {
        max_total_bytes: 1_000,
        ..Default::default()
    };
    let config = NodeConfig {
        limits,
        ..Default::default()
    };
    let batch = Node::with_config(1, vec![PEER], config.clone());
    let single = Node::with_config(1, vec![PEER], config);
    let entries = vec![
        entry("k", Some(&"x".repeat(600)), 1, 10),
        entry("k", Some(&"x".repeat(500)), 2, 20),
        entry("other", Some("v"), 3, 10),
    ];
    for entry in entries.clone() {
        assert!(single.write().sync(entry).unwrap());
    }
    let outcome = batch.write().apply_envelope(envelope(entries)).unwrap();
    assert_eq!((outcome.merged, outcome.rejected), (3, 0));
}

#[test]
fn a_local_write_beats_a_held_tombstone_stamped_ahead_of_local_time() {
    for origin in [1, PEER] {
        let node = Node::new(1, vec![PEER]);
        let mut deleted = entry("k", None, 1, now() + 60_000);
        deleted.meta.node = origin;
        node.write().sync(entry("a", Some("v"), 2, 10)).unwrap();
        node.write().sync(deleted.clone()).unwrap();
        let written = node.write().put("k".to_string(), b"v".to_vec()).unwrap();
        assert!(written.meta > deleted.meta, "written by {origin}");
    }
}

/// Rules R2 and R3, on both sides of a round and on the push channel.
#[test]
fn acks_are_adopted_only_with_the_last_page_of_a_pull() {
    let page = |last| {
        let cursor = (PEER, 1);
        Some(PageInfo { cursor, last })
    };
    for (page, push_only, adopts) in [
        (None, false, true),
        (page(true), false, true),
        (page(false), false, false),
        (None, true, false),
    ] {
        let case = format!("page: {page:?}, push_only: {push_only}");
        let env = || {
            let mut env = envelope(vec![entry("k", Some("v"), 1, 10)]);
            env.acks = HashMap::from([(PEER, 5)]);
            env.page = page;
            env.push_only = push_only;
            env
        };
        let expected = if adopts { env().acks } else { HashMap::new() };

        let node = Node::new(1, vec![PEER]);
        node.write().handle_envelope(env(), Vec::new()).unwrap();
        assert_eq!(node.read().acks_snapshot(), expected, "request, {case}");

        let node = Node::new(1, vec![PEER]);
        node.write().apply_envelope(env()).unwrap();
        assert_eq!(node.read().acks_snapshot(), expected, "response, {case}");

        let node = Node::new(1, vec![PEER]);
        node.write().merge_push(env()).unwrap();
        assert!(node.read().acks_snapshot().is_empty(), "push, {case}");
        assert!(node.read().get("k").is_some());
    }
}

/// A request that hides that entries are left would have its acks adopted.
#[test]
fn a_request_says_when_entries_are_left() {
    let config = NodeConfig {
        max_delta_entries: 1,
        ..Default::default()
    };
    let node = Node::with_config(1, vec![PEER], config);
    for key in ["a", "b"] {
        node.write().put(key.to_string(), b"v".to_vec()).unwrap();
    }
    let env = node.read().prepare_sync(PEER, Vec::new());
    assert_eq!(env.entries.len(), 1);
    assert!(!env.permits_ack_adoption());
}

#[test]
fn a_v1_request_is_merged() {
    let node = Node::new(1, vec![PEER]);
    let message = SyncMessage {
        sender_id: PEER,
        sender_uuid: Vec::new(),
        sender_ack: HashMap::new(),
        entries: vec![entry("k", Some("v"), 1, 10)],
    };
    node.write().handle_sync_v1(message).unwrap();
    assert!(node.read().get("k").is_some());
}

/// It may have lost them.
#[test]
fn a_request_has_the_entries_that_the_peer_wrote_too() {
    let node = Node::new(1, vec![PEER]);
    let written = entry("k", Some("v"), 1, 10);
    node.write().sync(written.clone()).unwrap();
    let env = node.read().prepare_sync(PEER, Vec::new());
    assert!(env.entries == vec![written]);
}

fn hear_ack(node: &Node) {
    let mut env = SyncEnvelope::new(PEER, Vec::new());
    env.acks = HashMap::from([(1, 9)]);
    node.write().handle_envelope(env, Vec::new()).unwrap();
}

#[test]
fn a_tombstone_waits_for_a_peer_that_never_reported() {
    let node = Node::new(1, vec![PEER, 3]);
    node.write().delete("k".to_string()).unwrap();
    hear_ack(&node);
    for _ in 0..3 {
        assert_eq!(node.write().collect_tombstone_garbage().unwrap(), 0);
    }
}

#[test]
fn a_second_delete_waits_its_own_period() {
    let node = Node::new(1, vec![PEER]);
    node.write().delete("k".to_string()).unwrap();
    hear_ack(&node);
    assert_eq!(node.write().collect_tombstone_garbage().unwrap(), 0);
    node.write().put("k".to_string(), b"v".to_vec()).unwrap();
    node.write().delete("k".to_string()).unwrap();
    assert_eq!(node.write().collect_tombstone_garbage().unwrap(), 0);
    assert_eq!(node.write().collect_tombstone_garbage().unwrap(), 1);
}

#[test]
fn clearing_a_key_removes_its_index_item() {
    let mut core = CoreState::new(1, vec![PEER]);
    core.execute(StateOp::Set(entry("k", None, 1, 10)));
    core.execute(StateOp::Clear("k".to_string()));
    assert!(core.origin_index().is_empty());
}

#[test]
fn the_rebuilt_index_has_tombstones_too() {
    let mut core = CoreState::new(1, vec![PEER]);
    core.execute(StateOp::Set(entry("k", None, 1, 10)));
    let index = core.origin_index().clone();
    core.rebuild_origin_index();
    assert_eq!(core.origin_index(), &index);
}

#[test]
fn max_own_seq_is_the_greatest() {
    let mut core = CoreState::new(PEER, vec![1]);
    for (key, seq) in [("a", 2), ("b", 3), ("c", 1)] {
        core.execute(StateOp::Set(entry(key, Some("v"), seq, 10)));
    }
    assert_eq!(core.max_own_seq(), 3);
}

#[test]
fn next_seq_is_never_set_back() {
    let mut core = CoreState::new(1, vec![PEER]);
    core.execute(StateOp::SetNextSeq(5));
    core.execute(StateOp::SetNextSeq(3));
    assert_eq!(core.next_seq(), 5);
}
