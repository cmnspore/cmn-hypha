//! File operations that survive interruption and concurrent commands.

use std::path::Path;

use crate::error::{HyphaError, Result};

/// Mode of files that a web server has to read.
pub(crate) const PUBLIC_FILE_MODE: u32 = 0o644;
/// Mode of files that only their owner may read.
pub(crate) const PRIVATE_FILE_MODE: u32 = 0o600;

/// Run `f` while holding an exclusive advisory lock on `parent/.lock`.
pub(crate) fn with_dir_lock<T>(parent: &Path, f: impl FnOnce() -> Result<T>) -> Result<T> {
    use fs2::FileExt;

    std::fs::create_dir_all(parent).map_err(|e| HyphaError::io(parent, e))?;
    let lock_path = parent.join(".lock");
    let lock_file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&lock_path)
        .map_err(|e| HyphaError::io(&lock_path, e))?;
    lock_file
        .lock_exclusive()
        .map_err(|e| HyphaError::io(&lock_path, e))?;
    let result = f();
    let _ = fs2::FileExt::unlock(&lock_file);
    result
}

/// Read a file that may be absent. Every other failure is an error.
pub(crate) fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(HyphaError::io(path, e)),
    }
}

/// Write a file in place through a temporary file beside it.
pub(crate) fn write_file(path: &Path, content: &[u8], mode: u32) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    atomic_write_file(path, content, parent, Some(mode)).map_err(|e| HyphaError::io(path, e))
}

/// Write a file by streaming into a temporary file beside it.
pub(crate) fn write_stream(
    path: &Path,
    mode: u32,
    write: impl FnOnce(&mut std::fs::File) -> Result<()>,
) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let mut failure = None;
    let outcome = atomic_write_with(path, parent, Some(mode), |file| {
        write(file).map_err(|e| {
            failure = Some(e);
            std::io::Error::other("write failed")
        })
    });
    match (failure, outcome) {
        (Some(error), _) => Err(error),
        (None, outcome) => outcome.map_err(|e| HyphaError::io(path, e)),
    }
}

/// Remove a directory tree that Hypha made. An absent one is fine.
pub(crate) fn remove_dir(path: &Path) -> Result<()> {
    match std::fs::remove_dir_all(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(HyphaError::io(path, e)),
        _ => Ok(()),
    }
}

/// Remove a file that Hypha made. Returns whether there was one.
pub(crate) fn remove_file(path: &Path) -> Result<bool> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(HyphaError::io(path, e)),
    }
}

/// Protect a directory so that only its owner can enter it.
pub(crate) fn create_private_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path).map_err(|e| HyphaError::io(path, e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| HyphaError::io(path, e))?;
    }
    Ok(())
}

/// Write through a temporary file on the target filesystem, preserving permissions.
/// Source-tree callers put temporary files under `.cmn` so interrupted writes
/// cannot add files to a later release tree. Symbolic-link targets are rejected.
pub(crate) fn atomic_write_file(
    path: &Path,
    content: &[u8],
    temp_dir: &Path,
    create_mode: Option<u32>,
) -> std::io::Result<()> {
    use std::io::Write;
    atomic_write_with(path, temp_dir, create_mode, |file| file.write_all(content))
}

fn atomic_write_with(
    path: &Path,
    temp_dir: &Path,
    create_mode: Option<u32>,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let permissions = match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("Refusing to replace symbolic link: {}", path.display()),
            ));
        }
        Ok(metadata) if metadata.is_file() => Some(metadata.permissions()),
        Ok(_) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("Target is not a regular file: {}", path.display()),
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    std::fs::create_dir_all(parent)?;
    std::fs::create_dir_all(temp_dir)?;
    let mut temporary = tempfile::Builder::new()
        .prefix(".hypha-write-")
        .tempfile_in(temp_dir)?;
    if let Some(permissions) = permissions {
        temporary.as_file().set_permissions(permissions)?;
    } else {
        #[cfg(unix)]
        if let Some(mode) = create_mode {
            use std::os::unix::fs::PermissionsExt;
            temporary
                .as_file()
                .set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        #[cfg(not(unix))]
        let _ = create_mode;
    }
    write(temporary.as_file_mut())?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    sync_parent_dir(parent);
    if temp_dir != parent {
        sync_parent_dir(temp_dir);
    }
    Ok(())
}

/// Best-effort fsync of a directory so a just-completed rename is durable.
fn sync_parent_dir(dir: &Path) {
    if let Ok(handle) = std::fs::File::open(dir) {
        let _ = handle.sync_all();
    }
}

pub(crate) fn dir_size(path: &Path) -> u64 {
    let mut size = 0;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.filter_map(|e| e.ok()) {
                let path = entry.path();
                if path.is_file() {
                    size += entry.metadata().map(|m| m.len()).unwrap_or(0);
                } else if path.is_dir() {
                    stack.push(path);
                }
            }
        }
    }
    size
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn partial_write_keeps_original_and_removes_temporary_file() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("draft.json");
        let staging = root.path().join(".cmn");
        std::fs::write(&path, "original").unwrap();

        let error = atomic_write_with(&path, &staging, None, |file| {
            file.write_all(b"partial")?;
            Err(std::io::Error::other("injected write failure"))
        })
        .unwrap_err();

        assert!(error.to_string().contains("injected"));
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(staging).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_preserves_existing_mode_and_rejects_symlink() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("draft.json");
        let staging = root.path().join(".cmn");
        std::fs::write(&path, "original").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        atomic_write_file(&path, b"complete", &staging, Some(0o644)).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"complete");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );

        let link = root.path().join("linked.json");
        symlink(&path, &link).unwrap();
        assert!(atomic_write_file(&link, b"replacement", &staging, None).is_err());
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"complete");
    }
}
