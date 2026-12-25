//! How a terminal session (SSH, serial or local shell) reports to the frontend:
//! its lifecycle [`SessionStatus`] and the [`SessionSink`] it streams into.

use std::time::Duration;

use crate::error::AppError;

/// Lifecycle status mirrored to the frontend `session_status` event
/// (SPEC.md §5). Serializes to the exact lowercase strings in the spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStatus {
    Connecting,
    Connected,
    /// Ended by the user, or the connection was lost (auto-reconnect applies).
    Disconnected,
    /// The shell ended on its own with exit code 0 (`exit`, `logout`, ...): the
    /// frontend must not auto-reconnect it. Any other end — a failure code, a
    /// kill by signal (e.g. a reboot), no exit status at all — is
    /// `Disconnected`.
    Exited,
    Error,
}

impl SessionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            SessionStatus::Connecting => "connecting",
            SessionStatus::Connected => "connected",
            SessionStatus::Disconnected => "disconnected",
            SessionStatus::Exited => "exited",
            SessionStatus::Error => "error",
        }
    }

    /// Whether the session is over (no more output will come).
    pub(crate) fn is_final(self) -> bool {
        !matches!(self, SessionStatus::Connecting | SessionStatus::Connected)
    }

    /// The final status of a shell that ended on its own, from its exit code
    /// (`None` when none was reported): only a clean exit is `Exited`.
    pub(crate) fn for_shell_exit(exit_code: Option<u32>) -> SessionStatus {
        if exit_code == Some(0) {
            SessionStatus::Exited
        } else {
            SessionStatus::Disconnected
        }
    }
}

/// Sink for everything a terminal session surfaces to the frontend; an SSH
/// session's prompts go to the prompter it is spawned with. The production
/// impl emits Tauri events / streams over the IPC channel; the test impl
/// records into channels. Kept object-safe (`Arc<dyn SessionSink>`).
pub trait SessionSink: Send + Sync {
    /// Verbatim server output bytes → per-session IPC channel (SPEC.md §3).
    fn on_data(&self, bytes: &[u8]);
    /// A lifecycle change → `session_status` event.
    fn on_status(&self, status: SessionStatus, message: Option<String>);
    /// The session ended on `err` → an `error` `session_status` event. The
    /// production sink adds the error's code, so the frontend can tell a drop
    /// worth retrying from a failure a retry would only repeat (a wrong
    /// password, a rejected host key).
    fn on_error(&self, err: &AppError) {
        self.on_status(SessionStatus::Error, Some(err.to_string()));
    }
    /// The connection's latest round-trip time → `session_latency` event.
    fn on_latency(&self, _latency: Duration) {}
}

/// A sink that records what a session reports, for the session tests.
#[cfg(test)]
pub(crate) mod testing {
    use std::sync::Mutex;

    use super::{SessionSink, SessionStatus};

    #[derive(Default)]
    pub(crate) struct RecordingSink {
        data: Mutex<Vec<u8>>,
        statuses: Mutex<Vec<SessionStatus>>,
    }

    impl RecordingSink {
        pub(crate) fn data(&self) -> Vec<u8> {
            self.data.lock().unwrap().clone()
        }

        pub(crate) fn text(&self) -> String {
            String::from_utf8_lossy(&self.data()).into_owned()
        }

        pub(crate) fn statuses(&self) -> Vec<SessionStatus> {
            self.statuses.lock().unwrap().clone()
        }
    }

    impl SessionSink for RecordingSink {
        fn on_data(&self, bytes: &[u8]) {
            self.data.lock().unwrap().extend_from_slice(bytes);
        }

        fn on_status(&self, status: SessionStatus, _message: Option<String>) {
            self.statuses.lock().unwrap().push(status);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_status_serializes_to_spec_strings() {
        assert_eq!(SessionStatus::Connecting.as_str(), "connecting");
        assert_eq!(SessionStatus::Connected.as_str(), "connected");
        assert_eq!(SessionStatus::Disconnected.as_str(), "disconnected");
        assert_eq!(SessionStatus::Error.as_str(), "error");
        assert_eq!(SessionStatus::Exited.as_str(), "exited");
    }

    #[test]
    fn only_an_ended_session_has_a_final_status() {
        assert!(!SessionStatus::Connecting.is_final());
        assert!(!SessionStatus::Connected.is_final());
        assert!(SessionStatus::Disconnected.is_final());
        assert!(SessionStatus::Exited.is_final());
        assert!(SessionStatus::Error.is_final());
    }

    #[test]
    fn only_a_clean_shell_exit_is_exited() {
        assert_eq!(
            SessionStatus::for_shell_exit(Some(0)),
            SessionStatus::Exited
        );
        assert_eq!(
            SessionStatus::for_shell_exit(Some(1)),
            SessionStatus::Disconnected
        );
        assert_eq!(
            SessionStatus::for_shell_exit(None),
            SessionStatus::Disconnected
        );
    }
}
