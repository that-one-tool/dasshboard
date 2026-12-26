//! A config file that could not be read is never written over: the cell's rule,
//! then each store's saves.

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::{tempdir, TempDir};

use super::*;
use crate::bookmark_store::BookmarkStore;
use crate::command_library::{CommandStore, SavedCommand};
use crate::device::{Auth, Connection, Device, X11Mode};
use crate::profile::{Grid, Pane, Profile, ProfileTab};
use crate::profile_store::ProfileStore;
use crate::settings::{Settings, SettingsStore};
use crate::store::DeviceStore;
use crate::workspace::WorkspaceState;
use crate::workspace_store::WorkspaceStore;

const FILE: &str = "sample.json";

fn assert_refused<T>(result: Result<T, AppError>, file_name: &str) {
    match result {
        Err(AppError::Io(message)) => assert_eq!(
            message,
            format!("{file_name} can't be read, so the change was not saved")
        ),
        Err(other) => panic!("expected an Io error, got {other:?}"),
        Ok(_) => panic!("{file_name} was saved over"),
    }
}

#[test]
fn a_cell_never_read_refuses_the_write_and_frees_the_turn() {
    let cell = StoreCell::from_read(None, 1);

    let refused = cell.begin_loaded_write(FILE, || None);

    assert_refused(refused, FILE);
    assert_eq!(cell.get(), 1);
    drop(cell.begin_write());
}

#[test]
fn a_write_starts_from_the_value_read_late_and_reads_only_once() {
    let cell = StoreCell::from_read(None, 1);

    let turn = cell.begin_loaded_write(FILE, || Some(5)).unwrap();
    assert_eq!(turn.current(), 5);
    drop(turn);

    let turn = cell
        .begin_loaded_write(FILE, || panic!("already read"))
        .unwrap();
    assert_eq!(turn.current(), 5);
}

#[test]
fn a_committed_value_counts_as_read() {
    let cell = StoreCell::from_read(None, 1);
    cell.begin_write().commit(3);

    let turn = cell
        .begin_loaded_write(FILE, || panic!("already read"))
        .unwrap();

    assert_eq!(turn.current(), 3);
}

#[test]
fn a_cell_built_from_a_value_never_rereads() {
    for cell in [StoreCell::new(2), StoreCell::from_read(Some(2), 1)] {
        let turn = cell
            .begin_loaded_write(FILE, || panic!("already read"))
            .unwrap();
        assert_eq!(turn.current(), 2);
    }
}

/// A config dir whose `file_name` can't be read: a directory sits in its place.
fn dir_with_unreadable(file_name: &str) -> TempDir {
    let dir = tempdir().unwrap();
    fs::create_dir(dir.path().join(file_name)).unwrap();
    dir
}

fn make_readable(dir: &Path, file_name: &str, content: &[u8]) {
    fs::remove_dir(dir.join(file_name)).unwrap();
    fs::write(dir.join(file_name), content).unwrap();
}

/// The bytes of `file_name` as `save` writes it in a fresh config dir.
fn saved_file(file_name: &str, save: impl FnOnce(PathBuf)) -> Vec<u8> {
    let dir = tempdir().unwrap();
    save(dir.path().to_path_buf());
    fs::read(dir.path().join(file_name)).unwrap()
}

fn assert_untouched(dir: &Path, file_name: &str) {
    assert!(dir.join(file_name).is_dir(), "{file_name} was replaced");
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1, "files were added");
}

fn device(name: &str) -> Device {
    Device {
        id: String::new(),
        name: name.to_string(),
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

fn device_names(store: &DeviceStore) -> Vec<String> {
    store.list().into_iter().map(|device| device.name).collect()
}

fn profile(name: &str) -> Profile {
    Profile {
        id: String::new(),
        name: name.to_string(),
        tabs: vec![ProfileTab {
            name: "Tab".to_string(),
            grid: Grid {
                rows: 1,
                cols: 1,
                row_sizes: vec![1.0],
                col_sizes: vec![1.0],
            },
            panes: vec![Pane { device_id: None }],
        }],
    }
}

fn command(name: &str) -> SavedCommand {
    SavedCommand {
        id: String::new(),
        name: name.to_string(),
        text: "uptime".to_string(),
        run: true,
    }
}

#[test]
fn devices_are_not_saved_over_an_unreadable_file() {
    let file = "devices.json";
    let dir = dir_with_unreadable(file);
    let store = DeviceStore::load(dir.path().to_path_buf());

    assert_refused(store.upsert(device("NAS")), file);
    assert_refused(store.delete("any"), file);
    assert_refused(store.clear_proxy_jump("any"), file);
    assert!(store.list().is_empty());
    assert_untouched(dir.path(), file);
}

#[test]
fn a_device_saved_after_the_file_is_readable_again_joins_the_old_ones() {
    let file = "devices.json";
    let old = saved_file(file, |dir| {
        DeviceStore::load(dir).upsert(device("Old")).unwrap();
    });
    let dir = dir_with_unreadable(file);
    let store = DeviceStore::load(dir.path().to_path_buf());
    make_readable(dir.path(), file, &old);

    store.upsert(device("New")).unwrap();

    let reloaded = DeviceStore::load(dir.path().to_path_buf());
    assert_eq!(device_names(&reloaded), ["Old", "New"]);
}

/// `devices.json` with two devices and one Latin-1 byte in a name.
fn latin1_devices_file() -> Vec<u8> {
    let mut bytes = saved_file("devices.json", |dir| {
        let store = DeviceStore::load(dir);
        store.upsert(device("Attic")).unwrap();
        store.upsert(device("Cellar")).unwrap();
    });
    let at = bytes.windows(5).position(|part| part == b"Attic").unwrap();
    bytes[at] = 0xE9;
    bytes
}

fn corrupt_backups(dir: &Path) -> Vec<Vec<u8>> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().contains(".corrupt-"))
        .map(|path| fs::read(path).unwrap())
        .collect()
}

#[test]
fn a_devices_file_that_is_not_utf8_is_backed_up_at_load() {
    let original = latin1_devices_file();
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("devices.json"), &original).unwrap();

    let store = DeviceStore::load(dir.path().to_path_buf());

    assert_eq!(corrupt_backups(dir.path()), [original]);
    store.upsert(device("NAS")).unwrap();
    assert_eq!(device_names(&store), ["NAS"]);
}

#[test]
fn a_devices_file_that_is_not_utf8_is_backed_up_at_reload() {
    let original = latin1_devices_file();
    let dir = tempdir().unwrap();
    let store = DeviceStore::load(dir.path().to_path_buf());
    store.upsert(device("NAS")).unwrap();
    fs::write(dir.path().join("devices.json"), &original).unwrap();

    store.reload();

    assert_eq!(corrupt_backups(dir.path()), [original]);
    assert!(store.list().is_empty());
}

#[test]
fn profiles_are_not_saved_over_an_unreadable_file() {
    let file = "profiles.json";
    let dir = dir_with_unreadable(file);
    let store = ProfileStore::load(dir.path().to_path_buf());

    assert_refused(store.upsert(profile("Lab")), file);
    assert_refused(store.delete("any"), file);
    assert_refused(store.set_default(None), file);
    assert_refused(store.clear_device("any"), file);
    assert!(store.list().profiles.is_empty());
    assert_untouched(dir.path(), file);
}

#[test]
fn a_profile_saved_after_the_file_is_readable_again_joins_the_old_ones() {
    let file = "profiles.json";
    let old = saved_file(file, |dir| {
        ProfileStore::load(dir).upsert(profile("Old")).unwrap();
    });
    let dir = dir_with_unreadable(file);
    let store = ProfileStore::load(dir.path().to_path_buf());
    make_readable(dir.path(), file, &old);

    store.upsert(profile("New")).unwrap();

    let names: Vec<String> = ProfileStore::load(dir.path().to_path_buf())
        .list()
        .profiles
        .into_iter()
        .map(|saved| saved.name)
        .collect();
    assert_eq!(names, ["Old", "New"]);
}

#[test]
fn bookmarks_are_not_saved_over_an_unreadable_file() {
    let file = "sftp_bookmarks.json";
    let dir = dir_with_unreadable(file);
    let store = BookmarkStore::load(dir.path().to_path_buf());

    assert_refused(store.add("dev-1", "/etc"), file);
    assert_refused(store.remove("dev-1", "/etc"), file);
    assert!(store.list("dev-1").is_empty());
    assert_untouched(dir.path(), file);
}

#[test]
fn a_bookmark_saved_after_the_file_is_readable_again_joins_the_old_ones() {
    let file = "sftp_bookmarks.json";
    let old = saved_file(file, |dir| {
        BookmarkStore::load(dir).add("dev-1", "/etc").unwrap();
    });
    let dir = dir_with_unreadable(file);
    let store = BookmarkStore::load(dir.path().to_path_buf());
    make_readable(dir.path(), file, &old);

    store.add("dev-1", "/var").unwrap();

    let reloaded = BookmarkStore::load(dir.path().to_path_buf());
    assert_eq!(reloaded.list("dev-1"), ["/etc", "/var"]);
}

#[test]
fn commands_are_not_saved_over_an_unreadable_file() {
    let file = "commands.json";
    let dir = dir_with_unreadable(file);
    let store = CommandStore::load(dir.path().to_path_buf());

    assert_refused(store.upsert(command("A")), file);
    assert_refused(store.add_all(vec![command("A")]), file);
    assert_refused(store.delete("any"), file);
    assert!(store.list().is_empty());
    assert_untouched(dir.path(), file);
}

#[test]
fn a_command_saved_after_the_file_is_readable_again_joins_the_old_ones() {
    let file = "commands.json";
    let old = saved_file(file, |dir| {
        CommandStore::load(dir).upsert(command("Old")).unwrap();
    });
    let dir = dir_with_unreadable(file);
    let store = CommandStore::load(dir.path().to_path_buf());
    make_readable(dir.path(), file, &old);

    store.upsert(command("New")).unwrap();

    let names: Vec<String> = CommandStore::load(dir.path().to_path_buf())
        .list()
        .into_iter()
        .map(|saved| saved.name)
        .collect();
    assert_eq!(names, ["Old", "New"]);
}

#[test]
fn settings_are_not_saved_over_an_unreadable_file() {
    let file = "settings.json";
    let dir = dir_with_unreadable(file);
    let store = SettingsStore::load(dir.path().to_path_buf());

    assert_refused(store.save(Settings::default()), file);
    assert_eq!(store.get(), Settings::default());
    assert_untouched(dir.path(), file);
}

#[test]
fn the_workspace_is_not_saved_over_an_unreadable_file() {
    let file = "workspace_state.json";
    let dir = dir_with_unreadable(file);
    let store = WorkspaceStore::load(dir.path().to_path_buf());

    assert_refused(store.save(WorkspaceState::empty()), file);
    assert_eq!(store.get(), WorkspaceState::empty());
    assert_untouched(dir.path(), file);
}
