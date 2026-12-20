use std::borrow::Cow;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use weavon::ast::join_text;
use weavon::{Error, Result};

use crate::native::hints::{native_io_error, native_write_error};

pub(super) enum Destination<'a> {
    Copy(PathBuf),
    Replace(&'a str),
}

/// The text that differs between `weavon edit` and `weavon pdf`.
pub(super) struct Wording {
    pub(super) error: fn(String) -> Error,
    pub(super) not_saved: &'static str,
    pub(super) undo_not_saved: &'static str,
    pub(super) input_changed: &'static str,
    /// An error of a folder sync names the folder, not the file.
    pub(super) names_folder: bool,
}

pub(super) fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    weavon::read_regular_nofollow_file(path, Some(limit))
        .map_err(|error| native_io_error(&path.to_string_lossy(), &error))
}

fn at<T>(path: &Path, result: io::Result<T>) -> Result<T> {
    result.map_err(|error| native_write_error(path, &error))
}

impl Wording {
    /// Writes `bytes` to `dest`, after `verify` accepts the bytes that a
    /// temporary file holds. Returns the undo copy of a replaced input.
    pub(super) fn publish(
        &self,
        input: &Path,
        source: &[u8],
        bytes: Cow<'_, [u8]>,
        dest: &Destination<'_>,
        verify: &dyn Fn(Vec<u8>) -> Result<()>,
    ) -> Result<Option<PathBuf>> {
        let target = match dest {
            Destination::Copy(path) => path.as_path(),
            Destination::Replace(_) => input,
        };
        let staged = self.stage(target, &bytes)?;
        let saved = read(&staged.0, bytes.len())?;
        if saved != *bytes {
            return Err(self.fail(self.not_saved));
        }
        drop(bytes);
        verify(saved)?;
        match dest {
            Destination::Copy(path) => {
                #[cfg(unix)]
                at(input, copy_access_mode(input, &staged.0))?;
                at(path, fs::hard_link(&staged.0, path))?;
                Ok(None)
            }
            Destination::Replace(hash) => self.replace(input, source, hash, &staged).map(Some),
        }
    }

    fn replace(
        &self,
        input: &Path,
        source: &[u8],
        hash: &str,
        staged: &TempFile,
    ) -> Result<PathBuf> {
        let _lock = self.lock(input)?;
        let undo = input.with_extension(join_text!(hash.to_ascii_lowercase(), ".undo"));
        let backup = self.stage(&undo, source)?;
        if read(&backup.0, source.len())? != source {
            return Err(self.fail(self.undo_not_saved));
        }
        match fs::hard_link(&backup.0, &undo) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                if read(&undo, source.len())? != source {
                    return Err((self.error)(join_text!(
                        undo.display(),
                        " exists and holds other data. Move it, then repeat the edit."
                    )));
                }
            }
            linked => at(&undo, linked)?,
        }
        self.sync_parent(&undo)?;
        if read(input, source.len())? != source {
            return Err(self.fail(self.input_changed));
        }
        #[cfg(unix)]
        at(input, copy_access_mode(input, &staged.0))?;
        at(input, fs::rename(&staged.0, input))?;
        self.sync_parent(input)?;
        Ok(undo)
    }

    fn fail(&self, text: &str) -> Error {
        (self.error)(text.to_owned())
    }

    #[cfg(unix)]
    fn sync_parent(&self, path: &Path) -> Result<()> {
        let dir = path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let named = if self.names_folder { dir } else { path };
        at(named, fs::File::open(dir).and_then(|dir| dir.sync_all()))
    }

    #[cfg(not(unix))]
    fn sync_parent(&self, _: &Path) -> Result<()> {
        Ok(())
    }

    fn stage(&self, dest: &Path, bytes: &[u8]) -> Result<TempFile> {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|error| (self.error)(error.to_string()))?;
        let path = dest.with_file_name(format!(".weavon-{:032x}.tmp", u128::from_ne_bytes(nonce)));
        let (temp, mut file) = at(dest, TempFile::create(path))?;
        at(dest, file.write_all(bytes).and_then(|()| file.sync_all()))?;
        Ok(temp)
    }

    fn lock(&self, input: &Path) -> Result<TempFile> {
        let mut name = OsString::from(".");
        name.push(input.file_name().unwrap_or_default());
        name.push(".weavon.lock");
        let path = input.with_file_name(name);
        match TempFile::create(path.clone()) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                Err((self.error)(join_text!(
                    "Another in-place edit of ",
                    input.display(),
                    " is running. If no edit runs, delete ",
                    path.display(),
                    "."
                )))
            }
            created => Ok(at(&path, created)?.0),
        }
    }
}

#[cfg(unix)]
fn copy_access_mode(input: &Path, staged: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let metadata = fs::symlink_metadata(input)?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "The input is not a regular file.",
        ));
    }
    let mode = metadata.permissions().mode() & 0o777;
    fs::set_permissions(staged, fs::Permissions::from_mode(mode))
}

struct TempFile(PathBuf);

impl TempFile {
    fn create(path: PathBuf) -> io::Result<(Self, fs::File)> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(&path)?;
        Ok((Self(path), file))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(all(test, unix))]
#[test]
fn access_mode_rejects_a_symbolic_link_to_a_regular_file() -> std::io::Result<()> {
    use std::os::unix::fs::symlink;

    let file = std::env::temp_dir().join(format!("weavon-mode-{}", std::process::id()));
    let link = file.with_extension("link");
    fs::File::create_new(&file)?;
    symlink(&file, &link)?;
    let result = copy_access_mode(&link, &file);
    fs::remove_file(link)?;
    fs::remove_file(file)?;
    assert!(result.is_err());
    Ok(())
}
