//! Which settings of an imported device the user must confirm before the
//! import (an import file may come from anyone), and how each is recognised.

use serde::{Deserialize, Serialize};

use crate::device::{Auth, Connection, Device, Forward, ForwardKind, X11Mode};

/// A setting an imported device would act with on this machine, or expose it
/// by: listed for the user to confirm before the import (an import file may
/// come from anyone).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ImportRisk {
    /// Programs on the server could use this machine's SSH keys.
    AgentForwarding,
    /// Local ports open by themselves at launch.
    AutoStartForwards,
    /// At launch, the server can reach hosts from this machine (`ssh -R`).
    AutoStartRemoteForwards,
    /// A local shell that runs a program of the file's choosing.
    CustomShell,
    /// Commands typed into a local shell when it opens.
    LocalSnippet,
    /// A key file on a network share: reading it can send the Windows login
    /// (NTLM) to that server.
    NetworkKeyPath,
    /// A serial port name that opens a network share (same NTLM leak).
    NetworkSerialPort,
    /// A local shell starting in a network share (same NTLM leak).
    NetworkShellDir,
    /// Replaces a saved device that has the same id: what the app remembers
    /// for it (forwards left running, a running tunnel) then starts the
    /// imported forwards, auto-start or not.
    ReplacesForwards,
    /// Commands typed into a server's shell when it opens, new or changed.
    ServerSnippet,
    /// Programs on the server can open windows here, read keystrokes and
    /// capture the screen.
    TrustedX11Forwarding,
    /// Programs on the server can open windows here (e.g. a fake password
    /// dialog), but not read other windows or keystrokes.
    UntrustedX11Forwarding,
}

/// One imported device's risky settings, by name (how the user knows it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceRisks {
    pub name: String,
    pub risks: Vec<ImportRisk>,
}

/// The devices of an import that carry risky settings, in file order;
/// `saved` is the device list they would be merged into.
pub(super) fn risks_of(devices: &[Device], saved: &[Device]) -> Vec<DeviceRisks> {
    devices
        .iter()
        .map(|device| DeviceRisks {
            name: device.name.clone(),
            risks: device_risks(device, saved),
        })
        .filter(|device| !device.risks.is_empty())
        .collect()
}

fn device_risks(device: &Device, saved: &[Device]) -> Vec<ImportRisk> {
    match &device.connection {
        Connection::Ssh { forwards, .. } => {
            let mut risks = ssh_setting_risks(&device.connection);
            risks.extend(replaces_forwards(device, forwards, saved));
            risks.extend(server_snippet_risk(device, saved));
            risks
        }
        Connection::LocalShell { shell, cwd } => shell_risks(shell, cwd, device),
        Connection::Serial { port_name, .. } => {
            Vec::from_iter(is_network_port(port_name).then_some(ImportRisk::NetworkSerialPort))
        }
    }
}

/// The risks an SSH device carries whatever is already saved.
fn ssh_setting_risks(connection: &Connection) -> Vec<ImportRisk> {
    let Connection::Ssh {
        auth,
        forwards,
        tunnel_auto_start,
        forward_agent,
        x11_forwarding,
        ..
    } = connection
    else {
        return Vec::new();
    };
    let mut risks = Vec::new();
    risks.extend(forward_agent.then_some(ImportRisk::AgentForwarding));
    risks.extend(x11_risk(*x11_forwarding));
    risks.extend(auto_start_risk(*tunnel_auto_start, forwards));
    risks.extend(is_network_key(auth).then_some(ImportRisk::NetworkKeyPath));
    risks
}

fn x11_risk(mode: X11Mode) -> Option<ImportRisk> {
    match mode {
        X11Mode::Off => None,
        X11Mode::Untrusted => Some(ImportRisk::UntrustedX11Forwarding),
        X11Mode::Trusted => Some(ImportRisk::TrustedX11Forwarding),
    }
}

fn shell_risks(shell: &Option<String>, cwd: &Option<String>, device: &Device) -> Vec<ImportRisk> {
    let mut risks = Vec::new();
    risks.extend(is_set(shell.as_deref()).then_some(ImportRisk::CustomShell));
    let snippet = device.connect_snippet.as_deref();
    risks.extend(is_set(snippet).then_some(ImportRisk::LocalSnippet));
    let network_dir = cwd.as_deref().is_some_and(is_network_path);
    risks.extend(network_dir.then_some(ImportRisk::NetworkShellDir));
    risks
}

fn auto_start_risk(enabled: bool, forwards: &[Forward]) -> Option<ImportRisk> {
    if !enabled {
        return None;
    }
    if forwards.iter().any(|f| f.kind == ForwardKind::Remote) {
        return Some(ImportRisk::AutoStartRemoteForwards);
    }
    (!forwards.is_empty()).then_some(ImportRisk::AutoStartForwards)
}

fn replaces_forwards(
    device: &Device,
    forwards: &[Forward],
    saved: &[Device],
) -> Option<ImportRisk> {
    let replaces = saved.iter().any(|d| d.id == device.id);
    (replaces && !forwards.is_empty()).then_some(ImportRisk::ReplacesForwards)
}

/// Unchanged commands of a saved SSH device were already the user's; any
/// other would run on the server unseen.
fn server_snippet_risk(device: &Device, saved: &[Device]) -> Option<ImportRisk> {
    let snippet = device.connect_snippet();
    let unchanged = saved.iter().any(|d| {
        d.id == device.id
            && matches!(d.connection, Connection::Ssh { .. })
            && d.connect_snippet() == snippet
    });
    (is_set(snippet) && !unchanged).then_some(ImportRisk::ServerSnippet)
}

fn is_network_key(auth: &Auth) -> bool {
    matches!(auth, Auth::Key { key_path } if is_network_path(key_path))
}

/// A path that reaches another machine (over SMB, on Windows): UNC, i.e. any
/// two leading separators (`\\srv\share`, `/\srv`), also through the `\\?\`,
/// `\\.\` and `\??\` namespaces (`\\?\UNC\srv\share`, `GLOBALROOT`). Their
/// local forms (`\\.\COM10`, `\\?\C:\…`) are not.
fn is_network_path(path: &str) -> bool {
    let path = path.trim().replace('/', r"\");
    match strip_namespace(&path) {
        Some(rest) => {
            starts_with_ignore_case(rest, r"UNC\") || starts_with_ignore_case(rest, "GLOBALROOT")
        }
        None => path.starts_with(r"\\"),
    }
}

fn strip_namespace(path: &str) -> Option<&str> {
    [r"\\?\", r"\\.\", r"\??\"]
        .iter()
        .find_map(|prefix| path.strip_prefix(prefix))
}

fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// serialport opens a name that doesn't start with `\` as `\\.\<name>`.
fn is_network_port(name: &str) -> bool {
    let name = name.trim();
    if name.starts_with(['\\', '/']) {
        return is_network_path(name);
    }
    is_network_path(&format!(r"\\.\{name}"))
}

fn is_set(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfer::tests::{exported, sample_device, test_state};
    use crate::transfer::{import_devices_impl, preview_devices_import_impl};

    fn ssh_typing(snippet: Option<&str>) -> Device {
        Device {
            id: "box".to_string(),
            connect_snippet: snippet.map(str::to_string),
            ..sample_device("Box")
        }
    }

    fn saved_as(connection: Connection, snippet: &str) -> Device {
        Device {
            connection,
            ..ssh_typing(Some(snippet))
        }
    }

    fn listed_risks(device: Device, saved: &[Device]) -> Vec<ImportRisk> {
        risks_of(&[device], saved)
            .into_iter()
            .flat_map(|listed| listed.risks)
            .collect()
    }

    #[test]
    fn a_new_ssh_device_with_a_snippet_is_flagged() {
        let risks = listed_risks(ssh_typing(Some("uptime")), &[]);

        assert_eq!(risks, [ImportRisk::ServerSnippet]);
    }

    #[test]
    fn only_commands_that_differ_from_the_saved_ssh_device_are_flagged() {
        let saved = [ssh_typing(Some("uptime"))];

        assert_eq!(listed_risks(ssh_typing(Some("uptime")), &saved), []);
        assert_eq!(
            listed_risks(ssh_typing(Some("reboot")), &saved),
            [ImportRisk::ServerSnippet]
        );
        assert_eq!(listed_risks(ssh_typing(None), &saved), []);
    }

    #[test]
    fn a_blank_snippet_is_not_flagged() {
        assert_eq!(listed_risks(ssh_typing(Some(" \n ")), &[]), []);
    }

    #[test]
    fn the_same_commands_saved_for_another_kind_of_device_are_flagged() {
        let serial = Connection::Serial {
            port_name: "COM3".to_string(),
            baud_rate: 115200,
            data_bits: 8,
            parity: crate::device::Parity::None,
            stop_bits: 1,
            flow_control: crate::device::FlowControl::None,
        };
        let shell = Connection::LocalShell {
            shell: None,
            cwd: None,
        };
        for connection in [serial, shell] {
            let saved = [saved_as(connection, "uptime")];

            let risks = listed_risks(ssh_typing(Some("uptime")), &saved);

            assert_eq!(risks, [ImportRisk::ServerSnippet]);
        }
    }

    #[test]
    fn a_local_shell_snippet_is_listed_as_local_only() {
        let shell = Connection::LocalShell {
            shell: None,
            cwd: None,
        };

        let risks = listed_risks(saved_as(shell, "uptime"), &[]);

        assert_eq!(risks, [ImportRisk::LocalSnippet]);
    }

    #[test]
    fn server_commands_are_listed_after_the_other_risks() {
        let mut device = ssh_typing(Some("uptime"));
        if let Connection::Ssh { forward_agent, .. } = &mut device.connection {
            *forward_agent = true;
        }

        let risks = listed_risks(device, &[]);

        assert_eq!(
            risks,
            [ImportRisk::AgentForwarding, ImportRisk::ServerSnippet]
        );
    }

    #[test]
    fn an_import_needs_the_server_commands_to_be_confirmed() {
        let (_source, file) = exported(vec![ssh_typing(Some("uptime"))]);
        let dir = tempfile::tempdir().unwrap();
        let state = test_state(dir.path());

        assert!(import_devices_impl(&state, &file, &[]).is_err());
        assert!(state.device_store.list().is_empty());

        let confirmed = preview_devices_import_impl(&state, &file).unwrap();
        assert_eq!(confirmed[0].risks, [ImportRisk::ServerSnippet]);
        assert_eq!(import_devices_impl(&state, &file, &confirmed).unwrap(), 1);
    }

    #[test]
    fn network_paths_are_the_ones_that_reach_another_machine() {
        for path in [
            r"\\srv\share\id",
            "//srv/share/id",
            r"/\srv\share\id",
            r"\/srv\share\id",
            r"\\?\UNC\srv\share\id",
            r"\\.\unc\srv\share\id",
            r"\??\UNC\srv\share\id",
            r"\\?\GLOBALROOT\Device\Mup\srv\share",
            r"  \\srv\share\id",
        ] {
            assert!(is_network_path(path), "{path}");
        }
        for path in [
            r"C:\keys\id",
            "~/.ssh/id_ed25519",
            "/home/me/.ssh/id",
            r"\\?\C:\keys\id",
            r"\\.\COM10",
            r"\??\C:\keys\id",
        ] {
            assert!(!is_network_path(path), "{path}");
        }
    }

    /// serialport opens a name without a leading `\` as `\\.\<name>`.
    #[test]
    fn a_serial_port_reaches_a_share_through_the_device_namespace_too() {
        assert!(is_network_port(r"UNC\srv\share\x"));
        assert!(is_network_port(r"\\srv\share\x"));
        assert!(!is_network_port("COM3"));
        assert!(!is_network_port("/dev/ttyUSB0"));
        assert!(!is_network_port(r"\\.\COM10"));
    }
}
