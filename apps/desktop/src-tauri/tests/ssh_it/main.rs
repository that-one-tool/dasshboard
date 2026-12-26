//! SSH integration tests.
//!
//! These run entirely in-process against a minimal `russh` **server** — no
//! Docker, no external SSH daemon, no network beyond `127.0.0.1` — so
//! `cargo test` passes on any machine. Each
//! test spins up its own throwaway server on an ephemeral port and drives the
//! real client stack (`spawn_shell` / `test_connection`), exercising:
//!
//! - password auth success / wrong password ⇒ `SshAuth`,
//! - unreachable host ⇒ `SshConnect`,
//! - echo through the PTY (write bytes, read them back),
//! - host-key TOFU accept / reject / mismatch,
//! - the host-key prompt **timeout** path (via an injected short timeout).
//!
//! The known-hosts *matching* logic is unit-tested separately in
//! `known_hosts.rs`; here we test the end-to-end handshake behaviour.
//!
//! This is a Cargo integration test (`tests/`), so it drives `dasshboard_lib`
//! through its public API rather than reaching into private internals.

mod support;

mod connect;
mod host_keys;
mod jump_host;
mod keyboard_interactive;
mod shell;
mod teardown;
mod tunnel_backpressure;
mod tunnel_dynamic;
mod tunnel_jump_host;
mod tunnel_local;
mod tunnel_remote;
mod tunnel_remote_changes;
mod x11;
