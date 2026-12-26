use super::*;

mod forwards;
mod validation;
mod wire_format;

fn valid_password_device() -> Device {
    Device {
        id: "11111111-1111-4111-8111-111111111111".to_string(),
        name: "NAS".to_string(),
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

fn valid_key_device() -> Device {
    Device {
        connection: Connection::Ssh {
            host: "192.168.1.10".to_string(),
            port: 22,
            username: "admin".to_string(),
            auth: Auth::Key {
                key_path: "C:/Users/x/.ssh/id_ed25519".to_string(),
            },
            forwards: Vec::new(),
            tunnel_auto_start: false,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
            proxy_jump: None,
        },
        ..valid_password_device()
    }
}

fn valid_agent_device() -> Device {
    Device {
        connection: Connection::Ssh {
            host: "192.168.1.10".to_string(),
            port: 22,
            username: "admin".to_string(),
            auth: Auth::Agent {
                fingerprint: "SHA256:abc123".to_string(),
            },
            forwards: Vec::new(),
            tunnel_auto_start: false,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
            proxy_jump: None,
        },
        ..valid_password_device()
    }
}

fn valid_serial_device() -> Device {
    Device {
        id: "22222222-2222-4222-8222-222222222222".to_string(),
        name: "Arduino".to_string(),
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

fn valid_local_shell_device() -> Device {
    Device {
        id: "33333333-3333-4333-8333-333333333333".to_string(),
        name: "PowerShell".to_string(),
        connection: Connection::LocalShell {
            shell: Some("pwsh.exe".to_string()),
            cwd: None,
        },
        auto_reconnect: false,
        tags: Vec::new(),
        connect_snippet: None,
    }
}

fn with_x11(mode: X11Mode) -> Device {
    let mut device = valid_password_device();
    if let Connection::Ssh { x11_forwarding, .. } = &mut device.connection {
        *x11_forwarding = mode;
    }
    device
}

#[test]
fn a_serial_device_never_forwards_x11() {
    assert_eq!(valid_serial_device().x11_mode(), X11Mode::Off);
}

#[test]
fn x11_mode_tells_whether_forwarding_is_trusted() {
    assert_eq!(X11Mode::Off.trusted(), None);
    assert_eq!(X11Mode::Untrusted.trusted(), Some(false));
    assert_eq!(X11Mode::Trusted.trusted(), Some(true));
}

#[test]
fn agent_forwarding_does_not_depend_on_x11() {
    let mut device = with_x11(X11Mode::Trusted);
    if let Connection::Ssh { forward_agent, .. } = &mut device.connection {
        *forward_agent = true;
    }
    assert!(device.forward_agent_enabled());
}

#[test]
fn secret_method_reflects_kind_and_auth() {
    assert_eq!(valid_password_device().secret_method(), "password");
    assert_eq!(valid_key_device().secret_method(), "key");
    assert_eq!(valid_serial_device().secret_method(), "serial");
    assert!(valid_serial_device().is_serial());
    assert!(!valid_password_device().is_serial());
}

#[test]
fn connect_snippet_bytes_terminates_each_line_with_cr() {
    // Each line gets a carriage return; \n and \r\n are both normalized.
    assert_eq!(
        connect_snippet_bytes(Some("uptime\r\nwhoami\nexit")),
        Some(b"uptime\rwhoami\rexit\r".to_vec())
    );
    // A single line still gets a trailing CR so it executes.
    assert_eq!(connect_snippet_bytes(Some("ls")), Some(b"ls\r".to_vec()));
}

#[test]
fn connect_snippet_bytes_is_none_for_empty_or_whitespace() {
    assert_eq!(connect_snippet_bytes(None), None);
    assert_eq!(connect_snippet_bytes(Some("")), None);
    assert_eq!(connect_snippet_bytes(Some("   \n\t ")), None);
}
