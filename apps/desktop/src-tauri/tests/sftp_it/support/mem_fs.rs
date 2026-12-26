use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex as StdMutex};

use russh_sftp::protocol::{
    File, FileAttributes, Handle, Name, OpenFlags, Status, StatusCode, Version,
};

use crate::open_file;

/* ------------------------------------------------------------------------- *
 * In-memory filesystem shared by one connection's SFTP handler
 * ------------------------------------------------------------------------- */

#[derive(Default)]
pub(crate) struct FsState {
    /// Absolute, normalized directory paths (always contains "/").
    pub(crate) dirs: HashSet<String>,
    /// Absolute file path → contents.
    pub(crate) files: HashMap<String, Vec<u8>>,
    /// Absolute path → its `0o7777` permission bits, set by `SETSTAT` (chmod).
    /// A path absent here reports the default mode (0o644 file / 0o755 dir).
    pub(crate) modes: HashMap<String, u32>,
    /// Absolute symlink path → absolute target (which may not exist). `lstat`
    /// reports the link; `stat`, `open` and listings follow it one level.
    pub(crate) symlinks: HashMap<String, String>,
    /// Absolute paths of special files (a device, a FIFO): listed and stat'ed
    /// with no file-type bits, never readable as a regular file.
    pub(crate) specials: HashSet<String>,
}

impl FsState {
    /// The path a symlink points to, or `path` itself.
    pub(crate) fn follow(&self, path: &str) -> String {
        self.symlinks
            .get(path)
            .cloned()
            .unwrap_or_else(|| path.to_string())
    }

    fn attrs_of(&self, path: &str) -> Option<FileAttributes> {
        let mode = self.modes.get(path).copied();
        if self.dirs.contains(path) {
            return Some(dir_attrs(mode));
        }
        if self.specials.contains(path) {
            return Some(special_attrs());
        }
        self.files
            .get(path)
            .map(|bytes| file_attrs(bytes.len() as u64, mode))
    }
}

#[derive(Clone)]
pub(crate) struct MemFs(Arc<StdMutex<FsState>>);

impl MemFs {
    pub(crate) fn new() -> Self {
        let mut state = FsState::default();
        state.dirs.insert("/".to_string());
        MemFs(Arc::new(StdMutex::new(state)))
    }

    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, FsState> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Normalize an absolute-ish path: ensure a leading '/', drop any trailing '/'
/// (except the root itself), and collapse an empty string to "/".
pub(crate) fn norm(path: &str) -> String {
    let p = path.trim();
    if p.is_empty() || p == "." {
        return "/".to_string();
    }
    let with_root = if p.starts_with('/') {
        p.to_string()
    } else {
        format!("/{p}")
    };
    let trimmed = with_root.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

/// The parent directory of an absolute path ("/a/b" → "/a", "/a" → "/").
fn parent_of(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(idx) => path[..idx].to_string(),
    }
}

/// The base name of an absolute path ("/a/b" → "b").
fn base_name(path: &str) -> String {
    match path.rfind('/') {
        Some(idx) => path[idx + 1..].to_string(),
        None => path.to_string(),
    }
}

fn file_attrs(size: u64, mode: Option<u32>) -> FileAttributes {
    let mut a = FileAttributes {
        size: Some(size),
        ..Default::default()
    };
    a.set_regular(true); // sets the REG type bit in `permissions`
    a.permissions = Some(a.permissions.unwrap_or(0) | (mode.unwrap_or(0o644) & 0o7777));
    a
}

fn special_attrs() -> FileAttributes {
    FileAttributes {
        permissions: Some(0o666),
        ..Default::default()
    }
}

fn symlink_attrs() -> FileAttributes {
    let mut a = FileAttributes::default();
    a.set_symlink(true);
    a.permissions = Some(a.permissions.unwrap_or(0) | 0o777);
    a
}

fn dir_attrs(mode: Option<u32>) -> FileAttributes {
    let mut a = FileAttributes::default();
    a.set_dir(true);
    a.permissions = Some(a.permissions.unwrap_or(0) | (mode.unwrap_or(0o755) & 0o7777));
    a
}

/* ------------------------------------------------------------------------- *
 * SFTP subsystem handler (russh_sftp server) over the in-memory FS
 * ------------------------------------------------------------------------- */

struct DirCursor {
    files: Vec<File>,
    sent: bool,
}

pub(crate) struct SftpFsHandler {
    fs: MemFs,
    version_seen: bool,
    next_handle: u64,
    dir_handles: HashMap<String, DirCursor>,
    file_handles: HashMap<String, String>,
}

impl SftpFsHandler {
    pub(crate) fn new(fs: MemFs) -> Self {
        Self {
            fs,
            version_seen: false,
            next_handle: 0,
            dir_handles: HashMap::new(),
            file_handles: HashMap::new(),
        }
    }

    fn fresh_handle(&mut self) -> String {
        let h = format!("h{}", self.next_handle);
        self.next_handle += 1;
        h
    }

    fn ok(id: u32) -> Status {
        Status {
            id,
            status_code: StatusCode::Ok,
            error_message: "Ok".to_string(),
            language_tag: "en-US".to_string(),
        }
    }
}

impl russh_sftp::server::Handler for SftpFsHandler {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(
        &mut self,
        _version: u32,
        _extensions: HashMap<String, String>,
    ) -> Result<Version, Self::Error> {
        if self.version_seen {
            return Err(StatusCode::ConnectionLost);
        }
        self.version_seen = true;
        Ok(Version::new())
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, Self::Error> {
        // The client canonicalizes "." to the home dir at connect; everything
        // else is echoed back normalized.
        Ok(Name {
            id,
            files: vec![File::dummy(norm(&path))],
        })
    }

    async fn stat(
        &mut self,
        id: u32,
        path: String,
    ) -> Result<russh_sftp::protocol::Attrs, Self::Error> {
        let fs = self.fs.lock();
        let target = fs.follow(&norm(&path));
        let attrs = fs.attrs_of(&target).ok_or(StatusCode::NoSuchFile)?;
        Ok(russh_sftp::protocol::Attrs { id, attrs })
    }

    async fn lstat(
        &mut self,
        id: u32,
        path: String,
    ) -> Result<russh_sftp::protocol::Attrs, Self::Error> {
        let path = norm(&path);
        let fs = self.fs.lock();
        if fs.symlinks.contains_key(&path) {
            return Ok(russh_sftp::protocol::Attrs {
                id,
                attrs: symlink_attrs(),
            });
        }
        let mode = fs.modes.get(&path).copied();
        if fs.dirs.contains(&path) {
            Ok(russh_sftp::protocol::Attrs {
                id,
                attrs: dir_attrs(mode),
            })
        } else if let Some(bytes) = fs.files.get(&path) {
            Ok(russh_sftp::protocol::Attrs {
                id,
                attrs: file_attrs(bytes.len() as u64, mode),
            })
        } else {
            Err(StatusCode::NoSuchFile)
        }
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, Self::Error> {
        let path = norm(&path);
        let files = {
            let fs = self.fs.lock();
            if !fs.dirs.contains(&path) {
                return Err(StatusCode::NoSuchFile);
            }
            let mut files = Vec::new();
            for dir in &fs.dirs {
                if dir != &path && parent_of(dir) == path {
                    files.push(File::new(
                        base_name(dir),
                        dir_attrs(fs.modes.get(dir).copied()),
                    ));
                }
            }
            for (file, bytes) in &fs.files {
                if parent_of(file) == path {
                    files.push(File::new(
                        base_name(file),
                        file_attrs(bytes.len() as u64, fs.modes.get(file).copied()),
                    ));
                }
            }
            for link in fs.symlinks.keys() {
                if parent_of(link) == path {
                    files.push(File::new(base_name(link), symlink_attrs()));
                }
            }
            for special in &fs.specials {
                if parent_of(special) == path {
                    files.push(File::new(base_name(special), special_attrs()));
                }
            }
            files
        };
        let handle = self.fresh_handle();
        self.dir_handles
            .insert(handle.clone(), DirCursor { files, sent: false });
        Ok(Handle { id, handle })
    }

    async fn readdir(&mut self, id: u32, handle: String) -> Result<Name, Self::Error> {
        let cursor = self
            .dir_handles
            .get_mut(&handle)
            .ok_or(StatusCode::Failure)?;
        if cursor.sent {
            return Err(StatusCode::Eof);
        }
        cursor.sent = true;
        Ok(Name {
            id,
            files: cursor.files.clone(),
        })
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        pflags: OpenFlags,
        _attrs: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        let path = open_file::open_in(&self.fs, &filename, pflags)?;
        let handle = self.fresh_handle();
        self.file_handles.insert(handle.clone(), path);
        Ok(Handle { id, handle })
    }

    async fn read(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        len: u32,
    ) -> Result<russh_sftp::protocol::Data, Self::Error> {
        let path = self.file_handles.get(&handle).ok_or(StatusCode::Failure)?;
        let fs = self.fs.lock();
        let bytes = fs.files.get(path).ok_or(StatusCode::NoSuchFile)?;
        let start = offset as usize;
        if start >= bytes.len() {
            return Err(StatusCode::Eof);
        }
        let end = (start + len as usize).min(bytes.len());
        Ok(russh_sftp::protocol::Data {
            id,
            data: bytes[start..end].to_vec(),
        })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        let path = self
            .file_handles
            .get(&handle)
            .ok_or(StatusCode::Failure)?
            .clone();
        let mut fs = self.fs.lock();
        let bytes = fs.files.entry(path).or_default();
        let start = offset as usize;
        if bytes.len() < start + data.len() {
            bytes.resize(start + data.len(), 0);
        }
        bytes[start..start + data.len()].copy_from_slice(&data);
        Ok(Self::ok(id))
    }

    async fn close(&mut self, id: u32, handle: String) -> Result<Status, Self::Error> {
        self.dir_handles.remove(&handle);
        self.file_handles.remove(&handle);
        Ok(Self::ok(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        self.fs.lock().dirs.insert(norm(&path));
        Ok(Self::ok(id))
    }

    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, Self::Error> {
        let path = norm(&path);
        let mut fs = self.fs.lock();
        // Refuse to remove a non-empty directory (mirrors a real server).
        let has_child = fs.dirs.iter().any(|d| d != &path && parent_of(d) == path)
            || fs.files.keys().any(|f| parent_of(f) == path);
        if has_child {
            return Err(StatusCode::Failure);
        }
        fs.dirs.remove(&path);
        Ok(Self::ok(id))
    }

    async fn remove(&mut self, id: u32, filename: String) -> Result<Status, Self::Error> {
        let path = norm(&filename);
        if self.fs.lock().files.remove(&path).is_none() {
            return Err(StatusCode::NoSuchFile);
        }
        Ok(Self::ok(id))
    }

    async fn setstat(
        &mut self,
        id: u32,
        path: String,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        let path = norm(&path);
        let mut fs = self.fs.lock();
        if !fs.dirs.contains(&path) && !fs.files.contains_key(&path) {
            return Err(StatusCode::NoSuchFile);
        }
        if let Some(perms) = attrs.permissions {
            fs.modes.insert(path, perms & 0o7777);
        }
        Ok(Self::ok(id))
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: String,
        newpath: String,
    ) -> Result<Status, Self::Error> {
        let (from, to) = (norm(&oldpath), norm(&newpath));
        let mut fs = self.fs.lock();
        if let Some(bytes) = fs.files.remove(&from) {
            fs.files.insert(to, bytes);
            Ok(Self::ok(id))
        } else if fs.dirs.remove(&from) {
            fs.dirs.insert(to);
            Ok(Self::ok(id))
        } else {
            Err(StatusCode::NoSuchFile)
        }
    }
}
