//! How the test server opens a file.

use russh_sftp::protocol::{OpenFlags, StatusCode};

use crate::support::{norm, MemFs};

/// The path to read or write. Writing creates or truncates the file, and is
/// refused for a file whose permissions let nobody write it.
pub(super) fn open_in(fs: &MemFs, filename: &str, pflags: OpenFlags) -> Result<String, StatusCode> {
    let mut fs = fs.lock();
    let path = fs.follow(&norm(filename));
    if !pflags.intersects(OpenFlags::CREATE | OpenFlags::WRITE) {
        let found = fs.files.contains_key(&path);
        return found.then_some(path).ok_or(StatusCode::NoSuchFile);
    }
    if fs.modes.get(&path).is_some_and(|mode| mode & 0o222 == 0) {
        return Err(StatusCode::PermissionDenied);
    }
    fs.files.insert(path.clone(), Vec::new());
    Ok(path)
}
