//! SFTP integration tests.
//!
//! Like `ssh_it.rs`, these run entirely in-process: a minimal `russh` **server**
//! that accepts the `sftp` subsystem and serves it from an in-memory filesystem
//! via `russh_sftp::server`. The real client stack — `SftpManager`, which reuses
//! `ssh`'s connect + auth + host-key-TOFU path, then `russh_sftp`'s client
//! over the channel — is driven end to end: connect, list, upload, download,
//! mkdir, rename, and remove all round-trip over a real SSH channel with no
//! Docker and no external SFTP daemon.

mod connection;
mod edit_server;
mod edits;
mod file_transfers;
mod folder_transfers;
mod listing;
mod open_file;
mod support;
