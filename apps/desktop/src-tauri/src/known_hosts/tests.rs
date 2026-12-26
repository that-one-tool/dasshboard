use super::*;
use std::fs;
use tempfile::tempdir;

fn ed25519(fp: &str) -> KnownHost {
    KnownHost {
        key_type: "ssh-ed25519".to_string(),
        fingerprint: fp.to_string(),
    }
}

#[test]
fn verdict_unknown_when_absent() {
    assert_eq!(verdict_for(None, "SHA256:aaa"), Verdict::Unknown);
}

#[test]
fn verdict_known_when_fingerprint_matches() {
    let stored = ed25519("SHA256:aaa");
    assert_eq!(verdict_for(Some(&stored), "SHA256:aaa"), Verdict::Known);
}

#[test]
fn verdict_changed_when_fingerprint_differs() {
    let stored = ed25519("SHA256:aaa");
    assert_eq!(verdict_for(Some(&stored), "SHA256:bbb"), Verdict::Changed);
}

#[test]
fn host_key_formats_host_and_port() {
    assert_eq!(host_key("192.168.1.10", 22), "192.168.1.10:22");
    assert_eq!(host_key("example.com", 2222), "example.com:2222");
}

/// Concurrent trusts (several panes meeting new hosts at once) used to
/// write their snapshots after releasing the lock, so an older one could
/// land last and drop a newer trust from disk.
#[test]
fn concurrent_trusts_all_reach_disk() {
    let dir = tempdir().unwrap();
    let store = std::sync::Arc::new(KnownHostsStore::load(dir.path().to_path_buf()));
    let threads: Vec<_> = (0..8)
        .map(|t| {
            let store = std::sync::Arc::clone(&store);
            std::thread::spawn(move || {
                for i in 0..20 {
                    store
                        .trust(&format!("h{t}-{i}"), 22, ed25519("SHA256:x"))
                        .unwrap();
                }
            })
        })
        .collect();
    threads.into_iter().for_each(|t| t.join().unwrap());

    let reloaded = KnownHostsStore::load(dir.path().to_path_buf());
    assert_eq!(reloaded.list().len(), 8 * 20);
}

#[test]
fn missing_file_is_empty_and_not_created_by_loading() {
    let dir = tempdir().unwrap();
    let store = KnownHostsStore::load(dir.path().to_path_buf());
    assert_eq!(store.verdict("h", 22, "SHA256:x"), Verdict::Unknown);
    assert!(!dir.path().join(KNOWN_HOSTS_FILE).exists());
}

#[test]
fn trust_then_verdict_is_known_and_persists() {
    let dir = tempdir().unwrap();
    let store = KnownHostsStore::load(dir.path().to_path_buf());
    store.trust("h", 22, ed25519("SHA256:abc")).unwrap();
    assert_eq!(store.verdict("h", 22, "SHA256:abc"), Verdict::Known);

    // A different port is a different identity.
    assert_eq!(store.verdict("h", 23, "SHA256:abc"), Verdict::Unknown);

    // Reload from disk into a fresh store proves persistence.
    let reloaded = KnownHostsStore::load(dir.path().to_path_buf());
    assert_eq!(reloaded.verdict("h", 22, "SHA256:abc"), Verdict::Known);
}

#[test]
fn trust_overwrites_on_accepted_change() {
    let dir = tempdir().unwrap();
    let store = KnownHostsStore::load(dir.path().to_path_buf());
    store.trust("h", 22, ed25519("SHA256:old")).unwrap();
    assert_eq!(store.verdict("h", 22, "SHA256:new"), Verdict::Changed);

    store.trust("h", 22, ed25519("SHA256:new")).unwrap();
    assert_eq!(store.verdict("h", 22, "SHA256:new"), Verdict::Known);

    let reloaded = KnownHostsStore::load(dir.path().to_path_buf());
    assert_eq!(reloaded.get("h", 22), Some(ed25519("SHA256:new")));
}

#[test]
fn list_returns_all_hosts_sorted_by_id() {
    let dir = tempdir().unwrap();
    let store = KnownHostsStore::load(dir.path().to_path_buf());
    store
        .trust("zeta.example", 22, ed25519("SHA256:z"))
        .unwrap();
    store
        .trust("alpha.example", 22, ed25519("SHA256:a"))
        .unwrap();
    store
        .trust("alpha.example", 2222, ed25519("SHA256:b"))
        .unwrap();

    let ids: Vec<String> = store.list().into_iter().map(|e| e.id).collect();
    assert_eq!(
        ids,
        vec![
            "alpha.example:22".to_string(),
            "alpha.example:2222".to_string(),
            "zeta.example:22".to_string(),
        ]
    );
}

#[test]
fn list_is_empty_for_a_fresh_store() {
    let dir = tempdir().unwrap();
    let store = KnownHostsStore::load(dir.path().to_path_buf());
    assert!(store.list().is_empty());
}

#[test]
fn forget_removes_entry_and_persists() {
    let dir = tempdir().unwrap();
    let store = KnownHostsStore::load(dir.path().to_path_buf());
    store.trust("h", 22, ed25519("SHA256:abc")).unwrap();

    assert!(store.forget("h:22").unwrap(), "an existing host is removed");
    assert_eq!(store.verdict("h", 22, "SHA256:abc"), Verdict::Unknown);

    // The removal is durable: a fresh store no longer knows the host.
    let reloaded = KnownHostsStore::load(dir.path().to_path_buf());
    assert!(reloaded.get("h", 22).is_none());
}

#[test]
fn forget_unknown_id_is_ok_false_and_leaves_others() {
    let dir = tempdir().unwrap();
    let store = KnownHostsStore::load(dir.path().to_path_buf());
    store.trust("h", 22, ed25519("SHA256:abc")).unwrap();

    assert!(
        !store.forget("nope:22").unwrap(),
        "a missing id removes nothing"
    );
    assert_eq!(store.verdict("h", 22, "SHA256:abc"), Verdict::Known);
}

#[test]
fn atomic_write_leaves_no_temp_files() {
    let dir = tempdir().unwrap();
    let store = KnownHostsStore::load(dir.path().to_path_buf());
    store.trust("h", 22, ed25519("SHA256:abc")).unwrap();

    let entries: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec![KNOWN_HOSTS_FILE.to_string()]);
}

#[test]
fn corrupt_file_is_backed_up_and_store_starts_empty() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join(KNOWN_HOSTS_FILE), "{ not json ").unwrap();

    let store = KnownHostsStore::load(dir.path().to_path_buf());
    assert!(store.list().is_empty());

    let backups: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("known_hosts.json.corrupt-"))
        .collect();
    assert_eq!(backups.len(), 1);

    // Still usable afterwards.
    store.trust("h", 22, ed25519("SHA256:abc")).unwrap();
    assert!(dir.path().join(KNOWN_HOSTS_FILE).exists());
}

// -- reset after a damaged file ---------------------------------------

fn load_reset_store(dir: &Path) -> KnownHostsStore {
    fs::write(dir.join(KNOWN_HOSTS_FILE), "{ not json ").unwrap();
    KnownHostsStore::load(dir.to_path_buf())
}

/// A host the damaged file may have held can't be told apart from a new
/// one, so it is not a plain first contact; the mark survives a restart.
#[test]
fn a_damaged_file_leaves_unknown_hosts_unverifiable_across_restarts() {
    let dir = tempdir().unwrap();
    let store = load_reset_store(dir.path());

    assert!(store.reset_at().is_some());
    assert_eq!(store.verdict("h", 22, "SHA256:x"), Verdict::Unverifiable);
    let restarted = KnownHostsStore::load(dir.path().to_path_buf());
    assert_eq!(restarted.reset_at(), store.reset_at());
    assert_eq!(
        restarted.verdict("h", 22, "SHA256:x"),
        Verdict::Unverifiable
    );
}

#[test]
fn a_host_trusted_after_the_reset_is_checked_as_usual() {
    let dir = tempdir().unwrap();
    let store = load_reset_store(dir.path());
    store.trust("h", 22, ed25519("SHA256:abc")).unwrap();

    assert_eq!(store.verdict("h", 22, "SHA256:abc"), Verdict::Known);
    assert_eq!(store.verdict("h", 22, "SHA256:bbb"), Verdict::Changed);
    assert!(KnownHostsStore::load(dir.path().to_path_buf())
        .reset_at()
        .is_some());
}

#[test]
fn dismissing_the_reset_makes_unknown_hosts_first_contacts_again() {
    let dir = tempdir().unwrap();
    let store = load_reset_store(dir.path());
    store.trust("h", 22, ed25519("SHA256:abc")).unwrap();

    store.dismiss_reset().unwrap();

    assert_eq!(store.reset_at(), None);
    assert_eq!(store.verdict("other", 22, "SHA256:x"), Verdict::Unknown);
    let restarted = KnownHostsStore::load(dir.path().to_path_buf());
    assert_eq!(restarted.reset_at(), None);
    assert_eq!(restarted.verdict("h", 22, "SHA256:abc"), Verdict::Known);
}

#[test]
fn reload_picks_up_a_reset_dismissed_by_another_instance() {
    let dir = tempdir().unwrap();
    let store = load_reset_store(dir.path());
    KnownHostsStore::load(dir.path().to_path_buf())
        .dismiss_reset()
        .unwrap();

    store.reload();

    assert_eq!(store.reset_at(), None);
}

#[test]
fn a_failed_dismiss_keeps_the_reset() {
    let dir = tempdir().unwrap();
    let store = load_reset_store(dir.path());
    // The store's dir turned into a file: every write now fails.
    fs::remove_dir_all(dir.path()).unwrap();
    fs::write(dir.path(), "").unwrap();

    assert!(store.dismiss_reset().is_err());

    assert!(store.reset_at().is_some());
    assert_eq!(store.verdict("h", 22, "SHA256:x"), Verdict::Unverifiable);
    fs::remove_file(dir.path()).unwrap();
}

// -- unreadable file ----------------------------------------------------

/// A file that can't be read (e.g. locked by an antivirus) may hold every
/// trusted key: unknown hosts can't be told apart from changed ones, and
/// nothing may overwrite it.
fn load_unreadable_store(dir: &Path) -> KnownHostsStore {
    fs::create_dir(dir.join(KNOWN_HOSTS_FILE)).unwrap();
    KnownHostsStore::load(dir.to_path_buf())
}

#[test]
fn an_unreadable_file_leaves_unknown_hosts_unverifiable() {
    let dir = tempdir().unwrap();
    let store = load_unreadable_store(dir.path());

    assert_eq!(store.verdict("h", 22, "SHA256:x"), Verdict::Unverifiable);
}

#[test]
fn an_unreadable_file_is_never_overwritten() {
    let dir = tempdir().unwrap();
    let store = load_unreadable_store(dir.path());

    assert!(store.trust("h", 22, ed25519("SHA256:abc")).is_err());
    assert!(store.forget("h:22").is_err());

    assert!(dir.path().join(KNOWN_HOSTS_FILE).is_dir());
}

#[test]
fn a_file_readable_again_is_loaded_before_trusting() {
    let dir = tempdir().unwrap();
    let store = load_unreadable_store(dir.path());
    fs::remove_dir(dir.path().join(KNOWN_HOSTS_FILE)).unwrap();
    KnownHostsStore::load(dir.path().to_path_buf())
        .trust("old", 22, ed25519("SHA256:old"))
        .unwrap();

    store.trust("h", 22, ed25519("SHA256:abc")).unwrap();

    let reloaded = KnownHostsStore::load(dir.path().to_path_buf());
    assert_eq!(reloaded.verdict("old", 22, "SHA256:old"), Verdict::Known);
    assert_eq!(reloaded.verdict("h", 22, "SHA256:abc"), Verdict::Known);
    assert_eq!(store.verdict("other", 22, "SHA256:x"), Verdict::Unknown);
}

// -- reload: multi-instance sync ---------------------------------------

#[test]
fn reload_picks_up_trust_and_forget_from_another_instance() {
    let dir = tempdir().unwrap();
    let store = KnownHostsStore::load(dir.path().to_path_buf());
    store.trust("h", 22, ed25519("SHA256:abc")).unwrap();
    assert_eq!(store.verdict("h", 22, "SHA256:abc"), Verdict::Known);

    // A second instance trusts a new host and forgets the first.
    let other = KnownHostsStore::load(dir.path().to_path_buf());
    other.trust("h2", 22, ed25519("SHA256:def")).unwrap();
    other.forget("h:22").unwrap();

    // Stale until reloaded: still knows the now-forgotten host, unaware of h2.
    assert_eq!(store.verdict("h", 22, "SHA256:abc"), Verdict::Known);
    assert_eq!(store.verdict("h2", 22, "SHA256:def"), Verdict::Unknown);

    store.reload();

    assert_eq!(store.verdict("h", 22, "SHA256:abc"), Verdict::Unknown);
    assert_eq!(store.verdict("h2", 22, "SHA256:def"), Verdict::Known);
}

#[test]
fn reload_recovers_to_empty_when_the_file_disappears() {
    let dir = tempdir().unwrap();
    let store = KnownHostsStore::load(dir.path().to_path_buf());
    store.trust("h", 22, ed25519("SHA256:abc")).unwrap();

    fs::remove_file(dir.path().join(KNOWN_HOSTS_FILE)).unwrap();
    store.reload();

    assert_eq!(store.verdict("h", 22, "SHA256:abc"), Verdict::Unknown);
}
