//! What happens to the edits when the app closes, and to the copies that could
//! not be kept then, at the next launch.

use std::path::Path;

use super::edit_dir::{discard_left_dir, left_dirs, origin_of};
use super::sync::holds_unsynced_changes;
use super::{
    local_edit_name, AppError, EditManager, EditSession, RecoveredFile, RecoveredNotice, COPY_DIR,
};

impl EditManager {
    /// Close every edit (app shutdown). A copy that was never uploaded is
    /// kept in the recovery folder, or else left where it is. An edit stays
    /// open until its copy is safe, and a second call waits for the first.
    pub async fn close_all(&self) {
        let _closing = self.closing.lock().await;
        let edits: Vec<_> = self.lock_edits().values().cloned().collect();
        for edit in edits {
            if let Err(e) = self.keep_if_unsynced(&edit).await {
                edit.dir.leave_in_place();
                let path = &edit.local_path;
                crate::app_log::warn(format!("left the edit copy at {path:?}: {e}"));
            }
            self.close(&edit.info.edit_id);
        }
    }

    async fn keep_if_unsynced(&self, edit: &EditSession) -> Result<(), AppError> {
        if !holds_unsynced_changes(edit).await? {
            return Ok(());
        }
        let recovery = self.recovery.clone();
        let recovery = recovery.ok_or_else(|| AppError::Io("no recovery folder".into()))?;
        let (info, copy) = (edit.info.clone(), edit.local_path.clone());
        let file = RecoveredFile {
            name: info.name,
            remote_path: info.remote_path,
        };
        tokio::task::spawn_blocking(move || recovery.keep(&info.edit_id, &file, &copy))
            .await
            .map_err(|e| AppError::Io(format!("copy task failed: {e}")))?
    }

    /// The kept copies to tell the user about. Copies left in place are moved
    /// to the recovery folder first; those that still can't be are named where
    /// they are, once nothing else is left to tell.
    pub fn recovered_notice(&self) -> Option<RecoveredNotice> {
        let stranded: Vec<RecoveredFile> = left_dirs(&self.base_dir)
            .iter()
            .filter_map(|dir| self.move_left_copy(dir))
            .collect();
        let recovered = self.recovery.as_ref().and_then(|kept| kept.notice());
        recovered.or_else(|| RecoveredNotice::listing(&self.base_dir, stranded))
    }

    /// Move one left copy to the recovery folder; its origin when it stays.
    fn move_left_copy(&self, dir: &Path) -> Option<RecoveredFile> {
        let file = origin_of(dir)?;
        let copy = dir.join(COPY_DIR).join(local_edit_name(&file.name));
        if !copy.is_file() {
            return None;
        }
        let edit_id = dir.file_name()?.to_str()?;
        let moved = self
            .recovery
            .as_ref()
            .ok_or_else(|| AppError::Io("no recovery folder".into()))
            .and_then(|recovery| recovery.keep(edit_id, &file, &copy));
        if let Err(e) = moved {
            crate::app_log::warn(format!("could not move the edit copy {copy:?}: {e}"));
            return Some(file);
        }
        if let Err(e) = discard_left_dir(dir) {
            crate::app_log::warn(format!("could not delete the moved copy {dir:?}: {e}"));
        }
        None
    }
}
