//! Where the copies never uploaded go when the app closes. Only this module
//! knows the folder's layout: `<folder>/<edit id>/<local file name>` is the
//! copy, and `<folder>/<edit id>.json` says where it came from until the user
//! was told. Nothing here ever deletes a copy, or a file it did not list.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use super::edit_dir::create_private_dir;
use super::local_edit_name;
use crate::error::AppError;

/// Kept copies the user has not been told about yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveredNotice {
    pub folder: String,
    pub files: Vec<RecoveredFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveredFile {
    /// Base name of the remote file.
    pub name: String,
    pub remote_path: String,
}

impl RecoveredNotice {
    /// `files` of `folder`, sorted by remote path; `None` when there are none.
    pub(super) fn listing(folder: &Path, mut files: Vec<RecoveredFile>) -> Option<Self> {
        files.sort_by(|left, right| left.remote_path.cmp(&right.remote_path));
        (!files.is_empty()).then(|| Self {
            folder: folder.display().to_string(),
            files,
        })
    }
}

#[derive(Debug, Clone)]
pub struct RecoveredEdits {
    folder: PathBuf,
    /// The records the last notice listed: all that dismissing may remove.
    listed: Arc<Mutex<Vec<PathBuf>>>,
}

impl RecoveredEdits {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            listed: Arc::default(),
        }
    }

    /// Keep one edit's copy. The copy takes its name last, so a file of that
    /// name is complete and recorded. The user may have worked on it since: it
    /// is never copied over.
    pub(super) fn keep(
        &self,
        edit_id: &str,
        file: &RecoveredFile,
        copy: &Path,
    ) -> Result<(), AppError> {
        let edit_folder = self.folder.join(edit_id);
        let target = edit_folder.join(local_edit_name(&file.name));
        if target.is_file() {
            return Ok(());
        }
        create_private_dir(&edit_folder)?;
        let part = self.folder.join(format!("{edit_id}.part"));
        copy_synced(copy, &part)?;
        crate::atomic_file::write_json(&self.folder, &format!("{edit_id}.json"), file)?;
        Ok(std::fs::rename(part, target)?)
    }

    /// The kept copies still to be told about, sorted by remote path.
    pub fn notice(&self) -> Option<RecoveredNotice> {
        let records = self.records().unwrap_or_else(|e| {
            crate::app_log::warn(format!("could not list {:?}: {e}", self.folder));
            Vec::new()
        });
        let (listed, files): (Vec<PathBuf>, Vec<RecoveredFile>) = records
            .into_iter()
            .filter_map(|record| self.file_of(&record).map(|file| (record, file)))
            .unzip();
        *crate::atomic_file::lock(&self.listed) = listed;
        RecoveredNotice::listing(&self.folder, files)
    }

    /// Stop telling about the copies the last notice listed; they stay where
    /// they are.
    pub fn dismiss(&self) -> Result<(), AppError> {
        for record in std::mem::take(&mut *crate::atomic_file::lock(&self.listed)) {
            match std::fs::remove_file(record) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        Ok(())
    }

    /// The record files; none when the folder does not exist.
    fn records(&self) -> std::io::Result<Vec<PathBuf>> {
        let entries = match std::fs::read_dir(&self.folder) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            entries => entries?,
        };
        Ok(entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect())
    }

    /// What `record` says, when it can be read and its copy still exists.
    fn file_of(&self, record: &Path) -> Option<RecoveredFile> {
        let file = read_record(record)
            .map_err(|e| crate::app_log::warn(format!("could not read {record:?}: {e}")))
            .ok()?;
        let copy = self
            .folder
            .join(record.file_stem()?)
            .join(local_edit_name(&file.name));
        copy.is_file().then_some(file)
    }
}

fn read_record(record: &Path) -> Result<RecoveredFile, AppError> {
    Ok(serde_json::from_slice(&std::fs::read(record)?)?)
}

/// Copy `from` to `to` and flush it to disk: the original is deleted next.
fn copy_synced(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut source = std::fs::File::open(from)?;
    let mut target = std::fs::File::create(to)?;
    std::io::copy(&mut source, &mut target)?;
    target.sync_all()
}
