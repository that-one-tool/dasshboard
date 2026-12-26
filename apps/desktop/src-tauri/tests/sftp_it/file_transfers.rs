use dasshboard_lib::error::AppError;
use dasshboard_lib::sftp::UploadFailure;

use crate::support::{connect, manager_with_trust, noop_progress, spawn_sftp_server};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upload_list_download_round_trips_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;

    // Upload a file into a new subdirectory, then see it in a listing.
    manager.mkdir("dev-1", "/data").await.unwrap();
    let payload = b"hello sftp integration \xE2\x9C\x93".to_vec(); // includes a multibyte char
    manager
        .write_file("dev-1", "/data/hello.txt", &payload, &noop_progress())
        .await
        .unwrap();

    let entries = manager.list("dev-1", "/data").await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "hello.txt");
    assert_eq!(entries[0].kind, "file");
    assert_eq!(entries[0].size, payload.len() as u64);

    // Download it back and verify the bytes survived the round trip.
    let got = manager
        .read_file("dev-1", "/data/hello.txt", &noop_progress())
        .await
        .unwrap();
    assert_eq!(got, payload);

    manager.disconnect("dev-1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stream_upload_download_round_trips_via_disk() {
    use std::sync::atomic::{AtomicU64, Ordering};

    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;

    // A payload several chunks long (TRANSFER_CHUNK is 32 KiB) so the streaming
    // loop iterates, written to a real local file — never a whole-file buffer.
    let payload: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
    let src = dir.path().join("src.bin");
    std::fs::write(&src, &payload).unwrap();

    // Upload straight from disk; the final progress tick must reach the total.
    let seen_total = std::sync::Arc::new(AtomicU64::new(0));
    let last = std::sync::Arc::new(AtomicU64::new(0));
    let (st, lt) = (seen_total.clone(), last.clone());
    let up_progress = move |transferred: u64, total: u64| {
        st.store(total, Ordering::Relaxed);
        lt.store(transferred, Ordering::Relaxed);
    };
    let uploaded = manager
        .upload_from_path("dev-1", &src, "/streamed.bin", &up_progress)
        .await
        .unwrap();
    assert_eq!(uploaded, payload.len() as u64);
    assert_eq!(last.load(Ordering::Relaxed), payload.len() as u64);
    assert_eq!(seen_total.load(Ordering::Relaxed), payload.len() as u64);

    // The remote listing reports the streamed size.
    let entries = manager.list("dev-1", "/").await.unwrap();
    let streamed = entries.iter().find(|e| e.name == "streamed.bin").unwrap();
    assert_eq!(streamed.size, payload.len() as u64);

    // Download straight to a fresh local path and compare the bytes.
    let dst = dir.path().join("dst.bin");
    let downloaded = manager
        .download_to_path("dev-1", "/streamed.bin", &dst, &noop_progress())
        .await
        .unwrap();
    assert_eq!(downloaded, payload.len() as u64);
    assert_eq!(std::fs::read(&dst).unwrap(), payload);

    manager.disconnect("dev-1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_download_leaves_an_existing_local_target_intact() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;

    let dst = dir.path().join("my.txt");
    let part = dst.with_extension("txt.part");
    std::fs::write(&dst, "old").unwrap();
    std::fs::write(&part, "mine").unwrap();
    let texts = || [&dst, &part].map(|p| std::fs::read_to_string(p).unwrap());
    let files = || dir.path().read_dir().unwrap().count();
    let (count, progress) = (files(), noop_progress());
    let get = |from| manager.download_to_path("dev-1", from, &dst, &progress);
    assert!(matches!(get("/no").await, Err(AppError::Sftp(_))));
    assert_eq!(texts(), ["old", "mine"]);

    let put = manager.write_file("dev-1", "/new", b"new", &progress);
    put.await.unwrap();
    get("/new").await.unwrap();
    assert_eq!(texts(), ["new", "mine"]);
    assert_eq!(files(), count);

    manager.disconnect("dev-1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_upload_leaves_an_existing_remote_target_intact() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;

    // A remote file that already exists.
    manager
        .write_file("dev-1", "/keep.txt", b"original remote", &noop_progress())
        .await
        .unwrap();

    // Upload from a local path that does not exist → fails before the remote file
    // is created/truncated, so the existing remote file must survive.
    let missing = dir.path().join("does-not-exist.bin");
    let err = manager
        .upload_from_path("dev-1", &missing, "/keep.txt", &noop_progress())
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Io(_)));

    let got = manager
        .read_file("dev-1", "/keep.txt", &noop_progress())
        .await
        .unwrap();
    assert_eq!(got, b"original remote");

    manager.disconnect("dev-1").await;
}

/// The user chose to overwrite the file, not to lose it: a cancel mid-way
/// used to delete it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_upload_over_an_existing_file_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;
    manager
        .write_file("dev-1", "/keep.bin", b"original remote", &noop_progress())
        .await
        .unwrap();
    // Several chunks long, so the loop sees the cancel after the first one.
    let src = dir.path().join("keep.bin");
    std::fs::write(&src, vec![b'x'; 100_000]).unwrap();
    let cancel_on_first_chunk = |_: u64, _: u64| {
        manager.cancel_transfer("dev-1");
    };

    let err = manager
        .upload_from_path("dev-1", &src, "/keep.bin", &cancel_on_first_chunk)
        .await
        .unwrap_err();

    assert!(matches!(err, AppError::Cancelled(_)), "got {err:?}");
    assert!(manager.remote_exists("dev-1", "/keep.bin").await.unwrap());

    manager.disconnect("dev-1").await;
}

/// A file the upload itself created is still cleaned up on cancel.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_upload_of_a_new_file_removes_it() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;
    let src = dir.path().join("new.bin");
    std::fs::write(&src, vec![b'x'; 100_000]).unwrap();
    let cancel_on_first_chunk = |_: u64, _: u64| {
        manager.cancel_transfer("dev-1");
    };

    let err = manager
        .upload_from_path("dev-1", &src, "/new.bin", &cancel_on_first_chunk)
        .await
        .unwrap_err();

    assert!(matches!(err, AppError::Cancelled(_)), "got {err:?}");
    assert!(!manager.remote_exists("dev-1", "/new.bin").await.unwrap());

    manager.disconnect("dev-1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reading_a_missing_file_is_an_sftp_error() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;

    let err = manager
        .read_file("dev-1", "/nope.txt", &noop_progress())
        .await
        .unwrap_err();
    assert!(
        matches!(err, AppError::Sftp(_)),
        "expected an Sftp error, got {err:?}"
    );

    manager.disconnect("dev-1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_stamp_tracks_a_files_size() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;

    manager
        .write_file("dev-1", "/a.conf", b"short", &noop_progress())
        .await
        .unwrap();
    let before = manager.remote_stamp("dev-1", "/a.conf").await.unwrap();
    assert_eq!(before.size, 5);

    manager
        .write_file("dev-1", "/a.conf", b"much longer now", &noop_progress())
        .await
        .unwrap();
    let after = manager.remote_stamp("dev-1", "/a.conf").await.unwrap();
    assert_ne!(before, after);

    manager.disconnect("dev-1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn overwrite_replaces_the_remote_contents_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;

    manager
        .write_file(
            "dev-1",
            "/a.conf",
            b"a much longer original",
            &noop_progress(),
        )
        .await
        .unwrap();
    manager.chmod("dev-1", "/a.conf", 0o600).await.unwrap();
    let src = dir.path().join("a.conf");
    std::fs::write(&src, b"edited").unwrap();

    let written = manager
        .overwrite_from_path("dev-1", &src, "/a.conf", &noop_progress())
        .await
        .unwrap();

    assert_eq!(written, 6);
    let got = manager
        .read_file("dev-1", "/a.conf", &noop_progress())
        .await
        .unwrap();
    assert_eq!(got, b"edited");
    let entries = manager.list("dev-1", "/").await.unwrap();
    assert_eq!(entries[0].mode, Some(0o600));

    manager.disconnect("dev-1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_overwrite_never_deletes_the_remote_file() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;

    manager
        .write_file("dev-1", "/big.conf", b"original", &noop_progress())
        .await
        .unwrap();
    // Several chunks long, so the loop sees the cancel after the first one.
    let src = dir.path().join("big.conf");
    std::fs::write(&src, vec![b'x'; 100_000]).unwrap();
    let cancel_on_first_chunk = |_: u64, _: u64| {
        manager.cancel_transfer("dev-1");
    };

    let err = manager
        .overwrite_from_path("dev-1", &src, "/big.conf", &cancel_on_first_chunk)
        .await
        .unwrap_err();

    assert!(
        matches!(err, UploadFailure::MaybeWritten(AppError::Cancelled(_))),
        "got {err:?}"
    );
    assert!(manager.remote_exists("dev-1", "/big.conf").await.unwrap());

    manager.disconnect("dev-1").await;
}
