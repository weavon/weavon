//! The temporary folder of a test.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A folder that no other test uses. It goes away with its value.
pub struct Folder(PathBuf);

impl Folder {
    /// Makes an empty folder. Its name contains `label`.
    pub fn new(label: &str) -> Folder {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("weavon-{label}-{}-{id}", std::process::id());
        let path = std::env::temp_dir().join(name);
        Folder::at(path).unwrap()
    }

    fn at(path: PathBuf) -> io::Result<Folder> {
        // A stopped process with the same identifier can leave its folder.
        match fs::remove_dir_all(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::create_dir(&path)?;
        Ok(Folder(path))
    }

    /// The folder under its path without symbolic links.
    pub fn canonical(label: &str) -> Folder {
        let mut folder = Folder::new(label);
        folder.0 = folder.0.canonicalize().unwrap();
        folder
    }

    /// Makes a folder inside this one, and returns this one.
    pub fn with(self, name: &str) -> Folder {
        fs::create_dir_all(self.join(name)).unwrap();
        self
    }
}

impl Deref for Folder {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for Folder {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<OsStr> for Folder {
    fn as_ref(&self) -> &OsStr {
        self.0.as_os_str()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_replaces_writable_stale_folder() {
        let parent = Folder::new("folder-replace");
        let target = parent.join("child");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("stale"), b"old").unwrap();

        let fresh = Folder::at(target.clone()).unwrap();
        assert!(!fresh.join("stale").exists());
    }

    #[cfg(unix)]
    #[test]
    fn at_fails_when_stale_folder_cannot_be_removed() {
        use std::os::unix::fs::PermissionsExt;

        let parent = Folder::new("folder-readonly");
        let target = parent.join("stale-dir");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("stale"), b"preexisting").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o555)).unwrap();

        let result = Folder::at(target.clone());
        let stale_preserved = target.join("stale").exists();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();

        assert!(
            result.is_err(),
            "Folder::at must fail instead of reusing an unremovable folder"
        );
        assert!(stale_preserved);
    }
}
