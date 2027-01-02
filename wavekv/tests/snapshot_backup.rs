//! A node that started from the backup because its snapshot is damaged.

use fs_err as fs;
use wavekv::Node;

#[test]
fn a_damaged_snapshot_does_not_replace_the_good_backup() {
    let dir = tempfile::tempdir().unwrap();
    let snapshot = dir.path().join("node_1.snapshot");
    let backup = dir.path().join("node_1.snapshot.bak");
    let open = || Node::new_with_persistence(1, vec![], dir.path()).unwrap();
    let put = |node: &Node, key: &str| {
        node.write().put(key.into(), b"v".to_vec()).unwrap();
    };

    let node = open();
    put(&node, "a");
    node.persist().unwrap();
    put(&node, "b");
    node.persist().unwrap();
    drop(node);
    let good = fs::read(&backup).unwrap();
    fs::write(&snapshot, b"damaged").unwrap();

    // A snapshot that fails keeps both files. A folder in the way of the temporary file makes it fail.
    let node = open();
    assert!(node.read().get("a").is_some());
    let in_the_way = dir.path().join("node_1.snapshot.tmp");
    fs::create_dir(&in_the_way).unwrap();
    node.persist().unwrap_err();
    fs::remove_dir(&in_the_way).unwrap();
    assert_eq!(fs::read(&backup).unwrap(), good);

    // Until the new snapshot has its name, a crash leaves the damaged file or none, and this backup.
    put(&node, "c");
    node.persist().unwrap();
    assert_eq!(fs::read(&backup).unwrap(), good);

    // From here on the snapshot is good, and becomes the backup of the next one.
    let first = fs::read(&snapshot).unwrap();
    put(&node, "d");
    node.persist().unwrap();
    assert_eq!(fs::read(&backup).unwrap(), first);
    drop(node);
    let node = open();
    for key in ["a", "c", "d"] {
        assert!(node.read().get(key).is_some(), "{key}");
    }
}
