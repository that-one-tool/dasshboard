//! What closing the app does with open edits, and the folder that keeps the
//! copies that were never uploaded.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::edit_dir::EditDir;
use super::*;
use crate::sftp::{RemoteStamp, ServerId};

const SYNCED: &[u8] = b"synced";

/// An edit whose last sync was `SYNCED` and whose copy now holds `content`,
/// without a server.
pub(crate) fn add_edit(
    manager: &EditManager,
    device_id: &str,
    remote_path: &str,
    content: &[u8],
) -> PathBuf {
    let edit_id = uuid::Uuid::new_v4().to_string();
    let dir = EditDir::create(manager.base_dir.join(&edit_id)).unwrap();
    let name = remote_base_name(remote_path).to_string();
    let local_path = dir.path.join(COPY_DIR).join(local_edit_name(&name));
    std::fs::write(&local_path, SYNCED).unwrap();
    let digest = digest_blocking(&local_path).unwrap();
    std::fs::write(&local_path, content).unwrap();
    dir.note_origin(&RecoveredFile {
        name: name.clone(),
        remote_path: remote_path.to_string(),
    })
    .unwrap();
    let session = EditSession {
        info: EditInfo {
            edit_id: edit_id.clone(),
            device_id: device_id.to_string(),
            remote_path: remote_path.to_string(),
            name,
        },
        dir,
        local_path: local_path.clone(),
        baseline: Mutex::new(Baseline {
            server: ServerId::default(),
            remote: Some(RemoteStamp {
                size: SYNCED.len() as u64,
                mtime: None,
            }),
            digest: Some(digest),
        }),
        _watcher: notify::recommended_watcher(|_: notify::Result<Event>| {}).unwrap(),
    };
    manager.lock_edits().insert(edit_id, Arc::new(session));
    local_path
}

fn manager_in(base: &Path) -> EditManager {
    EditManager::new(base.join("cache")).keeping_unsynced_in(base.join("recovered"))
}

fn edit_dir_of(copy: &Path) -> &Path {
    copy.parent().unwrap().parent().unwrap()
}

fn kept_copy(base: &Path, local_path: &Path) -> PathBuf {
    let edit_id = edit_dir_of(local_path).file_name().unwrap();
    base.join("recovered")
        .join(edit_id)
        .join(local_path.file_name().unwrap())
}

fn listed(manager: &EditManager) -> Vec<(String, String)> {
    let notice = manager.recovered().unwrap().notice();
    let files = notice.map(|n| n.files).unwrap_or_default();
    files.into_iter().map(|f| (f.name, f.remote_path)).collect()
}

fn pair(name: &str, remote_path: &str) -> (String, String) {
    (name.to_string(), remote_path.to_string())
}

#[tokio::test]
async fn closing_keeps_a_changed_copy_and_deletes_its_cache_folder() {
    let base = tempfile::tempdir().unwrap();
    let manager = manager_in(base.path());
    let copy = add_edit(&manager, "dev-1", "/etc/app.conf", b"changed");

    manager.close_all().await;

    let kept = kept_copy(base.path(), &copy);
    assert_eq!(std::fs::read(kept).unwrap(), b"changed");
    assert!(!edit_dir_of(&copy).exists());
    assert!(!manager.has_edits());
}

#[tokio::test]
async fn closing_only_deletes_an_unchanged_or_vanished_copy() {
    let base = tempfile::tempdir().unwrap();
    let manager = manager_in(base.path());
    let unchanged = add_edit(&manager, "dev-1", "/a", SYNCED);
    let vanished = add_edit(&manager, "dev-1", "/b", b"changed");
    std::fs::remove_file(&vanished).unwrap();

    manager.close_all().await;

    assert!(!edit_dir_of(&unchanged).exists());
    assert!(!edit_dir_of(&vanished).exists());
    assert!(!base.path().join("recovered").exists());
}

#[tokio::test]
async fn an_edit_whose_upload_failed_half_way_is_kept() {
    let base = tempfile::tempdir().unwrap();
    let manager = manager_in(base.path());
    let copy = add_edit(&manager, "dev-1", "/a", SYNCED);
    manager
        .lock_edits()
        .values()
        .for_each(|e| e.forget_remote(ServerId::default()));

    manager.close_all().await;

    assert!(kept_copy(base.path(), &copy).exists());
}

#[tokio::test]
async fn without_a_usable_recovery_folder_the_copy_stays_where_it_is() {
    let base = tempfile::tempdir().unwrap();
    std::fs::write(base.path().join("recovered"), b"a file, not a folder").unwrap();
    let unset = EditManager::new(base.path().join("cache"));
    for manager in [unset, manager_in(base.path())] {
        let copy = add_edit(&manager, "dev-1", "/a", b"changed");

        manager.close_all().await;

        assert_eq!(std::fs::read(&copy).unwrap(), b"changed");
        let lock = std::fs::File::open(edit_dir_of(&copy).join("keep")).unwrap();
        assert!(lock.try_lock().is_ok(), "the lock is released");
    }
}

#[tokio::test]
async fn one_failing_edit_does_not_stop_the_others() {
    let base = tempfile::tempdir().unwrap();
    let manager = manager_in(base.path());
    let unreadable: Vec<PathBuf> = (0..3)
        .map(|_| add_edit(&manager, "dev-1", "/a", b"changed"))
        .collect();
    for copy in &unreadable {
        std::fs::remove_file(copy).unwrap();
        std::fs::create_dir(copy).unwrap();
    }
    let readable = add_edit(&manager, "dev-1", "/b", b"changed");

    manager.close_all().await;

    assert!(kept_copy(base.path(), &readable).exists());
    assert!(unreadable.iter().all(|copy| copy.exists()));
}

#[tokio::test]
async fn two_edits_of_the_same_file_name_are_both_kept_and_listed() {
    let base = tempfile::tempdir().unwrap();
    let manager = manager_in(base.path());
    let second = add_edit(&manager, "dev-2", "/srv/b/app.conf", b"two");
    let first = add_edit(&manager, "dev-1", "/srv/a/app.conf", b"one");

    manager.close_all().await;

    assert_eq!(
        std::fs::read(kept_copy(base.path(), &first)).unwrap(),
        b"one"
    );
    assert_eq!(
        std::fs::read(kept_copy(base.path(), &second)).unwrap(),
        b"two"
    );
    assert_eq!(
        listed(&manager),
        [
            pair("app.conf", "/srv/a/app.conf"),
            pair("app.conf", "/srv/b/app.conf")
        ]
    );
    let folder = manager.recovered().unwrap().notice().unwrap().folder;
    assert_eq!(Path::new(&folder), base.path().join("recovered"));
}

#[tokio::test]
async fn dismissing_forgets_the_notice_and_keeps_the_copies() {
    let base = tempfile::tempdir().unwrap();
    let manager = manager_in(base.path());
    let copy = add_edit(&manager, "dev-1", "/a", b"changed");
    manager.close_all().await;

    manager.recovered().unwrap().notice().unwrap();

    manager.recovered().unwrap().dismiss().unwrap();

    assert_eq!(manager.recovered().unwrap().notice(), None);
    assert!(kept_copy(base.path(), &copy).exists());
}

#[tokio::test]
async fn a_deleted_copy_and_a_damaged_record_are_not_listed() {
    let base = tempfile::tempdir().unwrap();
    let manager = manager_in(base.path());
    let deleted = add_edit(&manager, "dev-1", "/deleted", b"changed");
    add_edit(&manager, "dev-1", "/kept", b"changed");
    manager.close_all().await;
    std::fs::remove_file(kept_copy(base.path(), &deleted)).unwrap();
    std::fs::write(base.path().join("recovered/damaged.json"), b"{").unwrap();

    assert_eq!(listed(&manager), [pair("kept", "/kept")]);
}

#[test]
fn a_missing_recovery_folder_has_nothing_to_tell_or_dismiss() {
    let base = tempfile::tempdir().unwrap();
    let manager = manager_in(base.path());

    assert_eq!(manager.recovered().unwrap().notice(), None);
    manager.recovered().unwrap().dismiss().unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn the_recovery_folders_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let base = tempfile::tempdir().unwrap();
    let manager = manager_in(base.path());
    let copy = add_edit(&manager, "dev-1", "/a", b"changed");

    manager.close_all().await;

    let kept = kept_copy(base.path(), &copy);
    for folder in [
        base.path().join("recovered").as_path(),
        kept.parent().unwrap(),
    ] {
        let mode = std::fs::metadata(folder).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{folder:?}");
    }
}

#[path = "close_tests/kept.rs"]
mod kept;
