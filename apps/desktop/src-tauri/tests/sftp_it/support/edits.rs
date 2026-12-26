use std::sync::{Arc, Mutex as StdMutex};

use dasshboard_lib::sftp::SftpManager;
use dasshboard_lib::sftp_edit::{EditManager, EditSink};

use crate::support::{connect, manager_with_trust, noop_progress, spawn_sftp_server};

/// Records which edits reported a local change.
#[derive(Default)]
pub(crate) struct RecordingEditSink(pub(crate) StdMutex<Vec<String>>);

impl EditSink for RecordingEditSink {
    fn on_local_change(&self, edit_id: &str) {
        self.0.lock().unwrap().push(edit_id.to_string());
    }
}

/// A connected manager with `/etc/app.conf` holding `contents`, plus an edit
/// manager rooted in its own temp dir.
pub(crate) async fn edit_fixture(contents: &[u8]) -> (tempfile::TempDir, SftpManager, EditManager) {
    let dir = tempfile::tempdir().unwrap();
    let (port, fp) = spawn_sftp_server().await;
    let manager = manager_with_trust(dir.path(), port, &fp);
    connect(&manager, "dev-1", port).await;
    manager.mkdir("dev-1", "/etc").await.unwrap();
    manager
        .write_file("dev-1", "/etc/app.conf", contents, &noop_progress())
        .await
        .unwrap();
    let edits = EditManager::new(dir.path().join("edits"));
    (dir, manager, edits)
}

pub(crate) async fn open_edit(manager: &SftpManager, edits: &EditManager) -> String {
    edits
        .open(
            manager,
            "dev-1",
            "/etc/app.conf",
            Arc::new(RecordingEditSink::default()),
            &noop_progress(),
        )
        .await
        .expect("open edit")
        .edit_id
}
