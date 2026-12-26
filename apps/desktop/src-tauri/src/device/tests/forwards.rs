use super::*;

fn sample_forward(name: &str, local_port: u16) -> Forward {
    Forward {
        id: format!("fwd-{name}"),
        name: name.to_string(),
        kind: ForwardKind::Local,
        local_addr: "127.0.0.1".to_string(),
        local_port,
        remote_host: "127.0.0.1".to_string(),
        remote_port: 5432,
    }
}

/// Build an SSH device carrying the given forwards.
fn device_with_forwards(forwards: Vec<Forward>) -> Device {
    Device {
        connection: Connection::Ssh {
            host: "192.168.1.10".to_string(),
            port: 22,
            username: "admin".to_string(),
            auth: Auth::Password,
            forwards,
            tunnel_auto_start: false,
            forward_agent: false,
            x11_forwarding: X11Mode::Off,
            proxy_jump: None,
        },
        ..valid_password_device()
    }
}

#[test]
fn ssh_device_without_forwards_serializes_as_empty_array() {
    // Like `auto_reconnect`, `forwards` is always emitted (empty as `[]`) so
    // the frontend can rely on the field existing on every SSH device.
    let value = serde_json::to_value(valid_password_device()).expect("serialize");
    assert_eq!(value["forwards"], serde_json::json!([]));
}

#[test]
fn legacy_ssh_record_loads_with_empty_forwards() {
    // A devices.json written before forwarding existed has no `forwards`
    // key; it must load as an SSH device with an empty forward list.
    let legacy = r#"{ "id": "x", "name": "NAS", "host": "h", "port": 22, "username": "u", "auth": { "method": "password" } }"#;
    let parsed: Device = serde_json::from_str(legacy).unwrap();
    match parsed.connection {
        Connection::Ssh { forwards, .. } => assert!(forwards.is_empty()),
        other => panic!("expected SSH connection, got {other:?}"),
    }
}

#[test]
fn forwards_round_trip_through_json_with_camel_case() {
    let device = device_with_forwards(vec![sample_forward("Postgres", 5432)]);
    let value = serde_json::to_value(&device).expect("serialize");
    assert_eq!(
        value["forwards"],
        serde_json::json!([{
            "id": "fwd-Postgres",
            "name": "Postgres",
            "kind": "local",
            "localAddr": "127.0.0.1",
            "localPort": 5432,
            "remoteHost": "127.0.0.1",
            "remotePort": 5432,
        }])
    );
    let back: Device = serde_json::from_value(value).expect("deserialize");
    assert_eq!(device, back);
}

fn sample_dynamic_forward(name: &str, local_port: u16) -> Forward {
    Forward {
        kind: ForwardKind::Dynamic,
        remote_host: String::new(),
        remote_port: 0,
        ..sample_forward(name, local_port)
    }
}

#[test]
fn legacy_forward_without_kind_loads_as_local() {
    let legacy = r#"{ "id": "f1", "name": "db", "localPort": 5432, "remoteHost": "10.0.0.5", "remotePort": 5432 }"#;
    let parsed: Forward = serde_json::from_str(legacy).unwrap();
    assert_eq!(parsed.kind, ForwardKind::Local);
}

#[test]
fn dynamic_forward_loads_without_a_destination() {
    let minimal = r#"{ "id": "fwd-Proxy", "name": "Proxy", "kind": "dynamic", "localPort": 1080 }"#;
    let parsed: Forward = serde_json::from_str(minimal).unwrap();
    assert_eq!(parsed, sample_dynamic_forward("Proxy", 1080));
    let value = serde_json::to_value(&parsed).unwrap();
    assert_eq!(value["kind"], "dynamic");
}

#[test]
fn unknown_forward_kind_loads_as_unsupported_and_fails_validation() {
    let future = r#"{ "id": "f1", "name": "Udp", "kind": "udp", "localPort": 8080, "remoteHost": "h", "remotePort": 80 }"#;
    let parsed: Forward = serde_json::from_str(future).unwrap();
    assert_eq!(parsed.kind, ForwardKind::Unsupported);
    let device = device_with_forwards(vec![parsed]);
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

/// `ssh -R`: the server listens on `remote_host:remote_port`; connections go
/// to `local_addr:local_port`, dialed from this machine.
fn sample_remote_forward(name: &str, remote_port: u16) -> Forward {
    Forward {
        kind: ForwardKind::Remote,
        local_addr: "127.0.0.1".to_string(),
        local_port: 3000,
        remote_host: "localhost".to_string(),
        remote_port,
        ..sample_forward(name, 3000)
    }
}

#[test]
fn remote_forward_round_trips_as_remote() {
    let forward = sample_remote_forward("Dev server", 8080);
    let value = serde_json::to_value(&forward).unwrap();
    assert_eq!(value["kind"], "remote");
    let back: Forward = serde_json::from_value(value).unwrap();
    assert_eq!(back, forward);
}

#[test]
fn accepts_remote_forward_to_any_local_target() {
    let mut forward = sample_remote_forward("Printer", 8631);
    forward.local_addr = "printer.lan".to_string();
    forward.remote_host = "0.0.0.0".to_string();
    let device = device_with_forwards(vec![forward]);
    assert!(device.validate().is_ok());
}

#[test]
fn remote_forward_local_target_never_collides_with_a_local_bind() {
    // The -R target 127.0.0.1:3000 is dialed, not bound.
    let device = device_with_forwards(vec![
        sample_forward("Web", 3000),
        sample_remote_forward("Dev server", 8080),
    ]);
    assert!(device.validate().is_ok());
}

#[test]
fn rejects_remote_forward_without_a_bind_address_or_ports() {
    let cases: [fn(&mut Forward); 4] = [
        |f| f.remote_host = " ".to_string(),
        |f| f.remote_port = 0,
        |f| f.local_port = 0,
        |f| f.local_addr = String::new(),
    ];
    for break_it in cases {
        let mut forward = sample_remote_forward("Dev server", 8080);
        break_it(&mut forward);
        let device = device_with_forwards(vec![forward]);
        assert!(matches!(
            device.validate().unwrap_err(),
            AppError::Validation(_)
        ));
    }
}

#[test]
fn rejects_two_remote_forwards_on_the_same_server_port() {
    let mut other = sample_remote_forward("Other", 8080);
    other.remote_host = "0.0.0.0".to_string();
    let device = device_with_forwards(vec![sample_remote_forward("Dev server", 8080), other]);
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

#[test]
fn accepts_dynamic_forward_without_destination() {
    let device = device_with_forwards(vec![
        sample_forward("Postgres", 5432),
        sample_dynamic_forward("Proxy", 1080),
    ]);
    assert!(device.validate().is_ok());
}

#[test]
fn rejects_dynamic_forward_with_zero_local_port() {
    let device = device_with_forwards(vec![sample_dynamic_forward("Proxy", 0)]);
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

#[test]
fn rejects_dynamic_forward_with_non_loopback_local_addr() {
    let mut forward = sample_dynamic_forward("Proxy", 1080);
    forward.local_addr = "0.0.0.0".to_string();
    let device = device_with_forwards(vec![forward]);
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

#[test]
fn rejects_dynamic_forward_sharing_a_bind_pair_with_a_local_one() {
    let device = device_with_forwards(vec![
        sample_forward("Postgres", 1080),
        sample_dynamic_forward("Proxy", 1080),
    ]);
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

#[test]
fn forward_local_addr_defaults_to_loopback_when_absent() {
    // A minimal forward record (no localAddr) fills in 127.0.0.1.
    let minimal = r#"{ "id": "f1", "name": "db", "localPort": 5432, "remoteHost": "10.0.0.5", "remotePort": 5432 }"#;
    let parsed: Forward = serde_json::from_str(minimal).unwrap();
    assert_eq!(parsed.local_addr, "127.0.0.1");
}

#[test]
fn accepts_valid_forwards() {
    let device = device_with_forwards(vec![
        sample_forward("Postgres", 5432),
        sample_forward("Redis", 6379),
    ]);
    assert!(device.validate().is_ok());
}

#[test]
fn rejects_duplicate_forward_bind_pair() {
    let device = device_with_forwards(vec![
        sample_forward("Postgres", 5432),
        sample_forward("Postgres dup", 5432),
    ]);
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

/// A tunnel keys its forwards by id, so two forwards sharing one would
/// replace each other.
#[test]
fn rejects_two_forwards_with_the_same_id() {
    let mut second = sample_forward("Redis", 6379);
    second.id = "fwd-Postgres".to_string();
    let device = device_with_forwards(vec![sample_forward("Postgres", 5432), second]);
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

#[test]
fn rejects_a_forward_without_an_id() {
    let mut forward = sample_forward("Postgres", 5432);
    forward.id = "  ".to_string();
    let device = device_with_forwards(vec![forward]);
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

#[test]
fn rejects_non_loopback_forward_local_addr() {
    let mut forward = sample_forward("Postgres", 5432);
    forward.local_addr = "0.0.0.0".to_string();
    let device = device_with_forwards(vec![forward]);
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

#[test]
fn rejects_malformed_forward_local_addr() {
    let mut forward = sample_forward("Postgres", 5432);
    forward.local_addr = "not-an-ip".to_string();
    let device = device_with_forwards(vec![forward]);
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

#[test]
fn rejects_zero_forward_port() {
    let mut forward = sample_forward("Postgres", 5432);
    forward.remote_port = 0;
    let device = device_with_forwards(vec![forward]);
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

#[test]
fn rejects_forward_with_empty_remote_host() {
    let mut forward = sample_forward("Postgres", 5432);
    forward.remote_host = "  ".to_string();
    let device = device_with_forwards(vec![forward]);
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}

#[test]
fn rejects_forward_with_empty_name() {
    let mut forward = sample_forward("Postgres", 5432);
    forward.name = String::new();
    let device = device_with_forwards(vec![forward]);
    assert!(matches!(
        device.validate().unwrap_err(),
        AppError::Validation(_)
    ));
}
