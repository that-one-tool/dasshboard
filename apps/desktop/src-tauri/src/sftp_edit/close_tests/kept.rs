//! Copies that could not be kept at quit, and what dismissing the notice may
//! delete.

use std::time::Duration;

use super::*;

fn block_recovery(base: &Path) {
    std::fs::write(base.join("recovered"), b"a file, not a folder").unwrap();
}

/// A launch a day later: every copy counts as old.
fn sweep_as_stale(base: &Path) {
    std::thread::sleep(Duration::from_millis(20));
    sweep_stale_copies(&base.join("cache"), Duration::from_millis(1));
}

/// Quit with a recovery folder that can't be written.
async fn quit_leaving_one_copy(base: &Path) -> PathBuf {
    block_recovery(base);
    let manager = manager_in(base);
    let copy = add_edit(&manager, "dev-1", "/etc/app.conf", b"changed");
    manager.close_all().await;
    copy
}

fn told(manager: &EditManager) -> Option<(PathBuf, Vec<String>)> {
    let notice = manager.recovered_notice()?;
    let paths = notice.files.into_iter().map(|f| f.remote_path).collect();
    Some((PathBuf::from(notice.folder), paths))
}

#[tokio::test]
async fn a_copy_left_in_place_is_never_swept() {
    let base = tempfile::tempdir().unwrap();
    let copy = quit_leaving_one_copy(base.path()).await;

    sweep_as_stale(base.path());

    assert_eq!(std::fs::read(copy).unwrap(), b"changed");
}

#[tokio::test]
async fn the_next_launch_moves_a_left_copy_to_the_recovery_folder() {
    let base = tempfile::tempdir().unwrap();
    let copy = quit_leaving_one_copy(base.path()).await;
    std::fs::remove_file(base.path().join("recovered")).unwrap();

    let told = told(&manager_in(base.path()));

    let expected = (base.path().join("recovered"), vec!["/etc/app.conf".into()]);
    assert_eq!(told, Some(expected));
    assert_eq!(
        std::fs::read(kept_copy(base.path(), &copy)).unwrap(),
        b"changed"
    );
    assert!(!edit_dir_of(&copy).exists());
}

#[tokio::test]
async fn a_left_copy_that_still_cannot_move_is_named_where_it_is() {
    let base = tempfile::tempdir().unwrap();
    let copy = quit_leaving_one_copy(base.path()).await;

    let told = told(&manager_in(base.path()));

    let expected = (base.path().join("cache"), vec!["/etc/app.conf".into()]);
    assert_eq!(told, Some(expected));
    assert!(copy.exists());
}

/// Make `folders` of a left copy read-only, so that removing it fails.
#[cfg(unix)]
fn set_mode(folders: &[&Path], mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    for folder in folders {
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
    }
}

/// Two launches around a removal that fails, the user working on the
/// recovered file in between.
#[cfg(unix)]
async fn launch_twice_unable_to_remove(base: &Path, locked: fn(&Path) -> Vec<PathBuf>) {
    let copy = quit_leaving_one_copy(base).await;
    std::fs::remove_file(base.join("recovered")).unwrap();
    let folders = locked(&copy);
    let folders: Vec<&Path> = folders.iter().map(PathBuf::as_path).collect();
    set_mode(&folders, 0o500);
    let first = manager_in(base);
    let recovered = (base.join("recovered"), vec!["/etc/app.conf".into()]);
    assert_eq!(told(&first), Some(recovered));
    first.recovered().unwrap().dismiss().unwrap();
    std::fs::write(kept_copy(base, &copy), b"the user went on").unwrap();

    let second = told(&manager_in(base));
    set_mode(&folders, 0o700);

    assert_eq!(second, None);
    let kept = std::fs::read(kept_copy(base, &copy)).unwrap();
    assert_eq!(kept, b"the user went on");
}

#[cfg(unix)]
#[tokio::test]
async fn a_moved_copy_that_cannot_be_removed_is_not_moved_again() {
    let base = tempfile::tempdir().unwrap();
    launch_twice_unable_to_remove(base.path(), |copy| {
        vec![copy.parent().unwrap().to_path_buf()]
    })
    .await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_recovered_file_is_never_copied_over() {
    let base = tempfile::tempdir().unwrap();
    launch_twice_unable_to_remove(base.path(), |copy| {
        let copy_folder = copy.parent().unwrap().to_path_buf();
        vec![edit_dir_of(copy).to_path_buf(), copy_folder]
    })
    .await;
}

/// A second click on the close button must not find "nothing left to close".
#[tokio::test]
async fn edits_count_as_open_until_their_copies_are_kept() {
    let base = tempfile::tempdir().unwrap();
    let manager = manager_in(base.path());
    add_edit(&manager, "dev-1", "/a", b"changed");
    let closing = manager.close_all();
    tokio::pin!(closing);

    tokio::select! {
        biased;
        () = &mut closing => panic!("the copy runs on the blocking pool"),
        () = std::future::ready(()) => {}
    }

    assert!(manager.has_edits());
    closing.await;
    assert!(!manager.has_edits());
}

#[tokio::test]
async fn dismissing_deletes_only_the_records_the_notice_listed() {
    let base = tempfile::tempdir().unwrap();
    let manager = manager_in(base.path());
    add_edit(&manager, "dev-1", "/a", b"changed");
    manager.close_all().await;
    let folder = base.path().join("recovered");
    std::fs::write(folder.join("mine.json"), b"{\"port\": 80}").unwrap();
    manager.recovered().unwrap().notice().unwrap();
    add_edit(&manager, "dev-1", "/later", b"changed");
    manager.close_all().await;

    manager.recovered().unwrap().dismiss().unwrap();

    assert!(folder.join("mine.json").exists());
    assert_eq!(listed(&manager), [pair("later", "/later")]);
}
