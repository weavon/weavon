use crate::BoxError;
use crate::Result;
use crate::cold_text::MessageId;
use std::borrow::Cow;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use weavon::ast::join_text;

use crate::native::hints::{native_io_error, native_write_error};
use crate::staged::{TEMPORARY, temp_path};

pub(super) enum Destination<'a> {
    Copy(PathBuf),
    Replace(&'a str),
    #[cfg_attr(
        not(feature = "pdf-edit"),
        allow(
            dead_code,
            reason = "constructed only when the pdf-edit feature is enabled"
        )
    )]
    Private(PathBuf),
}

pub(super) struct Wording {
    pub(super) error: fn(String) -> BoxError,
    pub(super) not_saved: MessageId,
    pub(super) undo_not_saved: MessageId,
    pub(super) input_changed: MessageId,
    #[cfg(unix)]
    pub(super) sync_error_names_folder: bool,
}

#[inline(never)]
pub(super) fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    Ok(weavon::read_regular_nofollow_file(path, Some(limit))
        .map_err(|error| native_io_error(&path.to_string_lossy(), &error))?)
}

fn at<T>(path: &Path, result: io::Result<T>) -> Result<T> {
    result.map_err(|error| native_write_error(path, &error))
}

impl Wording {
    #[inline(never)]
    pub(super) fn publish(
        &self,
        input: &Path,
        source: &[u8],
        bytes: Cow<'_, [u8]>,
        dest: &Destination<'_>,
        verify: &dyn Fn(Vec<u8>) -> Result<()>,
    ) -> Result<bool> {
        let target = match dest {
            Destination::Copy(path) | Destination::Private(path) => path.as_path(),
            Destination::Replace(_) => input,
        };
        let _lock = self.lock(target)?;
        let result = weavon::shared::sha256_hex(&bytes);
        if !matches!(dest, Destination::Replace(_)) && crate::convert::same_file(input, target) {
            return Err(weavon::error::exists(&target.to_string_lossy()).into());
        }
        if let Destination::Copy(path) = dest
            && path.symlink_metadata().is_ok()
        {
            let conflict = || weavon::error::exists(&path.to_string_lossy());
            if stable_read(path, bytes.len()).as_deref() != Some(&*bytes) {
                return Err(conflict().into());
            }
        }
        let staged = self.stage(target, &bytes)?;
        let saved = read(&staged.0, bytes.len())?;
        if saved != *bytes {
            return Err(self.fail(self.not_saved));
        }
        drop(bytes);
        verify(saved)?;
        match dest {
            Destination::Private(path) => {
                at(path, fs::hard_link(&staged.0, path))?;
                self.sync_parent(path)?;
                Ok(true)
            }
            Destination::Copy(path) => {
                #[cfg(unix)]
                at(input, copy_access_mode(input, &staged.0))?;
                match fs::hard_link(&staged.0, path) {
                    Ok(()) => {
                        self.sync_parent(path)?;
                        Ok(true)
                    }
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                        let conflict = || weavon::error::exists(&path.to_string_lossy());
                        let saved = stable_read(path, 256 << 20).ok_or_else(conflict)?;
                        if weavon::shared::sha256_hex(&saved) != result {
                            return Err(conflict().into());
                        }
                        Ok(false)
                    }
                    Err(e) => at(path, Err(e)),
                }
            }
            Destination::Replace(hash) => {
                if result.eq_ignore_ascii_case(hash) {
                    return Ok(false);
                }
                self.replace(input, source, hash, &staged, &result)?;
                Ok(true)
            }
        }
    }

    #[inline(never)]
    fn replace(
        &self,
        input: &Path,
        source: &[u8],
        hash: &str,
        staged: &TempFile,
        result: &str,
    ) -> Result<()> {
        let original = regular(input).ok_or_else(weavon::error::conflict)?;
        let undo = input.with_extension(join_text!(hash.to_ascii_lowercase(), ".undo"));
        let backup = self.stage(&undo, source)?;
        if read(&backup.0, source.len())? != source {
            return Err(self.fail(self.undo_not_saved));
        }
        match fs::hard_link(&backup.0, &undo) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                if read(&undo, source.len())? != source {
                    return Err((self.error)(say!(
                        "{} exists and holds other data. Move it, then repeat the edit.",
                        display: undo.display()
                    )));
                }
            }
            linked => at(&undo, linked)?,
        }
        drop(backup);
        if regular(&undo).is_none() {
            return Err(weavon::error::conflict().into());
        }
        self.record_undo(input, &undo, hash, result)?;
        self.sync_parent(&undo)?;
        if read(input, source.len())? != source || !same_entry(input, &original) {
            return Err(self.fail(self.input_changed));
        }
        #[cfg(unix)]
        at(input, copy_access_mode(input, &staged.0))?;
        at(input, fs::rename(&staged.0, input))?;
        self.sync_parent(input)?;
        Ok(())
    }

    fn fail(&self, text: MessageId) -> BoxError {
        (self.error)(crate::cold_text::message(text).to_owned())
    }

    #[cfg(unix)]
    #[inline(never)]
    pub(super) fn sync_parent(&self, path: &Path) -> Result<()> {
        let dir = path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let named = if self.sync_error_names_folder {
            dir
        } else {
            path
        };
        at(named, fs::File::open(dir).and_then(|dir| dir.sync_all()))
    }

    #[cfg(not(unix))]
    pub(super) fn sync_parent(&self, _: &Path) -> Result<()> {
        Ok(())
    }

    #[inline(never)]
    pub(super) fn stage(&self, dest: &Path, bytes: &[u8]) -> Result<TempFile> {
        let path = temp_path(TEMPORARY, dest).map_err(|error| (self.error)(error.to_string()))?;
        let (temp, mut file) = at(dest, TempFile::create(path))?;
        at(dest, file.write_all(bytes).and_then(|()| file.sync_all()))?;
        Ok(temp)
    }

    #[inline(never)]
    pub(super) fn lock(&self, input: &Path) -> Result<TempFile> {
        let mut name = OsString::from(".");
        name.push(input.file_name().unwrap_or_default());
        name.push(".weavon.lock");
        let path = input.with_file_name(name);
        match TempFile::create(path.clone()) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => Err((self.error)(say!(
                "Another in-place edit of {} is running. If no edit runs, delete {}.",
                display: input.display(),
                path.display()
            ))),
            created => Ok(at(input, created)?.0),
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
            cold!("The input is not a regular file."),
        ));
    }
    let mode = metadata.permissions().mode() & 0o777;
    fs::set_permissions(staged, fs::Permissions::from_mode(mode))
}

pub(super) struct TempFile(pub(super) PathBuf);

#[inline(never)]
pub(super) fn regular(path: &Path) -> Option<fs::Metadata> {
    let meta = path.symlink_metadata().ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return None;
        }
    }
    meta.is_file().then_some(meta)
}

#[inline(never)]
pub(super) fn stable_read(path: &Path, limit: usize) -> Option<Vec<u8>> {
    let before = regular(path)?;
    let bytes = read(path, limit).ok()?;
    same_entry(path, &before).then_some(bytes)
}

#[inline(never)]
fn same_entry(path: &Path, before: &fs::Metadata) -> bool {
    let Some(after) = regular(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if before.dev() != after.dev() || before.ino() != after.ino() {
            return false;
        }
    }
    before.len() == after.len() && before.modified().ok() == after.modified().ok()
}

mod undo;
pub(super) use undo::orphans;
#[cfg(feature = "office-edit")]
pub(super) use undo::run as undo;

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
