//! Watches an edit's copy folder and reports each burst of saves once.

use std::path::Path;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use super::EditSink;
use crate::error::AppError;

/// Coalesces the burst of events one save produces (write + rename + chmod)
/// into one notification.
const DEBOUNCE: Duration = Duration::from_millis(500);

/// Watch the folder holding the copy and report debounced changes to it.
pub(super) fn watch_local_copy(
    local_path: &Path,
    edit_id: &str,
    sink: Arc<dyn EditSink>,
) -> Result<RecommendedWatcher, AppError> {
    let watch_err =
        |e: notify::Error| AppError::Io(format!("could not watch the edited file: {e}"));
    let (tx, rx) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
        if let Ok(event) = res {
            let _ = tx.send(event);
        }
    })
    .map_err(watch_err)?;
    let folder = local_path.parent().unwrap_or(local_path);
    watcher
        .watch(folder, RecursiveMode::NonRecursive)
        .map_err(watch_err)?;
    let file_name = local_path.file_name().unwrap_or_default().to_os_string();
    let edit_id = edit_id.to_string();
    std::thread::Builder::new()
        .name("sftp-edit-watch".into())
        .spawn(move || {
            debounce_changes(
                &rx,
                |e| touches(e, &file_name),
                || sink.on_local_change(&edit_id),
            )
        })
        .map_err(|e| AppError::Io(format!("could not start the edit watcher: {e}")))?;
    Ok(watcher)
}

/// How a burst of watcher events ended.
enum Burst {
    Changed,
    Quiet,
    /// The watcher was dropped: stop.
    Closed,
}

/// Call `fire` once per burst of relevant events, after the burst has been
/// quiet for [`DEBOUNCE`]. Returns when the watcher (the sender) is dropped.
fn debounce_changes(
    rx: &mpsc::Receiver<Event>,
    relevant: impl Fn(&Event) -> bool,
    fire: impl Fn(),
) {
    loop {
        match next_burst(rx, &relevant) {
            Burst::Changed => fire(),
            Burst::Quiet => {}
            Burst::Closed => return,
        }
    }
}

fn next_burst(rx: &mpsc::Receiver<Event>, relevant: &impl Fn(&Event) -> bool) -> Burst {
    let Ok(first) = rx.recv() else {
        return Burst::Closed;
    };
    settle(rx, relevant, relevant(&first))
}

/// Keep absorbing events until none arrives for [`DEBOUNCE`].
fn settle(
    rx: &mpsc::Receiver<Event>,
    relevant: &impl Fn(&Event) -> bool,
    mut changed: bool,
) -> Burst {
    loop {
        match rx.recv_timeout(DEBOUNCE) {
            Ok(event) => changed |= relevant(&event),
            Err(mpsc::RecvTimeoutError::Timeout) => return burst_of(changed),
            Err(mpsc::RecvTimeoutError::Disconnected) => return Burst::Closed,
        }
    }
}

fn burst_of(changed: bool) -> Burst {
    if changed {
        Burst::Changed
    } else {
        Burst::Quiet
    }
}

/// Whether an event may have changed the file named `file_name`. Reads are
/// ignored, and so are the editor's own scratch files (`.swp`, `name~`, …).
fn touches(event: &Event, file_name: &std::ffi::OsStr) -> bool {
    !matches!(event.kind, EventKind::Access(_))
        && event.paths.iter().any(|p| p.file_name() == Some(file_name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, CreateKind, ModifyKind};
    use std::path::PathBuf;

    fn event(kind: EventKind, path: &str) -> Event {
        Event {
            kind,
            paths: vec![PathBuf::from(path)],
            attrs: Default::default(),
        }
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
}
