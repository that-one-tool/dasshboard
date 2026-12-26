//! Edits against a server that changed, or that holds a broken upload.

use dasshboard_lib::sftp::SftpManager;
use dasshboard_lib::sftp_edit::{EditCheck, EditManager, EditUpload};

use crate::support::{
    connect, edit_fixture, manager_with_trust, noop_progress, open_edit, spawn_sftp_server,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn check_tells_unchanged_clean_and_conflict_apart() {
    let (_dir, manager, edits) = edit_fixture(b"port = 80\n").await;
    let id = open_edit(&manager, &edits).await;
    let local = edits.local_path(&id).unwrap();

    assert_eq!(
        edits.check(&manager, &id).await.unwrap(),
        EditCheck::Unchanged
    );

    std::fs::write(&local, b"port = 8080\n").unwrap();
    assert_eq!(edits.check(&manager, &id).await.unwrap(), EditCheck::Clean);

    manager
        .write_file(
            "dev-1",
            "/etc/app.conf",
            b"changed by someone else\n",
            &noop_progress(),
        )
        .await
        .unwrap();
    assert_eq!(
        edits.check(&manager, &id).await.unwrap(),
        EditCheck::Conflict
    );

    manager.disconnect("dev-1").await;
}

/// An upload broken off half-way: cancelled after its first chunk.
async fn fail_an_upload(manager: &SftpManager, edits: &EditManager, id: &str) {
    let local = edits.local_path(id).unwrap();
    let kept = std::fs::read(&local).unwrap();
    std::fs::write(&local, vec![b'x'; 1 << 20]).unwrap();
    let cancel = |_, _| {
        manager.cancel_transfer("dev-1");
    };
    edits
        .upload(manager, id, false, &cancel)
        .await
        .expect_err("the upload was cancelled");
    std::fs::write(&local, kept).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn undoing_a_change_after_a_failed_upload_still_uploads() {
    let (_dir, manager, edits) = edit_fixture(b"port = 80\n").await;
    let id = open_edit(&manager, &edits).await;
    let local = edits.local_path(&id).unwrap();
    std::fs::write(&local, b"port = 8080\n").unwrap();
    fail_an_upload(&manager, &edits, &id).await;

    std::fs::write(&local, b"port = 80\n").unwrap();

    assert_eq!(edits.check(&manager, &id).await.unwrap(), EditCheck::Clean);
    let outcome = edits.upload(&manager, &id, false, &noop_progress()).await;
    assert_eq!(outcome.unwrap(), EditUpload::Uploaded);

    manager.disconnect("dev-1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_server_is_never_overwritten_without_asking() {
    let (dir, manager, edits) = edit_fixture(b"port = 80\n").await;
    let id = open_edit(&manager, &edits).await;
    std::fs::write(edits.local_path(&id).unwrap(), b"mine\n").unwrap();
    fail_an_upload(&manager, &edits, &id).await;
    let (port, fingerprint) = spawn_sftp_server().await;
    let other = manager_with_trust(dir.path(), port, &fingerprint);
    connect(&other, "dev-1", port).await;
    other.mkdir("dev-1", "/etc").await.unwrap();
    other
        .write_file("dev-1", "/etc/app.conf", b"theirs\n", &noop_progress())
        .await
        .unwrap();

    assert_eq!(edits.check(&other, &id).await.unwrap(), EditCheck::Conflict);
    let refused = edits.upload(&other, &id, false, &noop_progress()).await;
    assert_eq!(refused.unwrap(), EditUpload::Conflict);
    let remote = other
        .read_file("dev-1", "/etc/app.conf", &noop_progress())
        .await;
    assert_eq!(remote.unwrap(), b"theirs\n");

    let chosen = edits.upload(&other, &id, true, &noop_progress()).await;
    assert_eq!(chosen.unwrap(), EditUpload::Uploaded);

    manager.disconnect("dev-1").await;
    other.disconnect("dev-1").await;
}

/// An edit saved over a file the server lets nobody write: the upload is
/// refused before anything is written.
async fn refuse_an_upload(manager: &SftpManager, edits: &EditManager, id: &str) {
    manager
        .chmod("dev-1", "/etc/app.conf", 0o444)
        .await
        .unwrap();
    std::fs::write(edits.local_path(id).unwrap(), b"port = 8080\n").unwrap();
    edits
        .upload(manager, id, false, &noop_progress())
        .await
        .expect_err("the server refuses to open the file");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_upload_keeps_the_last_sync() {
    let (_dir, manager, edits) = edit_fixture(b"port = 80\n").await;
    let id = open_edit(&manager, &edits).await;
    let local = edits.local_path(&id).unwrap();
    refuse_an_upload(&manager, &edits, &id).await;
    assert_eq!(edits.check(&manager, &id).await.unwrap(), EditCheck::Clean);

    std::fs::write(&local, b"port = 80\n").unwrap();

    assert_eq!(
        edits.check(&manager, &id).await.unwrap(),
        EditCheck::Unchanged
    );
    manager.disconnect("dev-1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_made_after_a_refused_upload_is_a_conflict() {
    let (_dir, manager, edits) = edit_fixture(b"port = 80\n").await;
    let id = open_edit(&manager, &edits).await;
    refuse_an_upload(&manager, &edits, &id).await;
    manager
        .chmod("dev-1", "/etc/app.conf", 0o644)
        .await
        .unwrap();
    manager
        .write_file("dev-1", "/etc/app.conf", b"theirs\n", &noop_progress())
        .await
        .unwrap();

    assert_eq!(
        edits.check(&manager, &id).await.unwrap(),
        EditCheck::Conflict
    );
    manager.disconnect("dev-1").await;
}
