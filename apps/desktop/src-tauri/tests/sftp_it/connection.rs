use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use dasshboard_lib::error::AppError;
use dasshboard_lib::sftp::SftpManager;

use crate::support::{
    connect, connect_via_jump, impatient_manager, manager_trusting, manager_with_trust,
    sftp_params, spawn_faulty_sftp_server, spawn_freezable_sftp_server, spawn_jump_server,
    spawn_sftp_server, spawn_sftp_server_with_inactivity, Fault, FreezeControl, NoopPrompter,
    TEST_PASSWORD,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connect_resolves_home_and_lists_empty_root() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);

    let start = connect(&manager, "dev-1", port).await;
    assert_eq!(
        start, "/",
        "connect resolves the home directory via realpath(\".\")"
    );
    assert_eq!(manager.connection_count(), 1);

    let entries = manager.list("dev-1", "/").await.unwrap();
    assert!(entries.is_empty(), "a fresh in-memory root is empty");

    manager.disconnect("dev-1").await;
    assert_eq!(manager.connection_count(), 0);
}

/// ProxyJump for SFTP: the SFTP session to the target rides a `direct-tcpip`
/// channel over the jump host, and requests round-trip normally.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connects_and_browses_through_a_jump_host() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let jump_port = spawn_jump_server().await;
    let manager = manager_trusting(dir.path(), &[port, jump_port], &fp);

    let start = connect_via_jump(&manager, port, jump_port, TEST_PASSWORD)
        .await
        .expect("SFTP connect through the jump host");
    assert_eq!(start, "/");
    manager.mkdir("dev-1", "/via-jump").await.unwrap();
    let names: Vec<String> = manager
        .list("dev-1", "/")
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["via-jump"]);

    manager.disconnect("dev-1").await;
    assert_eq!(manager.connection_count(), 0);
}

/// A jump-host auth failure is reported against the jump host, which also
/// proves the connection really went through it (the target's credentials are
/// correct).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn jump_host_auth_failure_is_attributed_to_the_jump_host() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let jump_port = spawn_jump_server().await;
    let manager = manager_trusting(dir.path(), &[port, jump_port], &fp);

    let err = connect_via_jump(&manager, port, jump_port, "wrong")
        .await
        .expect_err("a wrong jump password must fail the connect");
    assert!(
        err.to_string().contains("jump host"),
        "error should name the jump host, got: {err}"
    );
    assert_eq!(manager.connection_count(), 0);
}

struct Upload {
    device_id: String,
    path: String,
    payload: Arc<[u8]>,
}

/// Run `upload`, counting each chunk written.
fn spawn_upload(manager: Arc<SftpManager>, upload: Upload, chunks: Arc<AtomicUsize>) {
    tokio::spawn(async move {
        let count_chunk = move |_: u64, _: u64| {
            chunks.fetch_add(1, Ordering::Relaxed);
        };
        let _ = manager
            .write_file(
                &upload.device_id,
                &upload.path,
                &upload.payload,
                &count_chunk,
            )
            .await;
    });
}

/// Uploads running at once, each with a 32 KiB write in flight: together more
/// than the test server's bounded socket buffers hold.
const STALLED_UPLOADS: usize = 64;

/// Chunks written before the uploads count as in full flow.
const FLOWING_CHUNKS: usize = 256;

/// Start `STALLED_UPLOADS` uploads on each of `device_ids`, returning their
/// written-chunk count.
fn spawn_uploads(manager: &Arc<SftpManager>, device_ids: &[&str]) -> Arc<AtomicUsize> {
    let chunks = Arc::new(AtomicUsize::new(0));
    let payload: Arc<[u8]> = vec![0u8; 4 << 20].into();
    let uploads = device_ids
        .iter()
        .flat_map(|device_id| (0..STALLED_UPLOADS).map(move |file| (device_id, file)));
    for (device_id, file) in uploads {
        let upload = Upload {
            device_id: device_id.to_string(),
            path: format!("/upload-{device_id}-{file}"),
            payload: Arc::clone(&payload),
        };
        spawn_upload(Arc::clone(manager), upload, Arc::clone(&chunks));
    }
    chunks
}

/// Freeze the server once the uploads are in full flow, then wait until it
/// froze and they stopped moving: the client's outbound path is full, so any
/// goodbye has to queue.
async fn freeze_mid_flow(freeze: &mut FreezeControl, chunks: &AtomicUsize) {
    let patience = Duration::from_secs(10);
    tokio::time::timeout(patience, await_past(chunks, FLOWING_CHUNKS))
        .await
        .expect("the uploads never got going");
    freeze.told.store(true, Ordering::Relaxed);
    let froze = tokio::time::timeout(patience, freeze.frozen.recv()).await;
    assert!(
        matches!(froze, Ok(Some(()))),
        "the server never stopped reading"
    );
    tokio::time::timeout(patience, await_still(chunks))
        .await
        .expect("the uploads never backed up");
}

async fn await_past(counter: &AtomicUsize, floor: usize) {
    while counter.load(Ordering::Relaxed) <= floor {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Return once `counter` stayed put for a while.
async fn await_still(counter: &AtomicUsize) {
    let mut last = counter.load(Ordering::Relaxed);
    loop {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let now = counter.load(Ordering::Relaxed);
        if now == last {
            return;
        }
        last = now;
    }
}

/// russh's disconnect only queues behind the data the stuck connection could
/// not send: closing must not wait on it (it holds up app quit).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnecting_from_a_server_that_stopped_reading_returns() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp, mut freeze) = spawn_freezable_sftp_server().await;
    let manager = Arc::new(manager_with_trust(dir.path(), port, &fp));
    connect(&manager, "dev-1", port).await;
    let chunks = spawn_uploads(&manager, &["dev-1"]);
    freeze_mid_flow(&mut freeze, &chunks).await;

    let closed = tokio::time::timeout(Duration::from_secs(2), manager.disconnect("dev-1")).await;

    assert!(
        closed.is_ok(),
        "the disconnect must not wait on the stuck server"
    );
}

/// App quit waits on `disconnect_all`: stuck connections close side by side,
/// each within one close grace (~300 ms), not one after the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnecting_all_closes_stuck_connections_together() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp, mut freeze) = spawn_freezable_sftp_server().await;
    let manager = Arc::new(manager_with_trust(dir.path(), port, &fp));
    connect(&manager, "dev-1", port).await;
    connect(&manager, "dev-2", port).await;
    let chunks = spawn_uploads(&manager, &["dev-1", "dev-2"]);
    freeze_mid_flow(&mut freeze, &chunks).await;
    let started = std::time::Instant::now();

    manager.disconnect_all().await;

    let one_close = Duration::from_millis(300);
    let took = started.elapsed();
    assert!(took < one_close * 3 / 2, "closing took {took:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_that_never_opens_sftp_times_the_connect_out() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_faulty_sftp_server(Fault::SilentSubsystem).await;
    let manager = impatient_manager(dir.path(), port, &fp);

    let params = sftp_params("dev-1", port, None);
    let connecting = manager.connect(params, Arc::new(NoopPrompter));
    let result = tokio::time::timeout(Duration::from_secs(5), connecting)
        .await
        .expect("the connect must give up on its own");

    match result {
        Err(AppError::SshConnect(message)) => assert!(message.contains("timed out"), "{message}"),
        other => panic!("expected a connect timeout, got {other:?}"),
    }
    assert_eq!(manager.connection_count(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_the_server_dropped_is_not_reported_connected() {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server_with_inactivity(Duration::from_millis(300)).await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;
    assert_eq!(manager.connected_devices(), vec!["dev-1".to_string()]);

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !manager.connected_devices().is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "a server-dropped connection must stop being reported as connected"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
