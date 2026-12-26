//! The SSH connection layer shared by shells (`session`), tunnels and SFTP.

mod abandon_guard;
pub(crate) mod close;
mod conn_log;
pub mod connector;
mod deadline;
mod establish;
pub(crate) mod handler;
mod interactive_auth;
mod jump_channel;
pub(crate) mod latency;
pub mod params;
pub mod prompts;
mod tcp_connect;
