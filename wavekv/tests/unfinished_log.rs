//! A crash during the first start can leave a log without a whole header.

use fs_err as fs;
use std::path::Path;
use wavekv::Node;

fn open(dir: &Path) -> anyhow::Result<Node> {
    Node::new_with_persistence(300, vec![], dir)
}

fn put(node: &Node, key: &str) {
    node.write().put(key.into(), b"v".to_vec()).unwrap();
}

/// The bytes of a log without records
fn header() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    drop(open(dir.path()).unwrap());
    fs::read(dir.path().join("node_300.wal")).unwrap()
}

#[test]
fn a_log_cut_inside_its_header_does_not_stop_the_next_start() {
    let header = header();
    for len in 0..header.len() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("node_300.wal"), &header[..len]).unwrap();

        let node = open(dir.path()).unwrap_or_else(|err| panic!("{len} bytes: {err:#}"));
        put(&node, "k");
        drop(node);
        let node = open(dir.path()).unwrap();
        assert!(node.read().get("k").is_some(), "{len} bytes");
    }
}

/// An empty path is the current folder. No other test here uses a relative path.
#[test]
fn an_empty_path_is_the_current_folder() {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_current_dir(dir.path()).unwrap();
    for key in ["a", "b"] {
        let node = open(Path::new("")).unwrap();
        put(&node, key);
    }
    let node = open(dir.path()).unwrap();
    assert!(node.read().get("a").is_some() && node.read().get("b").is_some());
}

/// Next to a snapshot such a log may have lost what came after the snapshot.
#[test]
fn a_log_that_lost_its_header_is_refused_next_to_a_snapshot() {
    for name in ["node_300.snapshot", "node_300.snapshot.bak"] {
        let dir = tempfile::tempdir().unwrap();
        let node = open(dir.path()).unwrap();
        put(&node, "a");
        node.persist().unwrap();
        put(&node, "b");
        drop(node);
        fs::rename(dir.path().join("node_300.snapshot"), dir.path().join(name)).unwrap();

        let path = dir.path().join("node_300.wal");
        let whole = fs::read(&path).unwrap();
        for len in [0, 3, 10] {
            fs::write(&path, &whole[..len]).unwrap();
            assert!(open(dir.path()).is_err(), "{name}, {len} bytes");
            assert_eq!(fs::read(&path).unwrap(), whole[..len], "{name}");
        }
    }
}

/// Neither another node's log nor a damaged header nor any other file is deleted.
#[test]
fn only_the_beginning_of_the_own_header_is_removed() {
    let header = header();
    let other_node = {
        let dir = tempfile::tempdir().unwrap();
        drop(Node::new_with_persistence(301, vec![], dir.path()).unwrap());
        fs::read(dir.path().join("node_301.wal")).unwrap()
    };
    let mut damaged = header.clone();
    damaged[5] ^= 1;
    let last = header.len() - 1;
    for bytes in [
        &b"junk"[..],
        &other_node[..last],
        &damaged[..last],
        &damaged,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("node_300.wal");
        fs::write(&path, bytes).unwrap();
        assert!(open(dir.path()).is_err(), "{bytes:?}");
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}
