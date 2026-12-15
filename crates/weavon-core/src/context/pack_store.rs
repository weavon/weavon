#![expect(
    clippy::disallowed_methods,
    reason = "`FsPackStore` is the native file system adapter of the pack store and writes, renames and deletes the files of its folder"
)]

use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::path::PathBuf;

use super::file_source::FileByteSource;
use crate::byte_source::ByteSource;
use crate::pack::{PackName, PackStore};

/// A pack folder on the native file system. It keeps the pack `NAME` in
/// the file `NAME.wvpk` and a download in `NAME.wvpk.tmp`, and renames the
/// download in one atomic step, by rule 12 of
/// `docs/adr/0013-pack-signatures.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsPackStore {
    dir: PathBuf,
}

impl FsPackStore {
    /// Returns the store of the folder `dir`. The first download makes the
    /// folder when it does not exist.
    pub fn new(dir: impl Into<PathBuf>) -> FsPackStore {
        FsPackStore { dir: dir.into() }
    }

    /// Returns the path of the installed pack `name`.
    pub fn pack_path(&self, name: &PackName) -> PathBuf {
        self.dir.join(format!("{name}.wvpk"))
    }

    fn tmp_path(&self, name: &PackName) -> PathBuf {
        self.dir.join(format!("{name}.wvpk.tmp"))
    }
}

impl PackStore for FsPackStore {
    fn open_installed(&self, name: &PackName) -> io::Result<Option<Box<dyn ByteSource>>> {
        match FileByteSource::open(&self.pack_path(name)) {
            Ok(source) => Ok(Some(Box::new(source))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn remove_tmp(&self, name: &PackName) -> io::Result<()> {
        match fs::remove_file(self.tmp_path(name)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn write_tmp(
        &self,
        name: &PackName,
        download: &mut dyn Read,
    ) -> io::Result<Box<dyn ByteSource>> {
        fs::create_dir_all(&self.dir)?;
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(self.tmp_path(name))?;
        io::copy(download, &mut file)?;
        file.sync_all()?;
        Ok(Box::new(FileByteSource::from_file(file)?))
    }

    fn commit_tmp(&self, name: &PackName) -> io::Result<()> {
        fs::rename(self.tmp_path(name), self.pack_path(name))
    }
}

#[cfg(test)]
mod tests {
    use super::FsPackStore;
    use crate::pack::test_support::{data_pack, index_json, name, verified_index};
    use crate::pack::{InstallOutcome, PackError, PackLimits, install_pack};
    use std::path::PathBuf;

    fn temp_dir(test: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("weavon-pack-store-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn an_install_writes_the_pack_and_a_second_install_does_nothing() {
        let dir = temp_dir("repeat");
        let store = FsPackStore::new(dir.join("packs"));
        let pack = data_pack("fonts", &[("a.txt", b"alpha")]);
        let index = verified_index(&index_json(1, &[("fonts", &pack)]));
        let limits = PackLimits::default();

        let first = install_pack(
            &store,
            &index,
            &name("fonts"),
            &mut pack.as_slice(),
            &limits,
        )
        .unwrap();
        assert!(matches!(first, InstallOutcome::Installed(_)));
        assert_eq!(
            std::fs::read(store.pack_path(&name("fonts"))).unwrap(),
            pack
        );

        std::fs::write(dir.join("packs/fonts.wvpk.tmp"), b"stale").unwrap();
        let second = install_pack(
            &store,
            &index,
            &name("fonts"),
            &mut &b"never read"[..],
            &limits,
        )
        .unwrap();
        assert!(matches!(second, InstallOutcome::AlreadyInstalled(_)));
        assert_eq!(second.pack(), first.pack());
        assert!(!dir.join("packs/fonts.wvpk.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_install_replaces_a_corrupt_tmp_file_from_an_earlier_run() {
        let dir = temp_dir("crash");
        let store = FsPackStore::new(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fonts.wvpk.tmp"), b"WVPK half a download").unwrap();
        let pack = data_pack("fonts", &[("a.txt", b"alpha")]);
        let index = verified_index(&index_json(1, &[("fonts", &pack)]));

        let outcome = install_pack(
            &store,
            &index,
            &name("fonts"),
            &mut pack.as_slice(),
            &PackLimits::default(),
        )
        .unwrap();
        assert!(matches!(outcome, InstallOutcome::Installed(_)));
        assert_eq!(std::fs::read(dir.join("fonts.wvpk")).unwrap(), pack);
        assert!(!dir.join("fonts.wvpk.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_tampered_download_leaves_the_installed_pack_and_no_tmp_file() {
        let dir = temp_dir("tampered");
        let store = FsPackStore::new(&dir);
        let old = data_pack("fonts", &[("a.txt", b"alpha")]);
        let old_index = verified_index(&index_json(1, &[("fonts", &old)]));
        install_pack(
            &store,
            &old_index,
            &name("fonts"),
            &mut old.as_slice(),
            &PackLimits::default(),
        )
        .unwrap();

        let new = data_pack("fonts", &[("a.txt", b"bravo")]);
        let new_index = verified_index(&index_json(2, &[("fonts", &new)]));
        let mut tampered = new.clone();
        *tampered.last_mut().unwrap() ^= 1;
        let error = install_pack(
            &store,
            &new_index,
            &name("fonts"),
            &mut tampered.as_slice(),
            &PackLimits::default(),
        )
        .unwrap_err();
        assert!(
            matches!(error, PackError::PackHashMismatch { .. }),
            "{error:?}"
        );
        assert_eq!(std::fs::read(dir.join("fonts.wvpk")).unwrap(), old);
        assert!(!dir.join("fonts.wvpk.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
