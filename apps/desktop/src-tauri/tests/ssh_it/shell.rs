use crate::support::{
    await_session_count, await_settled, connector_with, new_session, new_sink, pw_params,
    read_until_marker, recv_timeout, seed_trusted, spawn_agent_probe_server,
    spawn_flooding_echo_server, spawn_pty_size_server, spawn_test_server, PtySize, TEST_PASSWORD,
};
use dasshboard_lib::session::{spawn_shell, ConnectParams};
use dasshboard_lib::session_registry::SessionRegistry;
use dasshboard_lib::session_sink::SessionStatus;
use std::sync::Arc;
use std::time::Duration;

/* ------------------------------------------------------------------------- *
 * Live session — PTY echo + cleanup
 * ------------------------------------------------------------------------- */

/// Spawn a session, wait for Connected, type `line`, and return the final status.
async fn final_status_after_typing(line: &[u8]) -> SessionStatus {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_test_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));

    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );
    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");

    registry.write_stdin("s1", line.to_vec()).await;
    await_settled(&mut chans.status_rx).await.0
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_registry_tracks_an_ssh_session_until_it_ends() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_test_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), port);
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let registry = Arc::new(SessionRegistry::new());
    let (sink, prompter, mut chans) = new_sink();

    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );
    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");
    assert_eq!(registry.session_count(), 1);

    registry.disconnect("s1");
    assert_eq!(
        await_settled(&mut chans.status_rx).await.0,
        SessionStatus::Disconnected
    );
    await_session_count(&registry, 0).await;
}

/// Not `Disconnected`: the frontend must not auto-reconnect a shell the user
/// ended themselves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_that_exits_cleanly_reports_exited() {
    assert_eq!(
        final_status_after_typing(b"exit\n").await,
        SessionStatus::Exited
    );
}

/// A shell ending with a failure code (or killed, e.g. on reboot) isn't a
/// deliberate logout: it stays `Disconnected`, so auto-reconnect applies.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_that_exits_with_a_failure_code_reports_disconnected() {
    assert_eq!(
        final_status_after_typing(b"exit 1\n").await,
        SessionStatus::Disconnected
    );
}

/// A write whose output floods back while it is still being sent (a big paste
/// into a busy remote shell) must round-trip in full. The shell pump used to
/// stop reading server output while a write waited on russh, so russh's
/// session loop blocked delivering that output and never got to the window
/// adjust the write was waiting on: the terminal froze until a reconnect.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn output_flooding_back_during_a_write_does_not_freeze_the_session() {
    const PAYLOAD_LEN: usize = 256 * 1024;
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_flooding_echo_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));

    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );
    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");

    registry.write_stdin("s1", vec![b'x'; PAYLOAD_LEN]).await;

    let mut received = 0;
    while received < PAYLOAD_LEN {
        match recv_timeout(&mut chans.data_rx, Duration::from_secs(5)).await {
            Some(chunk) => received += chunk.len(),
            None => break,
        }
    }
    assert_eq!(received, PAYLOAD_LEN, "the echo stalled");

    registry.disconnect("s1");
    await_session_count(&registry, 0).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn echo_through_pty_and_clean_disconnect() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_test_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));

    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );

    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");
    assert_eq!(registry.session_count(), 1);

    registry.write_stdin("s1", b"hello\n".to_vec()).await;

    // Collect echoed bytes until we see our payload (or time out).
    let mut seen = Vec::new();
    for _ in 0..50 {
        match recv_timeout(&mut chans.data_rx, Duration::from_secs(5)).await {
            Some(chunk) => {
                seen.extend_from_slice(&chunk);
                if seen.windows(5).any(|w| w == b"hello") {
                    break;
                }
            }
            None => break,
        }
    }
    assert!(
        seen.windows(5).any(|w| w == b"hello"),
        "expected the PTY to echo 'hello', saw {:?}",
        String::from_utf8_lossy(&seen)
    );

    registry.disconnect("s1");

    // The task removes its own map entry on exit; wait for that to settle.
    let (final_status, _) = await_settled(&mut chans.status_rx).await;
    assert_eq!(final_status, SessionStatus::Disconnected);
    for _ in 0..50 {
        if registry.session_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        registry.session_count(),
        0,
        "session entry must be cleaned up"
    );
}

/// A pane resized while its host-key prompt is pending opens its PTY at the
/// latest size, not the one it asked to connect with.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resize_while_connecting_opens_the_pty_at_the_latest_size() {
    let dir = tempfile::tempdir().unwrap();
    let (port, mut pty_sizes) = spawn_pty_size_server().await;
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );
    let prompt = recv_timeout(&mut chans.prompts.host_key_rx, Duration::from_secs(10))
        .await
        .expect("a host_key_prompt");

    registry.resize_pty("s1", 100, 30);
    registry.resize_pty("s1", 132, 43);
    ssh.prompts().respond_host_key(&prompt.prompt_id, true);

    let opened = recv_timeout(&mut pty_sizes, Duration::from_secs(10)).await;
    assert_eq!(opened, Some(PtySize::Opened(132, 43)));
    registry.disconnect("s1");
}

/// A pane resized once its shell is open changes the remote window size.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resize_of_an_open_shell_changes_the_remote_window_size() {
    let dir = tempfile::tempdir().unwrap();
    let (port, mut pty_sizes) = spawn_pty_size_server().await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));
    let (sink, prompter, mut chans) = new_sink();
    spawn_shell(
        &registry,
        &ssh,
        new_session("s1", sink),
        pw_params(port),
        prompter,
    );
    let opened = recv_timeout(&mut pty_sizes, Duration::from_secs(10)).await;
    assert_eq!(opened, Some(PtySize::Opened(80, 24)));
    assert_eq!(
        await_settled(&mut chans.status_rx).await.0,
        SessionStatus::Connected
    );

    registry.resize_pty("s1", 132, 43);

    let resized = recv_timeout(&mut pty_sizes, Duration::from_secs(10)).await;
    assert_eq!(resized, Some(PtySize::Resized(132, 43)));
    registry.disconnect("s1");
}

/// A device's connect snippet is typed into the shell right after it opens: the
/// echo server reflects it back, so we should see the snippet's commands — each
/// terminated with a carriage return — arrive on the data channel without any
/// `write_stdin` from the test.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connect_snippet_is_sent_to_the_shell_on_connect() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_test_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));

    let (sink, prompter, mut chans) = new_sink();
    let params = ConnectParams {
        connect_snippet: Some("uptime\nwhoami".to_string()),
        ..pw_params(port)
    };
    spawn_shell(&registry, &ssh, new_session("s1", sink), params, prompter);

    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");

    // The snippet is sent by the session itself (no write_stdin here); the echo
    // server reflects it, so we expect to see both commands, each CR-terminated.
    let mut seen = Vec::new();
    for _ in 0..50 {
        match recv_timeout(&mut chans.data_rx, Duration::from_secs(5)).await {
            Some(chunk) => {
                seen.extend_from_slice(&chunk);
                if seen.windows(8).any(|w| w == b"uptime\rw") {
                    break;
                }
            }
            None => break,
        }
    }
    assert!(
        seen.windows(7).any(|w| w == b"uptime\r"),
        "expected the snippet's first command CR-terminated, saw {:?}",
        String::from_utf8_lossy(&seen)
    );
    assert!(
        seen.windows(7).any(|w| w == b"whoami\r"),
        "expected the snippet's second command CR-terminated, saw {:?}",
        String::from_utf8_lossy(&seen)
    );

    registry.disconnect("s1");
}

/// Agent forwarding ON: the client must accept the server's
/// `auth-agent@openssh.com` channel. The probe server opens one on shell request
/// and reports acceptance; we assert it arrives. (The client then tries to reach
/// a local agent and may find none — that's fine; the accept happens first and is
/// what the gate controls.)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agent_forwarding_enabled_accepts_agent_channel() {
    let dir = tempfile::tempdir().unwrap();
    let (port, mut agent_rx) = spawn_agent_probe_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));

    let (sink, prompter, mut chans) = new_sink();
    let params = ConnectParams {
        forward_agent: true,
        ..pw_params(port)
    };
    spawn_shell(&registry, &ssh, new_session("s1", sink), params, prompter);

    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");

    let accepted = recv_timeout(&mut agent_rx, Duration::from_secs(5)).await;
    assert_eq!(
        accepted,
        Some(true),
        "with forwarding on, the client must accept the agent channel"
    );

    registry.disconnect("s1");
}

/// Agent forwarding OFF (the default): the client must REJECT the server's
/// agent-forward channel — russh's default handler would otherwise accept it, so
/// this locks in our override. A rejecting client sends no confirmation, so the
/// probe receiver stays empty within the timeout.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agent_forwarding_disabled_rejects_agent_channel() {
    let dir = tempfile::tempdir().unwrap();
    let (port, mut agent_rx) = spawn_agent_probe_server(TEST_PASSWORD).await;
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));

    let (sink, prompter, mut chans) = new_sink();
    let params = ConnectParams {
        forward_agent: false,
        ..pw_params(port)
    };
    spawn_shell(&registry, &ssh, new_session("s1", sink), params, prompter);

    let (status, message) = await_settled(&mut chans.status_rx).await;
    assert_eq!(status, SessionStatus::Connected, "message={message:?}");

    // No acceptance confirmation must arrive — the client rejected the channel.
    let accepted = recv_timeout(&mut agent_rx, Duration::from_secs(2)).await;
    assert_eq!(
        accepted, None,
        "with forwarding off, the client must reject the agent channel"
    );

    registry.disconnect("s1");
}

/// Four simultaneous live sessions, each with its own sink,
/// driven independently. Proves per-session channel routing — every pane's PTY
/// echoes back *its own* bytes and never another pane's — with all four open at
/// once, that `session_count()` reports 4 while live, and that it returns to 0
/// after every session disconnects. A routing bug (one session's channel bytes
/// delivered to another's sink) fails the cross-contamination assertion.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn four_concurrent_sessions_route_io_independently() {
    let dir = tempfile::tempdir().unwrap();
    let port = spawn_test_server(TEST_PASSWORD).await;
    // Pre-trust so none of the four blocks on a TOFU prompt.
    seed_trusted(dir.path(), port);
    let registry = Arc::new(SessionRegistry::new());
    let ssh = connector_with(dir.path(), Duration::from_secs(60));

    // Distinct, non-overlapping markers: no marker is a substring of another,
    // so "session i's sink contains marker j (j != i)" is exactly a misroute.
    let markers: [Vec<u8>; 4] = [
        b"PANE0DATA0\n".to_vec(),
        b"PANE1DATA1\n".to_vec(),
        b"PANE2DATA2\n".to_vec(),
        b"PANE3DATA3\n".to_vec(),
    ];

    // Spawn all four at once, each with its own independent sink.
    let mut channels = Vec::new();
    for i in 0..4 {
        let (sink, prompter, chans) = new_sink();
        spawn_shell(
            &registry,
            &ssh,
            new_session(&format!("s{i}"), sink),
            pw_params(port),
            prompter,
        );
        channels.push(chans);
    }

    // Every session must reach Connected.
    for (i, chans) in channels.iter_mut().enumerate() {
        let (status, message) = await_settled(&mut chans.status_rx).await;
        assert_eq!(
            status,
            SessionStatus::Connected,
            "session s{i} failed to connect: {message:?}"
        );
    }
    assert_eq!(
        registry.session_count(),
        4,
        "all four sessions must be live at once"
    );

    // Drive I/O on ALL of them: write each session its own distinct payload.
    for (i, marker) in markers.iter().enumerate() {
        registry.write_stdin(&format!("s{i}"), marker.clone()).await;
    }

    // Each session's sink must echo back its OWN marker and none of the others.
    for (i, chans) in channels.iter_mut().enumerate() {
        let seen = read_until_marker(&mut chans.data_rx, &markers[i]).await;
        assert!(
            seen.windows(markers[i].len()).any(|w| w == &markers[i][..]),
            "session s{i} never echoed its own bytes; saw {:?}",
            String::from_utf8_lossy(&seen)
        );
        for (j, foreign) in markers.iter().enumerate() {
            if j == i {
                continue;
            }
            assert!(
                !seen.windows(foreign.len()).any(|w| w == &foreign[..]),
                "session s{i} received session s{j}'s bytes — channel misrouting; saw {:?}",
                String::from_utf8_lossy(&seen)
            );
        }
    }

    // Disconnect all and prove every task tears its own entry down.
    for i in 0..4 {
        registry.disconnect(&format!("s{i}"));
    }
    await_session_count(&registry, 0).await;
    assert_eq!(
        registry.session_count(),
        0,
        "no session may leak after all four disconnect"
    );
}
