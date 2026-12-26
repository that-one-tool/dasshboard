use super::*;

#[test]
fn agent_auth_requires_a_fingerprint() {
    let mut device = valid_agent_device();
    if let Connection::Ssh { auth, .. } = &mut device.connection {
        *auth = Auth::Agent {
            fingerprint: String::new(),
        };
    }
    assert!(matches!(device.validate(), Err(AppError::Validation(_))));
}

#[test]
fn rejects_a_device_that_jumps_through_itself() {
    let device = Device {
        id: "self-id".to_string(),
        connection: Connection::Ssh {
            host: "10.0.0.5".to_string(),
            port: 22,
            username: "admin".to_string(),
            auth: Auth::Password,
            forwards: Vec::new(),
            tunnel_auto_start: false,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
            proxy_jump: Some("self-id".to_string()),
        },
        ..valid_password_device()
    };
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));

    // Jumping through a *different* device is fine.
    let ok = Device {
        connection: Connection::Ssh {
            host: "10.0.0.5".to_string(),
            port: 22,
            username: "admin".to_string(),
            auth: Auth::Password,
            forwards: Vec::new(),
            tunnel_auto_start: false,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
            proxy_jump: Some("other-id".to_string()),
        },
        ..valid_password_device()
    };
    assert!(ok.validate().is_ok());
}

#[test]
fn accepts_a_fully_populated_valid_device() {
    assert!(valid_password_device().validate().is_ok());
    assert!(valid_key_device().validate().is_ok());
    assert!(valid_serial_device().validate().is_ok());
}

#[test]
fn rejects_empty_name() {
    let device = Device {
        name: "  ".to_string(),
        ..valid_password_device()
    };
    let err = device.validate().unwrap_err();
    assert!(matches!(err, AppError::Validation(_)));
}

#[test]
fn rejects_control_characters_in_ssh_text_fields() {
    // A newline in host/username/keyPath (reachable via JSON import, which
    // only runs `validate()`) is rejected, so it can never be written into an
    // exported `ssh` config as an injected directive.
    for connection in [
        Connection::Ssh {
            host: "example.com\n    ProxyCommand calc".to_string(),
            port: 22,
            username: "admin".to_string(),
            auth: Auth::Password,
            forwards: Vec::new(),
            tunnel_auto_start: false,
            proxy_jump: None,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
        },
        Connection::Ssh {
            host: "h".to_string(),
            port: 22,
            username: "root\nProxyCommand x".to_string(),
            auth: Auth::Password,
            forwards: Vec::new(),
            tunnel_auto_start: false,
            proxy_jump: None,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
        },
        Connection::Ssh {
            host: "h".to_string(),
            port: 22,
            username: "admin".to_string(),
            auth: Auth::Key {
                key_path: "/k\nForwardAgent yes".to_string(),
            },
            forwards: Vec::new(),
            tunnel_auto_start: false,
            proxy_jump: None,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
        },
    ] {
        let device = Device {
            connection,
            ..valid_password_device()
        };
        assert!(
            matches!(device.validate().unwrap_err(), AppError::Validation(_)),
            "a control character must fail validation"
        );
    }
}

#[test]
fn rejects_empty_host() {
    let device = Device {
        connection: Connection::Ssh {
            host: String::new(),
            port: 22,
            username: "admin".to_string(),
            auth: Auth::Password,
            forwards: Vec::new(),
            tunnel_auto_start: false,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
            proxy_jump: None,
        },
        ..valid_password_device()
    };
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

#[test]
fn rejects_empty_username() {
    let device = Device {
        connection: Connection::Ssh {
            host: "192.168.1.10".to_string(),
            port: 22,
            username: String::new(),
            auth: Auth::Password,
            forwards: Vec::new(),
            tunnel_auto_start: false,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
            proxy_jump: None,
        },
        ..valid_password_device()
    };
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

#[test]
fn rejects_zero_port() {
    let device = Device {
        connection: Connection::Ssh {
            host: "192.168.1.10".to_string(),
            port: 0,
            username: "admin".to_string(),
            auth: Auth::Password,
            forwards: Vec::new(),
            tunnel_auto_start: false,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
            proxy_jump: None,
        },
        ..valid_password_device()
    };
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

#[test]
fn accepts_max_port() {
    let device = Device {
        connection: Connection::Ssh {
            host: "192.168.1.10".to_string(),
            port: 65535,
            username: "admin".to_string(),
            auth: Auth::Password,
            forwards: Vec::new(),
            tunnel_auto_start: false,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
            proxy_jump: None,
        },
        ..valid_password_device()
    };
    assert!(device.validate().is_ok());
}

#[test]
fn rejects_key_auth_with_empty_key_path() {
    let device = Device {
        connection: Connection::Ssh {
            host: "192.168.1.10".to_string(),
            port: 22,
            username: "admin".to_string(),
            auth: Auth::Key {
                key_path: "   ".to_string(),
            },
            forwards: Vec::new(),
            tunnel_auto_start: false,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
            proxy_jump: None,
        },
        ..valid_password_device()
    };
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

#[test]
fn rejects_serial_with_empty_port_name() {
    let device = Device {
        connection: Connection::Serial {
            port_name: "  ".to_string(),
            baud_rate: 9600,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
            flow_control: FlowControl::None,
        },
        ..valid_serial_device()
    };
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

#[test]
fn rejects_serial_with_zero_baud_rate() {
    let device = Device {
        connection: Connection::Serial {
            port_name: "COM3".to_string(),
            baud_rate: 0,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
            flow_control: FlowControl::None,
        },
        ..valid_serial_device()
    };
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}
