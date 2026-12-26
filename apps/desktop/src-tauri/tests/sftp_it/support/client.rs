use std::sync::Arc;
use std::time::Duration;

use dasshboard_lib::error::AppError;
use dasshboard_lib::known_hosts::{KnownHost, KnownHostsStore};
use dasshboard_lib::sftp::{SftpManager, SftpParams};
use dasshboard_lib::ssh::connector::{ConnectTimeouts, SshConnector};
use dasshboard_lib::ssh::params::{AuthCredentials, JumpHop, KeepaliveConfig, SshTarget};
use dasshboard_lib::ssh::prompts::{AuthPromptPayload, ConnectPrompter, HostKeyPromptPayload};

use crate::support::{TEST_PASSWORD, TEST_USER};

/* ------------------------------------------------------------------------- *
 * Test scaffolding: a no-op sink + a pre-trusted manager
 * ------------------------------------------------------------------------- */

pub(crate) struct NoopPrompter;

impl ConnectPrompter for NoopPrompter {
    fn on_host_key_prompt(&self, _payload: HostKeyPromptPayload) {}
    fn on_auth_prompt(&self, _payload: AuthPromptPayload) {}
}

pub(crate) fn manager_with_trust(
    dir: &std::path::Path,
    port: u16,
    fingerprint: &str,
) -> SftpManager {
    manager_trusting(dir, &[port], fingerprint)
}

pub(crate) fn manager_trusting(
    dir: &std::path::Path,
    ports: &[u16],
    fingerprint: &str,
) -> SftpManager {
    let timeouts = ConnectTimeouts {
        connect: Duration::from_secs(10),
        prompt: Duration::from_secs(60),
        handshake: Duration::from_secs(10),
    };
    manager_on(trusting_store(dir, ports, fingerprint), timeouts)
}

/// A manager whose every timeout is one second.
pub(crate) fn impatient_manager(
    dir: &std::path::Path,
    port: u16,
    fingerprint: &str,
) -> SftpManager {
    let second = Duration::from_secs(1);
    let timeouts = ConnectTimeouts {
        connect: second,
        prompt: second,
        handshake: second,
    };
    manager_on(trusting_store(dir, &[port], fingerprint), timeouts)
}

fn manager_on(known_hosts: Arc<KnownHostsStore>, timeouts: ConnectTimeouts) -> SftpManager {
    SftpManager::new(Arc::new(SshConnector::new(known_hosts, timeouts)))
}

fn trusting_store(dir: &std::path::Path, ports: &[u16], fingerprint: &str) -> Arc<KnownHostsStore> {
    let known_hosts = KnownHostsStore::load(dir.to_path_buf());
    for &port in ports {
        known_hosts
            .trust(
                "127.0.0.1",
                port,
                KnownHost {
                    key_type: "ssh-ed25519".to_string(),
                    fingerprint: fingerprint.to_string(),
                },
            )
            .expect("seed trusted host key");
    }
    Arc::new(known_hosts)
}

/// SFTP params for `device_id` on the local test server as `TEST_USER`,
/// through `jump` if any.
pub(crate) fn sftp_params(device_id: &str, port: u16, jump: Option<JumpHop>) -> SftpParams {
    SftpParams {
        device_id: device_id.to_string(),
        target: SshTarget {
            host: "127.0.0.1".to_string(),
            port,
            username: TEST_USER.to_string(),
            creds: AuthCredentials::Password(TEST_PASSWORD.to_string()),
            jump,
            keepalive: KeepaliveConfig::disabled(),
        },
    }
}

pub(crate) async fn connect(manager: &SftpManager, device_id: &str, port: u16) -> String {
    manager
        .connect(sftp_params(device_id, port, None), Arc::new(NoopPrompter))
        .await
        .expect("SFTP connect")
}

/// Connect `device_id` to the SFTP server on `port` through the jump host on
/// `jump_port`, authenticating to the jump host with `jump_password`.
pub(crate) async fn connect_via_jump(
    manager: &SftpManager,
    port: u16,
    jump_port: u16,
    jump_password: &str,
) -> Result<String, AppError> {
    manager
        .connect(
            sftp_params(
                "dev-1",
                port,
                Some(JumpHop {
                    host: "127.0.0.1".to_string(),
                    port: jump_port,
                    username: TEST_USER.to_string(),
                    creds: AuthCredentials::Password(jump_password.to_string()),
                }),
            ),
            Arc::new(NoopPrompter),
        )
        .await
}

pub(crate) fn noop_progress() -> Box<dyn Fn(u64, u64) + Send + Sync> {
    Box::new(|_, _| {})
}
