use super::*;
use std::sync::Arc;

use crate::device::{Auth, Connection, FlowControl, Forward, ForwardKind, Parity, X11Mode};
use crate::known_hosts::KnownHostsStore;
use crate::profile::{Grid, Pane, ProfileTab};
use crate::profile_store::ProfileStore;
use crate::secret::{FailingSecretStore, InMemorySecretStore};
use crate::settings::SettingsStore;
use crate::ssh::connector::{ConnectTimeouts, SshConnector};
use crate::store::DeviceStore;
use crate::tunnel::TunnelManager;
use tempfile::tempdir;
use uuid::Uuid;

mod commands;
mod devices;
mod profiles;

/// Same shape as the `commands` test helper: a real (temp-dir-backed)
/// store stack plus an in-memory keyring, no Tauri runtime required.
pub(super) fn test_state(dir: &std::path::Path) -> AppState {
    let known_hosts = Arc::new(KnownHostsStore::load(dir.to_path_buf()));
    let ssh = Arc::new(SshConnector::new(known_hosts, ConnectTimeouts::default()));
    let tunnel_manager = Arc::new(TunnelManager::new(Arc::clone(&ssh)));
    let sftp_manager = Arc::new(crate::sftp::SftpManager::new(Arc::clone(&ssh)));
    AppState {
        device_store: DeviceStore::load(dir.to_path_buf()),
        profile_store: ProfileStore::load(dir.to_path_buf()),
        settings_store: SettingsStore::load(dir.to_path_buf()),
        workspace_store: crate::workspace_store::WorkspaceStore::load(dir.to_path_buf()),
        secret_store: Arc::new(InMemorySecretStore::new()),
        ssh,
        tunnel_manager,
        sftp_manager,
        edit_manager: crate::sftp_edit::EditManager::new(dir.join("sftp-edit")),
        sessions: Arc::new(crate::session_registry::SessionRegistry::new()),
        bookmark_store: crate::bookmark_store::BookmarkStore::load(dir.to_path_buf()),
        command_store: crate::command_library::CommandStore::load(dir.to_path_buf()),
    }
}

pub(super) fn sample_device(name: &str) -> Device {
    Device {
        id: String::new(),
        name: name.to_string(),
        connection: Connection::Ssh {
            host: "192.168.1.10".to_string(),
            port: 22,
            username: "admin".to_string(),
            auth: Auth::Password,
            forwards: Vec::new(),
            tunnel_auto_start: false,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
            proxy_jump: None,
        },
        auto_reconnect: false,
        tags: Vec::new(),
        connect_snippet: None,
    }
}

fn sample_serial_device(name: &str) -> Device {
    Device {
        id: String::new(),
        name: name.to_string(),
        connection: Connection::Serial {
            port_name: "COM3".to_string(),
            baud_rate: 115200,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
            flow_control: FlowControl::None,
        },
        auto_reconnect: false,
        tags: Vec::new(),
        connect_snippet: None,
    }
}

fn sample_profile(name: &str) -> Profile {
    Profile {
        id: String::new(),
        name: name.to_string(),
        tabs: vec![ProfileTab {
            name: name.to_string(),
            grid: Grid {
                rows: 1,
                cols: 2,
                row_sizes: vec![1.0],
                col_sizes: vec![0.5, 0.5],
            },
            panes: vec![Pane { device_id: None }, Pane { device_id: None }],
        }],
    }
}

/* -- import risks --------------------------------------------------- */

fn with_ssh(
    name: &str,
    edit: impl FnOnce(&mut Auth, &mut Vec<Forward>, &mut bool, &mut bool),
) -> Device {
    let mut device = sample_device(name);
    if let Connection::Ssh {
        auth,
        forwards,
        tunnel_auto_start,
        forward_agent,
        ..
    } = &mut device.connection
    {
        edit(auth, forwards, tunnel_auto_start, forward_agent);
    }
    device
}

fn forward(id: &str, kind: ForwardKind) -> Forward {
    Forward {
        id: id.to_string(),
        name: id.to_string(),
        kind,
        local_addr: "127.0.0.1".to_string(),
        local_port: 3000,
        remote_host: "localhost".to_string(),
        remote_port: 8080,
    }
}

fn local_shell(name: &str, shell: Option<&str>, snippet: Option<&str>) -> Device {
    Device {
        id: String::new(),
        name: name.to_string(),
        connection: Connection::LocalShell {
            shell: shell.map(str::to_string),
            cwd: None,
        },
        auto_reconnect: false,
        tags: Vec::new(),
        connect_snippet: snippet.map(str::to_string),
    }
}

pub(super) fn exported(devices: Vec<Device>) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempdir().unwrap();
    let state = test_state(dir.path());
    for device in devices {
        state.device_store.upsert(device).unwrap();
    }
    let file = dir.path().join("devices-export.json");
    export_devices_impl(&state, &file).unwrap();
    (dir, file)
}
