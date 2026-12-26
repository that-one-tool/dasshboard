use std::time::Duration;

use crate::support::{
    connect, manager_with_trust, noop_progress, spawn_sftp_server, spawn_sftp_server_on, MemFs,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upload_dir_then_download_dir_round_trips_a_tree() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;

    // Build a local source tree: top/a.txt, top/sub/b.txt.
    let src = tempfile::tempdir().unwrap();
    let top = src.path().join("top");
    std::fs::create_dir_all(top.join("sub")).unwrap();
    std::fs::write(top.join("a.txt"), b"aaa").unwrap();
    std::fs::write(top.join("sub").join("b.txt"), b"bbb").unwrap();

    // Upload it under /top (the command layer creates the top-level dir).
    manager.mkdir("dev-1", "/top").await.unwrap();
    manager
        .upload_dir("dev-1", &top, "/top", false, &noop_progress())
        .await
        .unwrap();

    // Remote now mirrors the tree.
    let names: Vec<String> = manager
        .list("dev-1", "/top")
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, vec!["sub", "a.txt"]);

    // Download it back into a fresh local directory and verify the bytes.
    let dst = tempfile::tempdir().unwrap();
    let out = dst.path().join("top");
    manager
        .download_dir("dev-1", "/top", &out, false, &noop_progress())
        .await
        .unwrap();
    assert_eq!(std::fs::read(out.join("a.txt")).unwrap(), b"aaa");
    assert_eq!(
        std::fs::read(out.join("sub").join("b.txt")).unwrap(),
        b"bbb"
    );

    manager.disconnect("dev-1").await;
}

/// A local name that isn't UTF-8 can't be sent as an SFTP path: it (and a
/// folder's whole subtree) is skipped and reported, and the rest goes up.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upload_dir_skips_and_reports_names_that_are_not_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;
    let src = tempfile::tempdir().unwrap();
    let top = src.path().join("top");
    let bad_dir = top.join(std::ffi::OsStr::from_bytes(b"dir\xff"));
    std::fs::create_dir_all(&bad_dir).unwrap();
    std::fs::write(bad_dir.join("inside.txt"), b"x").unwrap();
    std::fs::write(top.join(std::ffi::OsStr::from_bytes(b"bad\xff.txt")), b"x").unwrap();
    std::fs::write(top.join("good.txt"), b"ok").unwrap();
    manager.mkdir("dev-1", "/top").await.unwrap();

    let skipped = manager
        .upload_dir("dev-1", &top, "/top", false, &noop_progress())
        .await
        .unwrap();

    assert_eq!(skipped, vec!["bad\u{FFFD}.txt", "dir\u{FFFD}"]);
    let names: Vec<String> = manager
        .list("dev-1", "/top")
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, vec!["good.txt"]);

    manager.disconnect("dev-1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn download_dir_skip_existing_merges_without_overwriting() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;

    // Remote tree: /top/a.txt = "remote-a", /top/c.txt = "remote-c".
    manager.mkdir("dev-1", "/top").await.unwrap();
    manager
        .write_file("dev-1", "/top/a.txt", b"remote-a", &noop_progress())
        .await
        .unwrap();
    manager
        .write_file("dev-1", "/top/c.txt", b"remote-c", &noop_progress())
        .await
        .unwrap();

    // Local target already has a.txt with different content.
    let dst = tempfile::tempdir().unwrap();
    let out = dst.path().join("top");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("a.txt"), b"local-a").unwrap();

    // skip_existing = true: a.txt is preserved, c.txt is fetched.
    manager
        .download_dir("dev-1", "/top", &out, true, &noop_progress())
        .await
        .unwrap();
    assert_eq!(std::fs::read(out.join("a.txt")).unwrap(), b"local-a");
    assert_eq!(std::fs::read(out.join("c.txt")).unwrap(), b"remote-c");

    manager.disconnect("dev-1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn download_dir_skips_and_reports_folder_links_and_broken_links() {
    // /top: a.txt, file-link -> /top/a.txt, dir-link -> /other (a folder),
    // broken -> /nowhere, zero-link -> /dev/zero, and a FIFO. Links to folders
    // aren't followed (no cycles, no duplicate trees); a broken link has
    // nothing to fetch; a device or FIFO would fill the disk or hang. None of
    // them may stop the rest of the download.
    let fs = MemFs::new();
    {
        let mut state = fs.lock();
        state
            .dirs
            .extend(["/top".to_string(), "/other".to_string()]);
        state
            .files
            .insert("/top/a.txt".to_string(), b"aaa".to_vec());
        state
            .files
            .insert("/other/x.txt".to_string(), b"x".to_vec());
        for (link, target) in [
            ("/top/file-link", "/top/a.txt"),
            ("/top/dir-link", "/other"),
            ("/top/broken", "/nowhere"),
            ("/top/zero-link", "/dev/zero"),
        ] {
            state.symlinks.insert(link.to_string(), target.to_string());
        }
        state
            .specials
            .extend(["/dev/zero".to_string(), "/top/fifo".to_string()]);
    }
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server_on(fs, Duration::from_secs(30)).await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;

    let dst = tempfile::tempdir().unwrap();
    let out = dst.path().join("top");
    let mut skipped = manager
        .download_dir("dev-1", "/top", &out, false, &noop_progress())
        .await
        .unwrap();
    skipped.sort();

    assert_eq!(
        skipped,
        [
            "/top/broken",
            "/top/dir-link",
            "/top/fifo",
            "/top/zero-link"
        ]
    );
    assert_eq!(std::fs::read(out.join("a.txt")).unwrap(), b"aaa");
    assert_eq!(std::fs::read(out.join("file-link")).unwrap(), b"aaa");
    assert!(!out.join("dir-link").exists());
    assert!(!out.join("broken").exists());

    manager.disconnect("dev-1").await;
}
