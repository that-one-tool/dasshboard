use super::*;
#[cfg(unix)]
use crate::session_registry::open_channels;
use crate::session_sink::testing::RecordingSink;

fn spawn_shell(registry: &Arc<SessionRegistry>, shell: &str, sink: &Arc<RecordingSink>) {
    let params = LocalShellParams {
        shell: Some(shell.to_string()),
        cwd: None,
        cols: 80,
        rows: 24,
        connect_snippet: None,
    };
    let session = NewSession {
        id: "ls1".to_string(),
        sink: Arc::clone(sink) as Arc<dyn SessionSink>,
    };
    spawn_session(registry, session, params);
}

/// A shell around a bare PTY, with no threads: writes fail as if the
/// writer thread were gone. The shell runs while the returned sender lives.
#[cfg(unix)]
fn detached_shell() -> (LiveShell, mpsc::Sender<Option<u32>>) {
    let pair = native_pty_system().openpty(pty_size(80, 24)).unwrap();
    let (write_tx, _) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel(1);
    let (kill_tx, _) = std::sync::mpsc::channel();
    let shell = LiveShell {
        master: pair.master,
        write_tx,
        done_rx,
        kill_tx,
        reader_done: Arc::new(AtomicBool::new(false)),
    };
    (shell, done_tx)
}

#[test]
fn a_terminal_size_is_clamped_to_what_a_pty_takes() {
    let size = pty_size(70_000, 0);

    assert_eq!((size.cols, size.rows), (u16::MAX, 1));
}

#[cfg(unix)]
#[tokio::test]
async fn a_resize_clamps_the_size() {
    let (mut shell, _done_tx) = detached_shell();
    let (handle, mut controls) = open_channels();
    handle.size.send_replace(Some((70_000, 30)));

    let master = shell.master.as_mut();
    let end = apply_next_control(
        &mut controls.input,
        &mut controls.resizes,
        &shell.write_tx,
        master,
    );

    assert_eq!(end.await, None);
    let size = shell.master.get_size().unwrap();
    assert_eq!((size.cols, size.rows), (u16::MAX, 30));
}

#[cfg(unix)]
#[tokio::test]
async fn a_write_to_a_dead_pty_ends_the_session() {
    let (mut shell, _done_tx) = detached_shell();
    let (handle, mut controls) = open_channels();
    handle.input.send(b"x".to_vec()).await.unwrap();

    let status = pump_controls(&mut controls, &mut shell).await;

    assert_eq!(status, SessionStatus::Exited);
}

#[cfg(unix)]
#[tokio::test]
async fn a_disconnect_ends_the_session_even_with_a_write_queued() {
    let (mut shell, _done_tx) = detached_shell();
    let (handle, mut controls) = open_channels();
    handle.input.send(b"x".to_vec()).await.unwrap();
    handle.stop.send_replace(true);

    // A write applied first would end the session as Exited.
    let status = pump_controls(&mut controls, &mut shell).await;

    assert_eq!(status, SessionStatus::Disconnected);
}

/// End-to-end: spawn a real shell and confirm the lifecycle + read pump +
/// teardown. Uses a fast shell per OS (`cmd.exe` / `/bin/sh`). No hardware
/// needed (unlike serial).
///
/// The interactive command round-trip is asserted only on Unix: under
/// Windows ConPTY the pty emits a cursor-position query (`ESC[6n`) and the
/// shell waits for the terminal to answer before it echoes — the real app's
/// xterm.js answers automatically, but this headless test does not, so on
/// Windows we assert only that the shell spawned and produced output.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spawns_shell_reports_lifecycle_and_reads_output() {
    let shell = if cfg!(windows) {
        "cmd.exe".to_string()
    } else {
        "/bin/sh".to_string()
    };
    let registry = Arc::new(SessionRegistry::new());
    let sink = Arc::new(RecordingSink::default());
    spawn_shell(&registry, &shell, &sink);

    // Let the shell come up and emit its initial output (prompt / pty setup).
    let mut got_output = false;
    for _ in 0..60 {
        if !sink.text().is_empty() {
            got_output = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(got_output, "expected the shell to produce some output");
    assert_eq!(sink.statuses().first(), Some(&SessionStatus::Connecting));
    assert!(sink.statuses().contains(&SessionStatus::Connected));

    // On Unix, also verify the write path: a `sh` echoes the marker back
    // without needing a DSR answer.
    #[cfg(not(windows))]
    {
        registry
            .write_stdin("ls1", b"echo DASH_MARKER_OK\n".to_vec())
            .await;
        let mut seen = false;
        for _ in 0..60 {
            if sink.text().contains("DASH_MARKER_OK") {
                seen = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(
            seen,
            "expected the shell to echo the marker; got: {:?}",
            sink.text()
        );
    }

    registry.disconnect_all().await;
    assert_eq!(registry.session_count(), 0);
}

/// A background job still holding the PTY must not keep the reader thread
/// (and with it the PTY) alive once the session ends. Disowned, so no shell
/// hangs it up on exit: bash would, dash (`/bin/sh` on Ubuntu) never does.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_background_job_does_not_keep_the_reader_alive() {
    let registry = Arc::new(SessionRegistry::new());
    let sink = Arc::new(RecordingSink::default());
    spawn_shell(&registry, "/bin/sh", &sink);
    registry
        .write_stdin("ls1", b"sleep 5 & disown; echo JOB_STARTED\n".to_vec())
        .await;
    for _ in 0..60 {
        if sink.text().contains("JOB_STARTED\r\n") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    registry.disconnect_all().await;

    // Only the test's own reference is left once every thread let go.
    for _ in 0..50 {
        if Arc::strong_count(&sink) == 1 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the reader thread outlived the session");
}

/// A shell that ignores both the hangup and EOF is killed once the
/// session ends, so it can't keep the PTY and the reader thread alive.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_ignoring_hangup_and_eof_is_killed() {
    if !std::path::Path::new("/bin/bash").exists() {
        return;
    }
    let registry = Arc::new(SessionRegistry::new());
    let sink = Arc::new(RecordingSink::default());
    spawn_shell(&registry, "/bin/bash", &sink);
    // The quotes keep the echoed command line from matching the output.
    registry
        .write_stdin(
            "ls1",
            b"trap '' HUP; set -o ignoreeof; echo AR''MED\n".to_vec(),
        )
        .await;
    for _ in 0..60 {
        if sink.text().contains("ARMED\r\n") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(sink.text().contains("ARMED\r\n"), "got: {:?}", sink.text());

    registry.disconnect_all().await;

    for _ in 0..150 {
        if Arc::strong_count(&sink) == 1 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the shell outlived the session");
}
