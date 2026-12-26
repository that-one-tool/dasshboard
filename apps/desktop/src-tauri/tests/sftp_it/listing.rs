use crate::support::{connect, manager_with_trust, noop_progress, spawn_sftp_server};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_reports_mode_and_chmod_changes_it() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;

    manager
        .write_file("dev-1", "/script.sh", b"#!/bin/sh\n", &noop_progress())
        .await
        .unwrap();

    // The listing carries the mode (default 0o644 from the mock server).
    let before = manager.list("dev-1", "/").await.unwrap();
    let entry = before.iter().find(|e| e.name == "script.sh").unwrap();
    assert_eq!(entry.mode, Some(0o644));

    // chmod +x, then re-list: only the permission bits change.
    manager.chmod("dev-1", "/script.sh", 0o755).await.unwrap();
    let after = manager.list("dev-1", "/").await.unwrap();
    let entry = after.iter().find(|e| e.name == "script.sh").unwrap();
    assert_eq!(entry.mode, Some(0o755));
    assert_eq!(entry.kind, "file");

    manager.disconnect("dev-1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_sorts_dirs_first_then_case_insensitive() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;

    manager.mkdir("dev-1", "/Zeta").await.unwrap();
    manager.mkdir("dev-1", "/alpha").await.unwrap();
    manager
        .write_file("dev-1", "/Banana.txt", b"x", &noop_progress())
        .await
        .unwrap();
    manager
        .write_file("dev-1", "/apple.txt", b"y", &noop_progress())
        .await
        .unwrap();

    let names: Vec<String> = manager
        .list("dev-1", "/")
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    // Directories first (case-insensitive), then files (case-insensitive).
    assert_eq!(names, vec!["alpha", "Zeta", "apple.txt", "Banana.txt"]);

    manager.disconnect("dev-1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mkdir_rename_and_remove_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;

    // Create a file, rename it, then remove it.
    manager
        .write_file("dev-1", "/note.txt", b"data", &noop_progress())
        .await
        .unwrap();
    manager
        .rename("dev-1", "/note.txt", "/renamed.txt")
        .await
        .unwrap();

    let names: Vec<String> = manager
        .list("dev-1", "/")
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, vec!["renamed.txt"]);

    manager.remove_file("dev-1", "/renamed.txt").await.unwrap();
    assert!(manager.list("dev-1", "/").await.unwrap().is_empty());

    // Directory create + remove.
    manager.mkdir("dev-1", "/tmpdir").await.unwrap();
    assert_eq!(manager.list("dev-1", "/").await.unwrap().len(), 1);
    manager.remove_dir("dev-1", "/tmpdir").await.unwrap();
    assert!(manager.list("dev-1", "/").await.unwrap().is_empty());

    manager.disconnect("dev-1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remove_recursive_deletes_a_nested_tree() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;

    // Build /top with a file and a nested subdirectory holding another file.
    manager.mkdir("dev-1", "/top").await.unwrap();
    manager.mkdir("dev-1", "/top/sub").await.unwrap();
    manager
        .write_file("dev-1", "/top/b.txt", b"b", &noop_progress())
        .await
        .unwrap();
    manager
        .write_file("dev-1", "/top/sub/a.txt", b"a", &noop_progress())
        .await
        .unwrap();

    // A plain remove_dir refuses a non-empty directory (mirrors a real server).
    assert!(manager.remove_dir("dev-1", "/top").await.is_err());

    // Recursive removal deletes the whole tree, leaving the root empty.
    manager.remove_recursive("dev-1", "/top").await.unwrap();
    assert!(manager.list("dev-1", "/").await.unwrap().is_empty());

    manager.disconnect("dev-1").await;
}
