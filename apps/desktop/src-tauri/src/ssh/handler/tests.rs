use super::*;
use crate::ssh::prompts::{AuthPromptPayload, HostKeyPromptPayload};

struct SilentPrompter;

impl ConnectPrompter for SilentPrompter {
    fn on_host_key_prompt(&self, _payload: HostKeyPromptPayload) {}
    fn on_auth_prompt(&self, _payload: AuthPromptPayload) {}
}

fn handler() -> SshHandler {
    let dir = tempfile::tempdir().unwrap();
    SshHandler::new(
        Arc::new(SilentPrompter),
        Arc::new(KnownHostsStore::load(dir.path().to_path_buf())),
        Arc::new(ConnectPrompts::default()),
        "host".to_string(),
        22,
        Duration::from_secs(1),
        KeepaliveConfig::disabled(),
    )
}

#[test]
fn the_log_label_names_the_purpose_and_address() {
    assert_eq!(handler().log_label(), "SSH host:22");
    assert_eq!(handler().with_purpose("SFTP").log_label(), "SFTP host:22");
}

#[test]
fn a_jump_host_is_named_as_such_in_the_log() {
    let jump = JumpHop {
        host: "bastion".to_string(),
        port: 2222,
        username: "u".to_string(),
        creds: crate::ssh::params::AuthCredentials::Agent {
            fingerprint: "SHA256:x".to_string(),
        },
    };
    let label = handler()
        .with_purpose("shell")
        .for_jump_host(&jump)
        .log_label();
    assert_eq!(label, "shell jump host bastion:2222");
}

#[test]
fn a_new_handler_never_forwards_the_agent() {
    assert!(!handler().forward_agent);
}

#[test]
fn agent_forwarding_is_on_only_when_asked() {
    assert!(handler().with_agent_forwarding(true).forward_agent);
    assert!(!handler().with_agent_forwarding(false).forward_agent);
}

#[test]
fn no_agent_channel_is_served_with_forwarding_off() {
    assert!(handler().agent_permit().is_none());
}

#[test]
fn agent_channels_are_served_up_to_the_cap() {
    let handler = handler().with_agent_forwarding(true);
    let held: Vec<_> = (0..MAX_AGENT_CHANNELS)
        .filter_map(|_| handler.agent_permit())
        .collect();
    assert_eq!(held.len(), MAX_AGENT_CHANNELS);
    assert!(handler.agent_permit().is_none());
}

const HOST_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";

#[test]
fn a_bare_host_key_is_checked_by_tofu() {
    let key = PublicKey::from_openssh(HOST_KEY).unwrap();
    let offered = PublicKeyOrCertificate::from(key.clone());
    assert_eq!(plain_host_key(&offered), Some(&key));
}

const HOST_CERT: &str = "ssh-ed25519-cert-v01@openssh.com AAAAIHNzaC1lZDI1NTE5LWNlcnQtdjAxQG9wZW5zc2guY29tAAAAICDhrqWGy8coDgHxuqZuv42bUrabG8mL9f+NcFBblxV9AAAAIOxLWoPHpcV5MO+sU2Se8UV1rW9XHTi7dR/YemcPPK8aAAAAAAAAAAAAAAACAAAABHRlc3QAAAAIAAAABGhvc3QAAAAAAAAAAP//////////AAAAAAAAAAAAAAAAAAAAMwAAAAtzc2gtZWQyNTUxOQAAACBTKm8iWhy3N5wFcMp/eI+wacwkgGzqNwMS6mA9hoK6XwAAAFMAAAALc3NoLWVkMjU1MTkAAABAGRp2L2eT+L8l2wfrnEx2yYBabHXTtdnxmneeCuIM7uwdW6yhcUbv8cSHYsP4nph2NYPDQJuP20kAk0AISAWuBA==";

#[test]
fn a_host_certificate_is_never_trusted() {
    let cert = russh::keys::Certificate::from_openssh(HOST_CERT).unwrap();
    assert!(plain_host_key(&PublicKeyOrCertificate::from(cert)).is_none());
}
