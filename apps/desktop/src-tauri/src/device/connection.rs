//! How a device connects, and how records without a `kind` load.

use serde::{Deserialize, Serialize};

use super::{Auth, Forward};

/// The connection kind and its parameters. Internally tagged by `kind`
/// (`"ssh"` / `"serial"`) so it flattens cleanly onto `Device`.
///
/// `Serialize` is derived (emits the `kind` tag); `Deserialize` is hand-written
/// (see the impl below) so a missing `kind` defaults to `Ssh` for legacy
/// records — serde's derived internally-tagged deserializer would instead
/// reject a record with no tag.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Connection {
    #[serde(rename_all = "camelCase")]
    Ssh {
        host: String,
        port: u16,
        username: String,
        auth: Auth,
        /// Local port-forwards (`ssh -L`) configured on this device; empty for a
        /// device with no tunnels. `#[serde(default)]` keeps a devices.json
        /// written before forwarding existed loadable (a missing `forwards` reads
        /// back as `[]`) — the same always-emit-with-default pattern as
        /// `auto_reconnect`, so the field is always present on the wire and the
        /// frontend can rely on it existing.
        #[serde(default)]
        forwards: Vec<Forward>,
        /// Start this device's tunnel automatically when the app launches (binds
        /// all its `forwards`). Off by default; `#[serde(default)]` keeps older
        /// records loadable (reads back as `false`).
        #[serde(default)]
        tunnel_auto_start: bool,
        /// Optional jump host (`ProxyJump` / `ssh -J`): the **id of another saved
        /// SSH device** to first connect through, then open a direct-tcpip
        /// channel to this device's `host:port` over it. `None` ⇒ a direct
        /// connection. Single-hop only — the jump device's own `proxy_jump` is
        /// not chained. `#[serde(default)]` keeps a devices.json written before
        /// this field existed loadable (reads back as `None`); the field is
        /// always emitted (as `null` when absent) so the frontend can rely on it.
        #[serde(default)]
        proxy_jump: Option<String>,
        /// Forward the local SSH agent (`ssh -A`): when set, the app accepts the
        /// server's `auth-agent@openssh.com` channels and relays them to this
        /// machine's SSH agent, so programs on the remote host can use your local
        /// keys (e.g. `git push`, a further `ssh` hop) without copying any key to
        /// the server. Off by default; `#[serde(default)]` keeps a devices.json
        /// written before this field existed loadable (reads back as `false`), and
        /// the field is always emitted — the same pattern as `tunnel_auto_start`.
        #[serde(default)]
        forward_agent: bool,
        /// Forward X11: programs on the remote host show their windows on
        /// this machine's X server. Off by default, same pattern as
        /// `forward_agent`.
        #[serde(default)]
        x11_forwarding: X11Mode,
    },
    #[serde(rename_all = "camelCase")]
    Serial {
        port_name: String,
        baud_rate: u32,
        data_bits: u8,
        parity: Parity,
        stop_bits: u8,
        flow_control: FlowControl,
    },
    /// A local shell (PowerShell/bash/zsh/…) run under a PTY on this machine. No
    /// host/username/auth and NO keyring secret (like serial). Both fields are
    /// optional: `shell` empty/absent ⇒ the OS default shell, `cwd` empty/absent
    /// ⇒ the user's home directory.
    #[serde(rename_all = "camelCase")]
    LocalShell {
        /// Explicit shell binary, or `None`/empty for the OS default.
        #[serde(default)]
        shell: Option<String>,
        /// Startup working directory, or `None`/empty for the user's home.
        #[serde(default)]
        cwd: Option<String>,
    },
}

/// Serial parity bit (default `None`). Serializes to `"none"`/`"odd"`/`"even"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Parity {
    #[default]
    None,
    Odd,
    Even,
}

/// Serial flow control (default `None`). Serializes to
/// `"none"`/`"software"`/`"hardware"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum FlowControl {
    #[default]
    None,
    Software,
    Hardware,
}

/// X11 forwarding: off, untrusted (`ssh -X`: the remote client is limited by
/// the X SECURITY extension) or trusted (`ssh -Y`: full access to the display).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum X11Mode {
    #[default]
    Off,
    Untrusted,
    Trusted,
}

impl X11Mode {
    /// Whether forwarded clients are trusted; `None` when forwarding is off.
    pub fn trusted(self) -> Option<bool> {
        match self {
            X11Mode::Off => None,
            X11Mode::Untrusted => Some(false),
            X11Mode::Trusted => Some(true),
        }
    }
}

/// Default serial framing: 8 data bits, 1 stop bit — the near-universal 8-N-1
/// so a minimal serial device only needs `portName` + `baudRate`.
fn default_data_bits() -> u8 {
    8
}
fn default_stop_bits() -> u8 {
    1
}

/// The connection-kind tag as it appears (or defaults) on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
enum DeviceKind {
    #[default]
    Ssh,
    Serial,
    LocalShell,
}

/// Flat, all-optional view of a `Connection` used only for deserialization: it
/// lets `kind` default to `Ssh` (legacy records) and then dispatches to the
/// matching variant, reporting a missing required field per kind. Framing
/// params carry their defaults so a serial record needs only
/// `portName`/`baudRate`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectionRaw {
    #[serde(default)]
    kind: DeviceKind,
    host: Option<String>,
    port: Option<u16>,
    username: Option<String>,
    auth: Option<Auth>,
    #[serde(default)]
    forwards: Vec<Forward>,
    #[serde(default)]
    tunnel_auto_start: bool,
    #[serde(default)]
    proxy_jump: Option<String>,
    #[serde(default)]
    forward_agent: bool,
    #[serde(default)]
    x11_forwarding: X11Mode,
    port_name: Option<String>,
    baud_rate: Option<u32>,
    #[serde(default = "default_data_bits")]
    data_bits: u8,
    #[serde(default)]
    parity: Parity,
    #[serde(default = "default_stop_bits")]
    stop_bits: u8,
    #[serde(default)]
    flow_control: FlowControl,
    #[serde(default)]
    shell: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
}

impl ConnectionRaw {
    /// Build the SSH variant, erroring (with the missing field's wire name) if
    /// a required SSH field is absent — preserving the strictness the derived
    /// SSH deserializer had before serial support existed.
    fn into_ssh(self) -> Result<Connection, &'static str> {
        Ok(Connection::Ssh {
            host: self.host.ok_or("host")?,
            port: self.port.ok_or("port")?,
            username: self.username.ok_or("username")?,
            auth: self.auth.ok_or("auth")?,
            forwards: self.forwards,
            tunnel_auto_start: self.tunnel_auto_start,
            proxy_jump: self.proxy_jump,
            forward_agent: self.forward_agent,
            x11_forwarding: self.x11_forwarding,
        })
    }

    /// Build the serial variant, erroring if `portName`/`baudRate` are absent.
    fn into_serial(self) -> Result<Connection, &'static str> {
        Ok(Connection::Serial {
            port_name: self.port_name.ok_or("portName")?,
            baud_rate: self.baud_rate.ok_or("baudRate")?,
            data_bits: self.data_bits,
            parity: self.parity,
            stop_bits: self.stop_bits,
            flow_control: self.flow_control,
        })
    }

    /// Build the local-shell variant. Both fields are optional, so this never
    /// errors on a missing field.
    fn into_local_shell(self) -> Result<Connection, &'static str> {
        Ok(Connection::LocalShell {
            shell: self.shell,
            cwd: self.cwd,
        })
    }
}

impl<'de> Deserialize<'de> for Connection {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = ConnectionRaw::deserialize(deserializer)?;
        let built = match raw.kind {
            DeviceKind::Ssh => raw.into_ssh(),
            DeviceKind::Serial => raw.into_serial(),
            DeviceKind::LocalShell => raw.into_local_shell(),
        };
        built.map_err(<D::Error as serde::de::Error>::missing_field)
    }
}
