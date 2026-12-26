use super::*;

#[test]
fn agent_auth_wire_format_round_trips_and_validates() {
    let device = valid_agent_device();
    let value = serde_json::to_value(&device).expect("serialize");
    assert_eq!(
        value["auth"],
        serde_json::json!({ "method": "agent", "fingerprint": "SHA256:abc123" })
    );
    let back: Device = serde_json::from_value(value).expect("deserialize");
    assert_eq!(device, back);
    assert!(device.validate().is_ok());
    assert_eq!(device.secret_method(), "agent");
}

#[test]
fn local_shell_record_loads_with_optional_fields_defaulting() {
    // A minimal local-shell record (no shell/cwd) loads with both as None.
    let minimal = r#"{ "id": "l1", "name": "Shell", "kind": "localShell" }"#;
    let parsed: Device = serde_json::from_str(minimal).unwrap();
    assert_eq!(
        parsed.connection,
        Connection::LocalShell {
            shell: None,
            cwd: None,
        }
    );
}

#[test]
fn local_shell_kind_serializes_to_camel_case_tag() {
    let value = serde_json::to_value(valid_local_shell_device()).unwrap();
    assert_eq!(value["kind"], "localShell");
    assert_eq!(value["shell"], "pwsh.exe");
    assert!(value["cwd"].is_null());
}

#[test]
fn local_shell_round_trips_and_validates_with_only_a_name() {
    let device = valid_local_shell_device();
    let json = serde_json::to_string(&device).unwrap();
    let back: Device = serde_json::from_str(&json).unwrap();
    assert_eq!(device, back);
    assert!(device.validate().is_ok());
    // No secret slot for a local shell, and it never counts as serial.
    assert_eq!(device.secret_method(), "local");
    assert!(!device.has_secret());
    assert!(!device.is_serial());
}

#[test]
fn wire_format_matches_spec_password_example() {
    let device = valid_password_device();
    let value = serde_json::to_value(&device).expect("serialize");
    assert_eq!(
        value,
        serde_json::json!({
            "id": "11111111-1111-4111-8111-111111111111",
            "name": "NAS",
            "kind": "ssh",
            "host": "192.168.1.10",
            "port": 22,
            "username": "admin",
            "auth": { "method": "password" },
            "forwards": [],
            "tunnelAutoStart": false,
            "proxyJump": null,
            "forwardAgent": false,
            "x11Forwarding": "off",
            "autoReconnect": false,
            "tags": [],
            "connectSnippet": null,
        })
    );
}

#[test]
fn wire_format_matches_spec_serial_example() {
    let device = valid_serial_device();
    let value = serde_json::to_value(&device).expect("serialize");
    assert_eq!(
        value,
        serde_json::json!({
            "id": "22222222-2222-4222-8222-222222222222",
            "name": "Arduino",
            "kind": "serial",
            "portName": "COM3",
            "baudRate": 115200,
            "dataBits": 8,
            "parity": "none",
            "stopBits": 1,
            "flowControl": "none",
            "autoReconnect": false,
            "tags": [],
            "connectSnippet": null,
        })
    );
}

#[test]
fn auto_reconnect_round_trips_and_defaults_to_false_when_absent() {
    // Present + true survives a round trip.
    let device = Device {
        auto_reconnect: true,
        ..valid_password_device()
    };
    let json = serde_json::to_string(&device).unwrap();
    assert!(json.contains("\"autoReconnect\":true"));
    let back: Device = serde_json::from_str(&json).unwrap();
    assert!(back.auto_reconnect);

    // A devices.json written before the field existed still loads (→ false).
    let legacy = r#"{ "id": "x", "name": "n", "host": "h", "port": 22, "username": "u", "auth": { "method": "password" } }"#;
    let parsed: Device = serde_json::from_str(legacy).unwrap();
    assert!(!parsed.auto_reconnect);
}

#[test]
fn tags_round_trip_and_default_to_empty_when_absent() {
    // Present tags survive a round trip and are always emitted on the wire.
    let device = Device {
        tags: vec!["prod".to_string(), "web".to_string()],
        ..valid_password_device()
    };
    let value = serde_json::to_value(&device).unwrap();
    assert_eq!(value["tags"], serde_json::json!(["prod", "web"]));
    let back: Device = serde_json::from_value(value).unwrap();
    assert_eq!(back.tags, vec!["prod".to_string(), "web".to_string()]);

    // A devices.json written before tags existed still loads (→ empty).
    let legacy = r#"{ "id": "x", "name": "n", "host": "h", "port": 22, "username": "u", "auth": { "method": "password" } }"#;
    let parsed: Device = serde_json::from_str(legacy).unwrap();
    assert!(parsed.tags.is_empty());
}

#[test]
fn proxy_jump_round_trips_and_defaults_to_none() {
    // Present jump id survives a round trip and is always emitted on the wire.
    let device = Device {
        connection: Connection::Ssh {
            host: "10.0.0.5".to_string(),
            port: 22,
            username: "admin".to_string(),
            auth: Auth::Password,
            forwards: Vec::new(),
            tunnel_auto_start: false,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
            proxy_jump: Some("bastion-id".to_string()),
        },
        ..valid_password_device()
    };
    let value = serde_json::to_value(&device).unwrap();
    assert_eq!(value["proxyJump"], serde_json::json!("bastion-id"));
    let back: Device = serde_json::from_value(value).unwrap();
    assert_eq!(back.proxy_jump_id(), Some("bastion-id"));

    // A legacy record (no proxyJump) loads as a direct connection.
    let legacy = r#"{ "id": "x", "name": "n", "host": "h", "port": 22, "username": "u", "auth": { "method": "password" } }"#;
    let parsed: Device = serde_json::from_str(legacy).unwrap();
    assert_eq!(parsed.proxy_jump_id(), None);
}

#[test]
fn forward_agent_round_trips_and_defaults_to_false() {
    // Present + true survives a round trip and is always emitted on the wire.
    let device = Device {
        connection: Connection::Ssh {
            host: "10.0.0.5".to_string(),
            port: 22,
            username: "admin".to_string(),
            auth: Auth::Password,
            forwards: Vec::new(),
            tunnel_auto_start: false,
            proxy_jump: None,
            forward_agent: true,
            x11_forwarding: X11Mode::Off,
        },
        ..valid_password_device()
    };
    let value = serde_json::to_value(&device).unwrap();
    assert_eq!(value["forwardAgent"], serde_json::json!(true));
    let back: Device = serde_json::from_value(value).unwrap();
    assert!(back.forward_agent_enabled());

    // A legacy record (no forwardAgent) loads with forwarding off.
    let legacy = r#"{ "id": "x", "name": "n", "host": "h", "port": 22, "username": "u", "auth": { "method": "password" } }"#;
    let parsed: Device = serde_json::from_str(legacy).unwrap();
    assert!(!parsed.forward_agent_enabled());
}

#[test]
fn x11_forwarding_round_trips_and_defaults_to_off() {
    for (mode, wire) in [
        (X11Mode::Off, "off"),
        (X11Mode::Untrusted, "untrusted"),
        (X11Mode::Trusted, "trusted"),
    ] {
        let value = serde_json::to_value(with_x11(mode)).unwrap();
        assert_eq!(value["x11Forwarding"], serde_json::json!(wire));
        let back: Device = serde_json::from_value(value).unwrap();
        assert_eq!(back.x11_mode(), mode);
    }

    let legacy = r#"{ "id": "x", "name": "n", "host": "h", "port": 22, "username": "u", "auth": { "method": "password" } }"#;
    let parsed: Device = serde_json::from_str(legacy).unwrap();
    assert_eq!(parsed.x11_mode(), X11Mode::Off);
}

#[test]
fn legacy_record_without_kind_loads_as_ssh() {
    // A pre-serial devices.json record carries no `kind`; it must still load
    // as an SSH device unchanged (kind defaults to "ssh").
    let legacy = r#"{ "id": "x", "name": "NAS", "host": "192.168.1.10", "port": 22, "username": "admin", "auth": { "method": "password" }, "autoReconnect": true }"#;
    let parsed: Device = serde_json::from_str(legacy).unwrap();
    assert_eq!(
        parsed.connection,
        Connection::Ssh {
            host: "192.168.1.10".to_string(),
            port: 22,
            username: "admin".to_string(),
            auth: Auth::Password,
            forwards: Vec::new(),
            tunnel_auto_start: false,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
            proxy_jump: None,
        }
    );
    assert!(parsed.auto_reconnect);
}

#[test]
fn serial_record_loads_with_framing_defaults() {
    // A minimal serial record (only portName + baudRate) fills in 8-N-1.
    let minimal = r#"{ "id": "s1", "name": "Arduino", "kind": "serial", "portName": "/dev/ttyUSB0", "baudRate": 9600 }"#;
    let parsed: Device = serde_json::from_str(minimal).unwrap();
    assert_eq!(
        parsed.connection,
        Connection::Serial {
            port_name: "/dev/ttyUSB0".to_string(),
            baud_rate: 9600,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
            flow_control: FlowControl::None,
        }
    );
}

#[test]
fn wire_format_matches_spec_key_example() {
    let device = valid_key_device();
    let value = serde_json::to_value(&device).expect("serialize");
    assert_eq!(
        value["auth"],
        serde_json::json!({ "method": "key", "keyPath": "C:/Users/x/.ssh/id_ed25519" })
    );
}

#[test]
fn round_trips_through_json() {
    for device in [
        valid_password_device(),
        valid_key_device(),
        valid_serial_device(),
    ] {
        let json = serde_json::to_string(&device).expect("serialize");
        let back: Device = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(device, back);
    }
}

#[test]
fn connect_snippet_round_trips_and_defaults_to_none() {
    // Present snippet survives a round trip and is always emitted on the wire.
    let device = Device {
        connect_snippet: Some("cd /var/log\ntail -f app.log".to_string()),
        ..valid_password_device()
    };
    let value = serde_json::to_value(&device).unwrap();
    assert_eq!(
        value["connectSnippet"],
        serde_json::json!("cd /var/log\ntail -f app.log")
    );
    let back: Device = serde_json::from_value(value).unwrap();
    assert_eq!(back.connect_snippet(), Some("cd /var/log\ntail -f app.log"));

    // A legacy record (no connectSnippet) loads with no snippet.
    let legacy = r#"{ "id": "x", "name": "n", "host": "h", "port": 22, "username": "u", "auth": { "method": "password" } }"#;
    let parsed: Device = serde_json::from_str(legacy).unwrap();
    assert_eq!(parsed.connect_snippet(), None);
}
