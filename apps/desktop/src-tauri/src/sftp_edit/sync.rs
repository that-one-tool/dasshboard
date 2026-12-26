//! The baseline of an edit, where its copy and the remote file last agreed, and
//! the upload that moves it.

use super::{file_digest, AppError, EditSession, EditUpload, Snapshot};
use crate::sftp::{RemoteStamp, ServerId, SftpManager, UploadFailure};

/// The last point at which the local copy and the remote file were in sync.
/// After an upload that failed half-way, the server may hold part of it:
/// `remote` and `digest` are `None`, so that any content is uploaded again,
/// over that same server without asking. A successful upload that could not be
/// confirmed only loses `remote`.
#[derive(Debug, Clone)]
pub(super) struct Baseline {
    pub(super) server: ServerId,
    pub(super) remote: Option<RemoteStamp>,
    pub(super) digest: Option<u64>,
}

impl EditSession {
    pub(super) fn baseline(&self) -> Baseline {
        self.baseline
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub(super) fn set_baseline(&self, baseline: Baseline) {
        *self.baseline.lock().unwrap_or_else(|p| p.into_inner()) = baseline;
    }

    pub(super) fn forget_remote(&self, server: ServerId) {
        self.set_baseline(Baseline {
            server,
            remote: None,
            digest: None,
        });
    }
}

/// Whether the remote file moved since the baseline. Another server (the
/// device was pointed elsewhere) always counts as moved; a file we last wrote
/// ourselves without confirming it (`None`) never does.
pub(super) async fn remote_moved(
    sftp: &SftpManager,
    edit: &EditSession,
    baseline: &Baseline,
) -> Result<bool, AppError> {
    if sftp.server_of(&edit.info.device_id)? != baseline.server {
        return Ok(true);
    }
    let Some(stamp) = baseline.remote else {
        return Ok(false);
    };
    let now = sftp
        .remote_stamp(&edit.info.device_id, &edit.info.remote_path)
        .await?;
    Ok(now != stamp)
}

pub(super) async fn upload_snapshot(
    sftp: &SftpManager,
    edit: &EditSession,
    snapshot: &Snapshot,
    overwrite: bool,
    on_progress: &(dyn Fn(u64, u64) + Send + Sync),
) -> Result<EditUpload, AppError> {
    let baseline = edit.baseline();
    if Some(snapshot.digest) == baseline.digest {
        return Ok(EditUpload::Unchanged);
    }
    if !overwrite && remote_moved(sftp, edit, &baseline).await? {
        return Ok(EditUpload::Conflict);
    }
    write_back(sftp, edit, snapshot, on_progress).await?;
    Ok(EditUpload::Uploaded)
}

/// Upload the snapshot and move the baseline to it.
async fn write_back(
    sftp: &SftpManager,
    edit: &EditSession,
    snapshot: &Snapshot,
    on_progress: &(dyn Fn(u64, u64) + Send + Sync),
) -> Result<(), AppError> {
    let (device_id, remote_path) = (&edit.info.device_id, &edit.info.remote_path);
    let server = sftp.server_of(device_id)?;
    let written = sftp
        .overwrite_from_path(device_id, &snapshot.path, remote_path, on_progress)
        .await;
    if let Err(failure) = written {
        if matches!(failure, UploadFailure::MaybeWritten(_)) {
            edit.forget_remote(server);
        }
        return Err(failure.into());
    }
    let remote = sftp.remote_stamp(device_id, remote_path).await.ok();
    edit.set_baseline(Baseline {
        server,
        remote,
        digest: Some(snapshot.digest),
    });
    Ok(())
}

/// Whether the copy exists and the server may not hold its content: it differs
/// from the last sync, or an upload since then was not confirmed.
pub(super) async fn holds_unsynced_changes(edit: &EditSession) -> Result<bool, AppError> {
    if !tokio::fs::try_exists(&edit.local_path).await? {
        return Ok(false);
    }
    let baseline = edit.baseline();
    Ok(baseline.remote.is_none() || Some(file_digest(&edit.local_path).await?) != baseline.digest)
}
