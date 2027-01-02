//! A write that fails half way, as on a full disk. The limit on the size of a file stands in for it: the
//! kernel writes up to the limit and then refuses. It holds for a whole process, so the test runs in a
//! child process, which also has to ignore the signal that comes with it.
#![cfg(target_os = "linux")]

use std::process::{id, Command};
use std::time::Duration;
use wavekv::ops::StateOp;
use wavekv::types::{Entry, Metadata};
use wavekv::wal::WriteAheadLog;
use wavekv::{Node, NodeConfig};

fn limit_files_to(bytes: &str) {
    let done = Command::new("prlimit")
        .arg(format!("--pid={}", id()))
        .arg(format!("--fsize={bytes}:"))
        .status()
        .unwrap();
    assert!(done.success());
}

fn in_child(name: &str, test: impl Fn()) {
    if std::env::var_os("WAVEKV_FULL_DISK_CHILD").is_some() {
        return test();
    }
    let done = Command::new("sh")
        .args(["-c", "trap '' XFSZ; exec \"$0\" --exact \"$1\" --nocapture"])
        .arg(std::env::current_exe().unwrap())
        .arg(name)
        .env("WAVEKV_FULL_DISK_CHILD", "1")
        // Through a pipe, as the limit would also hold for a file that the output goes to
        .output()
        .unwrap();
    assert!(
        done.status.success(),
        "{}{}",
        String::from_utf8_lossy(&done.stdout),
        String::from_utf8_lossy(&done.stderr)
    );
}

fn keys(node: &Node) -> Vec<String> {
    let mut keys: Vec<_> = node
        .read()
        .get_all_including_tombstones()
        .into_keys()
        .collect();
    keys.sort();
    keys
}

#[test]
fn writes_after_a_full_disk_survive_a_restart() {
    in_child("writes_after_a_full_disk_survive_a_restart", || {
        for wal_sync_interval in [None, Some(Duration::from_secs(3600))] {
            let dir = tempfile::tempdir().unwrap();
            let config = NodeConfig {
                wal_sync_interval,
                ..NodeConfig::default()
            };
            let node = Node::with_persistence_and_config(1, vec![], dir.path(), config).unwrap();
            let put = |key: &str, len: usize| node.write().put(key.into(), vec![7u8; len]);
            put("before", 1).unwrap();

            limit_files_to("16000");
            put("too big", 60_000).unwrap_err();
            limit_files_to("unlimited");
            put("later", 1).unwrap();
            put("big", 60_000).unwrap();
            node.sync_wal().unwrap();

            let next_seq = node.read().get_next_seq();
            drop(node);
            let node = Node::new_with_persistence(1, vec![], dir.path()).unwrap();
            assert_eq!(keys(&node), ["before", "big", "later"]);
            assert_eq!(node.read().get_next_seq(), next_seq);
        }
    });
}

/// Where the log ends is also known after it was opened again or replaced, so that a failed append
/// doesn't cut off what was there before.
#[test]
fn a_full_disk_after_a_restart_or_a_snapshot_costs_no_older_write() {
    in_child(
        "a_full_disk_after_a_restart_or_a_snapshot_costs_no_older_write",
        || {
            let dir = tempfile::tempdir().unwrap();
            let open = || Node::new_with_persistence(1, vec![], dir.path()).unwrap();
            let put = |node: &Node, key: &str, len: usize| {
                node.write().put(key.into(), vec![7u8; len]).map(|_| ())
            };
            let fail = |node: &Node| {
                limit_files_to("16000");
                put(node, "too big", 60_000).unwrap_err();
                limit_files_to("unlimited");
            };
            let node = open();
            put(&node, "a", 1).unwrap();
            drop(node);

            let node = open();
            fail(&node);
            put(&node, "b", 1).unwrap();
            drop(node);
            let node = open();
            assert_eq!(keys(&node), ["a", "b"]);

            node.persist().unwrap();
            put(&node, "c", 1).unwrap();
            fail(&node);
            put(&node, "d", 1).unwrap();
            drop(node);
            assert_eq!(keys(&open()), ["a", "b", "c", "d"]);
        },
    );
}

/// A small record is buffered before it is written. What is left of it in the buffer must not go out
/// with the next write, which would complete a record that was refused.
#[test]
fn a_small_write_that_was_refused_does_not_come_back() {
    in_child("a_small_write_that_was_refused_does_not_come_back", || {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("node_1.wal");
        let node = Node::new_with_persistence(1, vec![], dir.path()).unwrap();
        let put = |key: &str, len: usize| node.write().put(key.into(), vec![7u8; len]);
        put("before", 1).unwrap();
        let size = std::fs::metadata(&log).unwrap().len();
        for room in [0, 50] {
            limit_files_to(&(size + room).to_string());
            put("refused", 100).unwrap_err();
        }
        limit_files_to("unlimited");
        assert_eq!(std::fs::metadata(&log).unwrap().len(), size);
        put("later", 1).unwrap();
        drop(node);
        let node = Node::new_with_persistence(1, vec![], dir.path()).unwrap();
        assert_eq!(keys(&node), ["before", "later"]);
    });
}

/// The torn record must not take the space that is left.
#[test]
fn a_small_write_still_fits_on_a_full_disk() {
    in_child("a_small_write_still_fits_on_a_full_disk", || {
        let dir = tempfile::tempdir().unwrap();
        let node = Node::new_with_persistence(1, vec![], dir.path()).unwrap();
        let put = |key: &str, len: usize| node.write().put(key.into(), vec![7u8; len]);
        limit_files_to("16000");
        for small in ["a", "b"] {
            put("too big", 60_000).unwrap_err();
            put(small, 1).unwrap();
        }
        limit_files_to("unlimited");
        drop(node);
        let node = Node::new_with_persistence(1, vec![], dir.path()).unwrap();
        assert_eq!(keys(&node), ["a", "b"]);
    });
}

/// The caller applies none of a batch that failed, so none of it may come back.
#[test]
fn a_batch_that_did_not_fit_leaves_nothing() {
    in_child("a_batch_that_did_not_fit_leaves_nothing", || {
        let op = |key: &str, seq: u64, len: usize| {
            let meta = Metadata::new(1, seq, seq as i64);
            StateOp::Set(Entry::new(key.into(), Some(vec![7u8; len]), meta))
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("node_1.wal");
        let mut wal = WriteAheadLog::new(&path, 1).unwrap();
        wal.write_ops(&[op("a", 1, 1)]).unwrap();
        limit_files_to("16000");
        wal.write_ops(&[op("b", 2, 9_000), op("c", 3, 60_000)])
            .unwrap_err();
        limit_files_to("unlimited");
        wal.write_ops(&[op("d", 2, 1)]).unwrap();
        drop(wal);

        let wal = WriteAheadLog::new(&path, 1).unwrap();
        let keys: Vec<_> = wal
            .read_all_ops()
            .unwrap()
            .into_iter()
            .map(|op| match op {
                StateOp::Set(entry) => entry.key,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(keys, ["a", "d"]);
    });
}
