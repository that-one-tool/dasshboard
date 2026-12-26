use super::*;
use notify::event::{AccessKind, CreateKind, ModifyKind};

fn event(kind: EventKind, path: &str) -> Event {
    Event {
        kind,
        paths: vec![PathBuf::from(path)],
        attrs: Default::default(),
    }
}

#[test]
fn windows_portable_names_are_the_ones_windows_can_store() {
    for name in ["report.pdf", ".bashrc", "a b", "console.log", "résumé"] {
        assert!(
            is_windows_portable_name(name),
            "{name:?} should be portable"
        );
    }
    for name in [
        "a:b", "x?", "aux", "NUL.txt", "com1", "name.", "trail ", "a\\b", "",
    ] {
        assert!(!is_windows_portable_name(name), "{name:?} must not be");
    }
}

#[test]
fn remote_base_name_is_the_last_component() {
    assert_eq!(remote_base_name("/etc/nginx/nginx.conf"), "nginx.conf");
    assert_eq!(remote_base_name("relative.txt"), "relative.txt");
}

#[test]
fn ordinary_names_are_kept() {
    for name in ["nginx.conf", ".bashrc", "Makefile", "résumé.md", "a b.txt"] {
        assert_eq!(local_edit_name(name), name);
    }
}

#[test]
fn characters_windows_forbids_become_underscores() {
    assert_eq!(local_edit_name("a:b?c*.log"), "a_b_c_.log");
    assert_eq!(local_edit_name("x\\y|z\"<>"), "x_y_z___");
    assert_eq!(local_edit_name("tab\there"), "tab_here");
}

/// The copy's path can land inside a user's `sh -c "… {file}"` editor
/// command, so a remote name must not be able to carry shell syntax.
#[test]
fn shell_metacharacters_become_underscores() {
    assert_eq!(local_edit_name("x$(id).conf"), "x__id_.conf");
    assert_eq!(local_edit_name("a;b&c|d`e`"), "a_b_c_d_e_");
    assert_eq!(local_edit_name("it's {x} 5%^!.txt"), "it_s _x_ 5___.txt");
}

#[test]
fn shell_metacharacters_are_still_windows_portable() {
    assert!(is_windows_portable_name("a$b;c'd"));
}

#[test]
fn trailing_dots_and_spaces_are_trimmed() {
    assert_eq!(local_edit_name("notes. "), "notes");
}

#[test]
fn unusable_names_fall_back() {
    for name in ["", ".", "..", " "] {
        assert_eq!(local_edit_name(name), FALLBACK_NAME);
    }
}

#[test]
fn reserved_device_names_are_prefixed() {
    assert_eq!(local_edit_name("con"), "_con");
    assert_eq!(local_edit_name("NUL.txt"), "_NUL.txt");
    assert_eq!(local_edit_name("com1.log"), "_com1.log");
    assert_eq!(local_edit_name("console.log"), "console.log");
    assert_eq!(local_edit_name("COMA"), "COMA");
}

#[test]
fn writes_and_renames_onto_the_file_count_as_changes() {
    let name = std::ffi::OsStr::new("app.conf");
    assert!(touches(
        &event(EventKind::Modify(ModifyKind::Any), "/d/app.conf"),
        name
    ));
    assert!(touches(
        &event(EventKind::Create(CreateKind::File), "/d/app.conf"),
        name
    ));
}

#[test]
fn reads_and_other_files_are_ignored() {
    let name = std::ffi::OsStr::new("app.conf");
    assert!(!touches(
        &event(EventKind::Access(AccessKind::Any), "/d/app.conf"),
        name
    ));
    assert!(!touches(
        &event(EventKind::Modify(ModifyKind::Any), "/d/.app.conf.swp"),
        name
    ));
    assert!(!touches(
        &event(EventKind::Modify(ModifyKind::Any), "/d/app.conf.part"),
        name
    ));
}

#[test]
fn a_burst_of_events_fires_once() {
    let (tx, rx) = mpsc::channel();
    for _ in 0..3 {
        tx.send(event(EventKind::Modify(ModifyKind::Any), "/d/f"))
            .unwrap();
    }
    drop(tx);
    let fired = std::sync::atomic::AtomicUsize::new(0);
    debounce_changes(
        &rx,
        |_| true,
        || {
            fired.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        },
    );
    // The sender closed mid-burst: the watch ended, so nothing fires.
    assert_eq!(fired.into_inner(), 0);
}

#[test]
fn a_quiet_burst_fires_and_irrelevant_ones_do_not() {
    let (tx, rx) = mpsc::channel();
    let fired = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = Arc::clone(&fired);
    let worker = std::thread::spawn(move || {
        debounce_changes(
            &rx,
            |e| touches(e, std::ffi::OsStr::new("f")),
            || {
                counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            },
        )
    });
    tx.send(event(EventKind::Modify(ModifyKind::Any), "/d/f"))
        .unwrap();
    std::thread::sleep(DEBOUNCE * 2);
    tx.send(event(EventKind::Modify(ModifyKind::Any), "/d/other"))
        .unwrap();
    std::thread::sleep(DEBOUNCE * 2);
    drop(tx);
    worker.join().unwrap();
    assert_eq!(fired.load(std::sync::atomic::Ordering::Relaxed), 1);
}
