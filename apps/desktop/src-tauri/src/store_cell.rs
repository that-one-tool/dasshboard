//! The in-memory value of a JSON store. A write edits a copy, persists it
//! without holding the value's lock, and swaps it in once stored, so a reader
//! (often on the UI thread) never waits for a disk write. Writes take turns:
//! each one starts from the value the one before it stored, and the file ends
//! with the value the last one stored. A value whose file could not be read
//! is never written over it.

use std::sync::{Mutex, MutexGuard};

use crate::atomic_file::lock;
use crate::error::AppError;

pub struct StoreCell<T> {
    value: Mutex<T>,
    /// Held for a write's turn; `false` while the file was never read.
    writes: Mutex<bool>,
}

/// A write's exclusive turn. Dropping it without [`commit`](Self::commit)
/// leaves the value as it was (a failed persist).
pub struct WriteTurn<'a, T> {
    cell: &'a StoreCell<T>,
    was_read: MutexGuard<'a, bool>,
}

impl<T: Clone> StoreCell<T> {
    pub fn new(value: T) -> Self {
        Self::with_read_flag(value, true)
    }

    /// The value of a file's first read; `None` (unreadable) stands in with
    /// `default` until a later read succeeds.
    pub fn from_read(read: Option<T>, default: T) -> Self {
        let was_read = read.is_some();
        Self::with_read_flag(read.unwrap_or(default), was_read)
    }

    fn with_read_flag(value: T, was_read: bool) -> Self {
        StoreCell {
            value: Mutex::new(value),
            writes: Mutex::new(was_read),
        }
    }

    /// A copy of the current value.
    pub fn get(&self) -> T {
        lock(&self.value).clone()
    }

    /// `read` applied to the current value, without copying it.
    pub fn read<R>(&self, read: impl FnOnce(&T) -> R) -> R {
        read(&lock(&self.value))
    }

    /// Waits for the other writes to finish, then holds off new ones until the
    /// turn is dropped.
    pub fn begin_write(&self) -> WriteTurn<'_, T> {
        WriteTurn {
            was_read: lock(&self.writes),
            cell: self,
        }
    }

    /// [`begin_write`](Self::begin_write) for a change to be saved: a file
    /// never read is read now, and the write refused if it still can't be.
    pub fn begin_loaded_write(
        &self,
        file_name: &str,
        reread: impl FnOnce() -> Option<T>,
    ) -> Result<WriteTurn<'_, T>, AppError> {
        let mut turn = self.begin_write();
        if !*turn.was_read {
            let value = reread().ok_or_else(|| {
                AppError::Io(format!(
                    "{file_name} can't be read, so the change was not saved"
                ))
            })?;
            turn.publish(value);
            *turn.was_read = true;
        }
        Ok(turn)
    }
}

impl<T: Clone> WriteTurn<'_, T> {
    /// A copy of the value, to edit and persist.
    pub fn current(&self) -> T {
        self.cell.get()
    }

    /// Makes `value` current while the turn still holds, for a change that
    /// stands even if persisting it then fails.
    pub fn publish(&self, value: T) {
        *lock(&self.cell.value) = value;
    }

    /// Makes the persisted `value` the current one and ends the turn.
    pub fn commit(mut self, value: T) {
        *self.was_read = true;
        *lock(&self.cell.value) = value;
    }
}

#[cfg(test)]
mod unreadable_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;

    /// Starts a write on another thread that commits `value` once `release`
    /// gets a message, and returns when that write holds its turn.
    fn start_write(
        cell: &Arc<StoreCell<u32>>,
        value: u32,
    ) -> (mpsc::Sender<()>, thread::JoinHandle<()>) {
        let (release_tx, release_rx) = mpsc::channel();
        let (started_tx, started_rx) = mpsc::channel();
        let writer = Arc::clone(cell);
        let handle = thread::spawn(move || {
            let turn = writer.begin_write();
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            turn.commit(value);
        });
        started_rx.recv().unwrap();
        (release_tx, handle)
    }

    #[test]
    fn a_read_during_a_write_gets_the_old_value_without_waiting() {
        let cell = Arc::new(StoreCell::new(1));
        let (release, writer) = start_write(&cell, 2);

        assert_eq!(cell.get(), 1);
        assert_eq!(cell.read(|value| *value), 1);

        release.send(()).unwrap();
        writer.join().unwrap();
        assert_eq!(cell.get(), 2);
    }

    #[test]
    fn a_write_waits_for_the_one_before_and_starts_from_its_value() {
        let cell = Arc::new(StoreCell::new(1));
        let (release, first) = start_write(&cell, 2);
        let (seen_tx, seen_rx) = mpsc::channel();
        let second_cell = Arc::clone(&cell);
        let second = thread::spawn(move || {
            let turn = second_cell.begin_write();
            let current = turn.current();
            seen_tx.send(current).unwrap();
            turn.commit(current + 10);
        });

        assert!(seen_rx.recv_timeout(Duration::from_millis(50)).is_err());
        release.send(()).unwrap();
        first.join().unwrap();
        second.join().unwrap();

        assert_eq!(seen_rx.recv().unwrap(), 2);
        assert_eq!(cell.get(), 12);
    }

    #[test]
    fn a_turn_dropped_without_commit_keeps_the_value() {
        let cell = StoreCell::new(1);
        drop(cell.begin_write());
        assert_eq!(cell.get(), 1);
        cell.begin_write().commit(3);
        assert_eq!(cell.get(), 3);
    }

    #[test]
    fn a_published_value_is_read_before_the_turn_ends() {
        let cell = StoreCell::new(1);
        let turn = cell.begin_write();
        turn.publish(2);
        assert_eq!(cell.get(), 2);
        drop(turn);
        assert_eq!(cell.get(), 2);
    }
}
