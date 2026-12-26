//! An edit's private directory: created locked, removed with the edit unless
//! marked to be kept, and swept at launch when a crash left it behind.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use super::{RecoveredFile, COPY_DIR};
use crate::error::AppError;

/// Locked by the owning instance for as long as the edit lives (see
/// [`is_in_use`]).
const LOCK_FILE: &str = "lock";

/// Marks a directory holding a copy never to be swept: the lock file, renamed,
/// which needs no disk space.
const KEEP_MARK: &str = "keep";

/// Where the edit came from, written while the disk is likely to have room.
const ORIGIN_FILE: &str = "origin.json";

/// An edit's private directory: locked while the edit lives, so another
/// instance's startup sweep leaves it alone, and removed with it — also when
/// setting the edit up fails.
pub(super) struct EditDir {
    pub(super) path: PathBuf,
    /// Released before the directory is removed: Windows can't remove a
    /// folder holding an open file.
    lock: Option<std::fs::File>,
    left_in_place: AtomicBool,
}

impl EditDir {
    pub(super) fn create(path: PathBuf) -> Result<Self, AppError> {
        create_private_dir(&path.join(COPY_DIR))?;
        let lock = lock_edit_dir(&path);
        Ok(Self {
            path,
            lock,
            left_in_place: AtomicBool::new(false),
        })
    }

    pub(super) fn note_origin(&self, file: &RecoveredFile) -> Result<(), AppError> {
        crate::atomic_file::write_json(&self.path, ORIGIN_FILE, file)
    }

    /// Never remove the directory, now or in a later sweep: it holds a copy
    /// that could not be kept elsewhere.
    pub(super) fn leave_in_place(&self) {
        self.left_in_place.store(true, Ordering::Relaxed);
        let mark = self.path.join(KEEP_MARK);
        let marked = std::fs::rename(self.path.join(LOCK_FILE), &mark)
            .or_else(|_| std::fs::File::create(&mark).map(drop));
        if let Err(e) = marked {
            crate::app_log::warn(format!("could not mark {:?} to be kept: {e}", self.path));
        }
    }
}

/// The directories under `base_dir` marked to be kept.
pub(super) fn left_dirs(base_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(base_dir) else {
        return Vec::new();
    };
    let dirs = entries.flatten().map(|entry| entry.path());
    dirs.filter(|dir| is_kept(dir)).collect()
}

/// Remove a left directory whose copy is safe elsewhere. The mark goes first,
/// so that the sweep takes what a failed removal leaves.
pub(super) fn discard_left_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::remove_file(dir.join(KEEP_MARK))?;
    std::fs::remove_dir_all(dir)
}

/// What [`EditDir::note_origin`] wrote, when it can be read.
pub(super) fn origin_of(dir: &Path) -> Option<RecoveredFile> {
    let bytes = std::fs::read(dir.join(ORIGIN_FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn is_kept(dir: &Path) -> bool {
    dir.join(KEEP_MARK).exists()
}

impl Drop for EditDir {
    fn drop(&mut self) {
        drop(self.lock.take());
        if !self.left_in_place.load(Ordering::Relaxed) {
            remove_logged(&self.path);
        }
    }
}

/// Best effort: on a filesystem without locks the edit still works, only
/// unprotected from a sweep (which needs it untouched for a day anyway).
fn lock_edit_dir(dir: &Path) -> Option<std::fs::File> {
    let file = std::fs::File::create(dir.join(LOCK_FILE)).ok()?;
    let _ = file.try_lock();
    Some(file)
}

/// Whether a running instance holds the edit directory's lock. A crash
/// releases it, so a crash's leftovers read as not in use.
fn is_in_use(dir: &Path) -> bool {
    std::fs::File::open(dir.join(LOCK_FILE))
        .is_ok_and(|file| matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
}

/// Create `dir` (and missing parents) readable only by the current user: the
/// copy may hold secrets from a remote config file.
pub(super) fn create_private_dir(dir: &Path) -> Result<(), AppError> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(dir)
        .map_err(|e| AppError::Io(format!("could not create {}: {e}", dir.display())))
}

/// Delete an edit's directory, logging a failure (on Windows an editor that
/// still holds the copy open blocks it; the startup sweep retries later).
fn remove_logged(dir: &Path) {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            crate::app_log::warn(format!("could not delete the edit copy {dir:?}: {e}"));
        }
        _ => {}
    }
}

/// Delete the edit directories under `base_dir` untouched for longer than
/// `older_than`, not locked by a running instance (which shares
/// `base_dir`) and not marked to be kept: copies left behind by a crash.
pub fn sweep_stale_copies(base_dir: &Path, older_than: Duration) {
    let Ok(entries) = std::fs::read_dir(base_dir) else {
        return;
    };
    let now = SystemTime::now();
    for dir in entries.flatten().map(|e| e.path()) {
        if is_stale(&dir, now, older_than) && !is_in_use(&dir) && !is_kept(&dir) {
            remove_logged(&dir);
        }
    }
}

fn is_stale(dir: &Path, now: SystemTime, older_than: Duration) -> bool {
    let last_touched = newest_mtime(dir).unwrap_or(SystemTime::UNIX_EPOCH);
    now.duration_since(last_touched).unwrap_or_default() > older_than
}

/// The latest modification time of an edit directory, its `copy/` folder and
/// the copy itself — a save touches one of them.
fn newest_mtime(dir: &Path) -> Option<SystemTime> {
    let copies = std::fs::read_dir(dir.join(COPY_DIR))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path());
    [dir.to_path_buf(), dir.join(COPY_DIR)]
        .into_iter()
        .chain(copies)
        .filter_map(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
        .max()
}

#[cfg(test)]
mod tests {
    use super::super::STALE_COPY_AGE;
    use super::*;

    fn edit_dir_in(base: &Path, name: &str) -> PathBuf {
        let dir = base.join(name);
        std::fs::create_dir_all(dir.join(COPY_DIR)).unwrap();
        std::fs::write(dir.join(COPY_DIR).join("app.conf"), b"x").unwrap();
        dir
    }

    #[test]
    fn the_sweep_removes_copies_older_than_the_limit() {
        let base = tempfile::tempdir().unwrap();
        let dir = edit_dir_in(base.path(), "old");
        std::thread::sleep(Duration::from_millis(20));

        sweep_stale_copies(base.path(), Duration::from_millis(1));

        assert!(!dir.exists());
    }

    /// Another running instance's edit can sit untouched for over a day; its
    /// lock keeps the sweep off it.
    #[test]
    fn the_sweep_spares_a_live_edit_however_old() {
        let base = tempfile::tempdir().unwrap();
        let live = EditDir::create(base.path().join("live")).unwrap();
        std::thread::sleep(Duration::from_millis(20));

        sweep_stale_copies(base.path(), Duration::from_millis(1));

        assert!(live.path.join(COPY_DIR).exists());
    }

    #[test]
    fn the_sweep_removes_a_crashed_edit_whose_lock_was_released() {
        let base = tempfile::tempdir().unwrap();
        let dir = edit_dir_in(base.path(), "crashed");
        std::fs::write(dir.join(LOCK_FILE), b"").unwrap();
        std::thread::sleep(Duration::from_millis(20));

        sweep_stale_copies(base.path(), Duration::from_millis(1));

        assert!(!dir.exists());
    }

    #[test]
    fn an_edit_dir_is_removed_when_dropped() {
        let base = tempfile::tempdir().unwrap();
        let dir = EditDir::create(base.path().join("e")).unwrap();
        let path = dir.path.clone();

        drop(dir);

        assert!(!path.exists());
    }

    #[test]
    fn the_sweep_keeps_recent_copies() {
        let base = tempfile::tempdir().unwrap();
        let dir = edit_dir_in(base.path(), "live");

        sweep_stale_copies(base.path(), STALE_COPY_AGE);

        assert!(dir.join(COPY_DIR).join("app.conf").exists());
    }

    #[test]
    fn a_missing_base_dir_is_not_an_error() {
        let base = tempfile::tempdir().unwrap();
        sweep_stale_copies(&base.path().join("nope"), STALE_COPY_AGE);
    }
}
