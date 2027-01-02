//! The temporary folder of a test.

use std::ffi::OsStr;
use std::fs;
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
        // A stopped process with the same identifier can leave its folder.
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Folder(path)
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
