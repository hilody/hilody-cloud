//! Files holding secrets: owner-only, replaced atomically, one process per session.

use std::fmt;
use std::fs::{self, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub enum FileError {
    /// A file is not 600, or a directory is not 700.
    Insecure,
    /// Another process is using this session.
    Locked,
    Io(io::ErrorKind),
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Insecure => {
                f.write_str("refusing a file that is not 600 or a folder that is not 700")
            }
            Self::Locked => f.write_str("this session is in use by another process"),
            Self::Io(kind) => write!(f, "file error: {kind}"),
        }
    }
}

impl std::error::Error for FileError {}

impl From<io::Error> for FileError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.kind())
    }
}

/// Fails unless `path` is a 600 file or a 700 directory.
pub fn require_private(path: &Path) -> Result<(), FileError> {
    let meta = fs::metadata(path)?;
    let wanted = if meta.is_dir() { 0o700 } else { 0o600 };
    if meta.permissions().mode() & 0o7777 == wanted {
        Ok(())
    } else {
        Err(FileError::Insecure)
    }
}

fn parent(path: &Path) -> &Path {
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The content of a private file in a private folder, `None` if it does not exist.
pub fn read_private(path: &Path) -> Result<Option<Vec<u8>>, FileError> {
    require_private(parent(path))?;
    match require_private(path) {
        Err(FileError::Io(io::ErrorKind::NotFound)) => Ok(None),
        Err(error) => Err(error),
        Ok(()) => Ok(Some(fs::read(path)?)),
    }
}

/// Replaces `path` as a whole: a failed write leaves the old content.
/// Callers hold the [`SessionLock`], so the temporary name is not shared.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), FileError> {
    write_then(path, bytes, |folder| File::open(folder)?.sync_all())
}

fn write_then(
    path: &Path,
    bytes: &[u8],
    sync_folder: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), FileError> {
    require_private(parent(path))?;
    let temporary = sibling(path, ".tmp");
    match fs::remove_file(&temporary) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let written = (|| {
        // 600 from the first moment; set again in case the umask took bits away.
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        file.set_permissions(Permissions::from_mode(0o600))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if written.is_err() {
        // Best effort: the write error is the one to report.
        let _ = fs::remove_file(&temporary);
    } else {
        // Best effort: the new file is in place, and calling it unsaved would
        // sign out a session that is on disk.
        let _ = sync_folder(parent(path));
    }
    Ok(written?)
}

/// Exclusive hold of one session, released when dropped.
///
/// It locks `<session>.lock`, never the session file: that one is replaced on every
/// write. The lock file is never deleted, so two processes cannot lock two inodes.
pub struct SessionLock(#[allow(dead_code)] File);

impl SessionLock {
    pub fn acquire(session: &Path) -> Result<Self, FileError> {
        require_private(parent(session))?;
        let path = sibling(session, ".lock");
        let file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&path)?;
        require_private(&path)?;
        match file.try_lock() {
            Ok(()) => Ok(Self(file)),
            Err(TryLockError::WouldBlock) => Err(FileError::Locked),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::os::unix::fs::DirBuilderExt;

    #[test]
    fn a_file_in_place_is_saved_even_if_its_folder_will_not_sync() {
        let folder =
            std::env::temp_dir().join(format!("telegram-core-sync-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&folder).unwrap();
        let path = folder.join("session.json");
        let written = write_then(&path, b"kept", |_| Err(io::ErrorKind::Other.into()));
        let found = fs::read(&path).unwrap();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!((written, found.as_slice()), (Ok(()), &b"kept"[..]));
    }
}
