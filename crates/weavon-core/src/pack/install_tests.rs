use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{self, Read};

use serde_json::json;

use super::test_support::{data_pack, index_json, name, verified_index};
use super::{InstallOutcome, PackError, PackLimits, PackName, PackStore, install_pack};
use crate::byte_source::{ByteSource, SliceSource};
use crate::revision::Sha256Digest;

#[derive(Default)]
struct MemoryPackStore {
    files: RefCell<BTreeMap<String, Vec<u8>>>,
}

impl MemoryPackStore {
    fn file(&self, path: &str) -> Option<Vec<u8>> {
        self.files.borrow().get(path).cloned()
    }

    fn put(&self, path: &str, bytes: &[u8]) {
        self.files
            .borrow_mut()
            .insert(path.to_owned(), bytes.to_vec());
    }
}

impl PackStore for MemoryPackStore {
    fn open_installed(&self, name: &PackName) -> io::Result<Option<Box<dyn ByteSource>>> {
        Ok(self
            .file(&format!("{name}.wvpk"))
            .map(|bytes| Box::new(SliceSource(bytes)) as Box<dyn ByteSource>))
    }

    fn remove_tmp(&self, name: &PackName) -> io::Result<()> {
        self.files.borrow_mut().remove(&format!("{name}.wvpk.tmp"));
        Ok(())
    }

    fn write_tmp(
        &self,
        name: &PackName,
        download: &mut dyn Read,
    ) -> io::Result<Box<dyn ByteSource>> {
        let path = format!("{name}.wvpk.tmp");
        if self.file(&path).is_some() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let mut bytes = Vec::new();
        download.read_to_end(&mut bytes)?;
        self.put(&path, &bytes);
        Ok(Box::new(SliceSource(bytes)))
    }

    fn commit_tmp(&self, name: &PackName) -> io::Result<()> {
        let mut files = self.files.borrow_mut();
        let bytes = files
            .remove(&format!("{name}.wvpk.tmp"))
            .ok_or(io::ErrorKind::NotFound)?;
        files.insert(format!("{name}.wvpk"), bytes);
        Ok(())
    }
}

#[test]
fn a_fresh_install_writes_the_pack_and_leaves_no_tmp_file() {
    let store = MemoryPackStore::default();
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
    assert!(
        matches!(&outcome, InstallOutcome::Installed(verified) if verified.pack_sha256() == Sha256Digest::of(&pack))
    );
    assert_eq!(store.file("fonts.wvpk"), Some(pack));
    assert_eq!(store.file("fonts.wvpk.tmp"), None);
}

#[test]
fn a_second_install_with_the_same_sha256_does_nothing() {
    let store = MemoryPackStore::default();
    let pack = data_pack("fonts", &[("a.txt", b"alpha")]);
    let index = verified_index(&index_json(1, &[("fonts", &pack)]));
    let limits = PackLimits::default();
    install_pack(
        &store,
        &index,
        &name("fonts"),
        &mut pack.as_slice(),
        &limits,
    )
    .unwrap();
    store.put("fonts.wvpk.tmp", b"stale");
    let mut unread = io::repeat(0).take(10);
    let outcome = install_pack(&store, &index, &name("fonts"), &mut unread, &limits).unwrap();
    assert!(matches!(outcome, InstallOutcome::AlreadyInstalled(_)));
    assert_eq!(unread.limit(), 10);
    assert_eq!(store.file("fonts.wvpk"), Some(pack));
    assert_eq!(store.file("fonts.wvpk.tmp"), None);
}

#[test]
fn a_tmp_file_from_a_stopped_run_is_replaced() {
    let store = MemoryPackStore::default();
    store.put("fonts.wvpk.tmp", b"WVPK and half of a download");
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
    assert_eq!(store.file("fonts.wvpk"), Some(pack));
    assert_eq!(store.file("fonts.wvpk.tmp"), None);
}

#[test]
fn a_failed_download_keeps_the_installed_pack_and_deletes_the_tmp_file() {
    let store = MemoryPackStore::default();
    let old = data_pack("fonts", &[("a.txt", b"alpha")]);
    let limits = PackLimits::default();
    let old_index = verified_index(&index_json(1, &[("fonts", &old)]));
    install_pack(
        &store,
        &old_index,
        &name("fonts"),
        &mut old.as_slice(),
        &limits,
    )
    .unwrap();

    let new = data_pack("fonts", &[("a.txt", b"bravo")]);
    let index = verified_index(&index_json(2, &[("fonts", &new)]));
    let mut tampered = new.clone();
    *tampered.last_mut().unwrap() ^= 1;
    let longer = [new.as_slice(), b"extra"].concat();
    let failed = |mut download: &[u8]| {
        let error =
            install_pack(&store, &index, &name("fonts"), &mut download, &limits).unwrap_err();
        assert_eq!(store.file("fonts.wvpk"), Some(old.clone()));
        assert_eq!(store.file("fonts.wvpk.tmp"), None);
        error
    };
    let error = failed(&tampered);
    assert!(
        matches!(error, PackError::PackHashMismatch { .. }),
        "{error:?}"
    );
    let error = failed(&new[..new.len() - 1]);
    assert!(matches!(error, PackError::SizeMismatch { .. }), "{error:?}");
    let error = failed(&longer);
    assert!(
        matches!(error, PackError::SizeMismatch { actual, expected } if actual == expected + 1),
        "{error:?}"
    );
    let outcome =
        install_pack(&store, &index, &name("fonts"), &mut new.as_slice(), &limits).unwrap();
    assert!(matches!(outcome, InstallOutcome::Installed(_)));
    assert_eq!(store.file("fonts.wvpk"), Some(new));
}

#[test]
fn a_revoked_pack_or_a_pack_missing_from_the_index_is_not_installed() {
    let store = MemoryPackStore::default();
    let pack = data_pack("fonts", &[("a.txt", b"alpha")]);
    let limits = PackLimits::default();
    let mut index = index_json(1, &[("fonts", &pack)]);
    index["revoked_packs"] = json!([Sha256Digest::of(&pack).to_string()]);
    let index = verified_index(&index);
    let error = install_pack(
        &store,
        &index,
        &name("fonts"),
        &mut pack.as_slice(),
        &limits,
    )
    .unwrap_err();
    assert!(matches!(error, PackError::RevokedPack(_)));
    let error = install_pack(
        &store,
        &index,
        &name("other"),
        &mut pack.as_slice(),
        &limits,
    )
    .unwrap_err();
    assert!(matches!(error, PackError::UnknownPack(pack) if pack == "other"));
    assert!(store.files.borrow().is_empty());
}

#[test]
fn a_revoked_installed_pack_is_replaced_by_the_new_pack_of_the_index() {
    let store = MemoryPackStore::default();
    let old = data_pack("fonts", &[("a.txt", b"alpha")]);
    let limits = PackLimits::default();
    install_pack(
        &store,
        &verified_index(&index_json(1, &[("fonts", &old)])),
        &name("fonts"),
        &mut old.as_slice(),
        &limits,
    )
    .unwrap();
    let new = data_pack("fonts", &[("a.txt", b"bravo")]);
    let mut index = index_json(2, &[("fonts", &new)]);
    index["revoked_packs"] = json!([Sha256Digest::of(&old).to_string()]);
    let outcome = install_pack(
        &store,
        &verified_index(&index),
        &name("fonts"),
        &mut new.as_slice(),
        &limits,
    )
    .unwrap();
    assert!(matches!(outcome, InstallOutcome::Installed(_)));
    assert_eq!(store.file("fonts.wvpk"), Some(new));
}
