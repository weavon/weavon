use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

use super::test_support::{
    CountingByteSource, KEY_ID, data_pack, index_json, name, signer, verified_index,
};
use super::wvpk::FRAME_LEN;
use super::{
    PACK_DOMAIN, PackBuilder, PackError, PackIndex, PackKind, PackLimits, PluginDescriptor,
    READ_CHUNK, SigningKey, UnverifiedPack, unverified_plugin_descriptor, verify_pack,
};
use crate::byte_source::{BoundedByteSource, ByteSource, SliceSource};
use crate::revision::Sha256Digest;

const RAW_MANIFEST_LEN: usize = 4096;
const RAW_PAYLOAD_START: u64 = FRAME_LEN + RAW_MANIFEST_LEN as u64;

fn raw_pack(manifest: &Value, payload: &[u8], key: &SigningKey) -> Vec<u8> {
    raw_text_pack(&manifest.to_string(), payload, key)
}

fn raw_text_pack(manifest: &str, payload: &[u8], key: &SigningKey) -> Vec<u8> {
    let mut json = manifest.as_bytes().to_vec();
    assert!(json.len() <= RAW_MANIFEST_LEN);
    json.resize(RAW_MANIFEST_LEN, b' ');
    framed(&json, payload, key)
}

fn framed(manifest: &[u8], payload: &[u8], key: &SigningKey) -> Vec<u8> {
    let mut pack = b"WVPK".to_vec();
    pack.extend_from_slice(&1u16.to_le_bytes());
    pack.extend_from_slice(&u32::try_from(manifest.len()).unwrap().to_le_bytes());
    pack.extend_from_slice(manifest);
    pack.extend_from_slice(&key.sign_with_domain(PACK_DOMAIN, manifest).to_bytes());
    pack.extend_from_slice(payload);
    pack
}

fn entry(path: &str, payload_offset: u64, bytes: &[u8], licence: &str) -> Value {
    json!({
        "path": path,
        "offset": RAW_PAYLOAD_START + payload_offset,
        "size": bytes.len(),
        "sha256": Sha256Digest::of(bytes).to_string(),
        "licence": licence,
        "notice": "",
    })
}

fn manifest(kind: &str, files: Vec<Value>) -> Value {
    json!({"name": "fonts", "version": "1.0.0", "kind": kind, "key_id": KEY_ID, "files": files})
}

fn empty_index() -> PackIndex {
    verified_index(&index_json(1, &[]))
}

fn check(pack: &[u8]) -> Result<super::VerifiedPack, PackError> {
    verify_pack(
        &SliceSource(pack),
        &empty_index(),
        None,
        &PackLimits::default(),
    )
}

#[test]
fn a_built_pack_passes_and_reads_each_file() {
    let pack = data_pack(
        "fonts",
        &[("a.txt", b"alpha"), ("dir/b.bin", b"\x00\x01\x02")],
    );
    let index = verified_index(&index_json(4, &[("fonts", &pack)]));
    let source = SliceSource(pack.as_slice());
    let verified = verify_pack(
        &source,
        &index,
        index.pack(&name("fonts")),
        &PackLimits::default(),
    )
    .unwrap();
    let manifest = verified.manifest();
    assert_eq!(manifest.name, name("fonts"));
    assert_eq!(manifest.kind, PackKind::Data);
    assert_eq!(manifest.key_id, KEY_ID);
    assert_eq!(manifest.target, None);
    assert_eq!(verified.pack_sha256(), Sha256Digest::of(&pack));
    assert_eq!(verified.pack_size(), pack.len() as u64);
    let b = verified.file_entry("dir/b.bin").unwrap();
    assert_eq!(b.offset + b.size, pack.len() as u64);
    assert_eq!(verified.read_file(&source, "a.txt", 64).unwrap(), b"alpha");
    assert_eq!(
        verified.read_file(&source, "dir/b.bin", 3).unwrap(),
        b"\x00\x01\x02"
    );
    assert!(matches!(
        verified.read_file(&source, "dir/b.bin", 2),
        Err(PackError::FileTooLarge {
            size: 3,
            limit: 2,
            ..
        })
    ));
    assert!(matches!(
        verified.read_file(&source, "c", 9),
        Err(PackError::NoSuchFile(_))
    ));
}

#[test]
fn a_read_after_the_check_finds_a_changed_file() {
    let pack = data_pack("fonts", &[("a.txt", b"alpha")]);
    let verified = check(&pack).unwrap();
    let mut changed = pack.clone();
    *changed.last_mut().unwrap() = b'A';
    let result = verified.read_file(&SliceSource(changed.as_slice()), "a.txt", 64);
    assert!(matches!(result, Err(PackError::FileHashMismatch(_))));
    let shorter = &pack[..pack.len() - 1];
    let result = verified.read_file(&SliceSource(shorter), "a.txt", 64);
    assert!(matches!(result, Err(PackError::SizeMismatch { .. })));
}

#[test]
fn a_copy_of_a_file_has_bounded_writes_and_the_checks_of_a_read() {
    struct Pieces(Vec<u8>, usize);
    impl std::io::Write for Pieces {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.extend_from_slice(bytes);
            self.1 = self.1.max(bytes.len());
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let big: Vec<u8> = (0..3 * READ_CHUNK + 7).map(|at| at as u8).collect();
    let mut pack = data_pack("fonts", &[("a.txt", b"alpha"), ("big.bin", &big)]);
    let verified = check(&pack).unwrap();
    let copy = |pack: &[u8], path: &str| {
        let mut out = Pieces(Vec::new(), 0);
        verified
            .copy_file(&SliceSource(pack), path, &mut out)
            .map(|()| out)
    };
    let copied = copy(&pack, "big.bin").unwrap();
    assert_eq!((copied.0 == big, copied.1), (true, READ_CHUNK));
    assert!(matches!(
        copy(&pack, "none").err(),
        Some(PackError::NoSuchFile(_))
    ));
    assert!(matches!(
        copy(&pack[1..], "a.txt").err(),
        Some(PackError::SizeMismatch { .. })
    ));
    *pack.last_mut().unwrap() ^= 1;
    assert!(matches!(
        copy(&pack, "big.bin").err(),
        Some(PackError::FileHashMismatch(_))
    ));
}

#[test]
fn the_unverified_descriptor_names_the_formats_of_a_changed_pack() {
    let json = br#"{"abi":"weavon-plugin-1","output":"pandoc-json","formats":[{"name":"a","extensions":["b"],"module":"a.wasm"}]}"#;
    let limits = PackLimits::default();
    let read = |pack: &[u8]| unverified_plugin_descriptor(&SliceSource(pack), &limits);
    let mut pack = data_pack("fonts", &[("plugin.json", json), ("a.wasm", b"module")]);
    *pack.last_mut().unwrap() ^= 1;
    assert!(check(&pack).is_err());
    assert_eq!(read(&pack).unwrap().formats()[0].extensions(), ["b"]);

    let large = vec![b' '; PluginDescriptor::MAX_BYTES + 1];
    for bad in [
        data_pack("fonts", &[("a.txt", b"alpha")]),
        data_pack("fonts", &[("plugin.json", &large)]),
        pack[..pack.len() - json.len()].to_vec(),
        pack[..20].to_vec(),
        Vec::new(),
    ] {
        assert!(read(&bad).is_err());
    }
}

#[test]
fn the_builder_gives_the_same_bytes_for_the_same_input() {
    let files: &[(&str, &[u8])] = &[("a", b"1"), ("b", &[7; 300])];
    assert_eq!(data_pack("fonts", files), data_pack("fonts", files));
    assert_ne!(data_pack("fonts", files), data_pack("fonts", &files[..1]));
}

#[test]
fn the_header_checks_come_first() {
    let pack = data_pack("fonts", &[("a.txt", b"alpha")]);
    let mut bad_magic = pack.clone();
    bad_magic[0] = b'X';
    assert!(matches!(check(&bad_magic), Err(PackError::BadMagic)));
    let mut version_two = pack.clone();
    version_two[4] = 2;
    assert!(matches!(
        check(&version_two),
        Err(PackError::UnsupportedVersion(2))
    ));
    assert!(matches!(check(&pack[..9]), Err(PackError::Truncated)));
    assert!(matches!(check(&pack[..80]), Err(PackError::Truncated)));
}

#[test]
fn an_oversized_manifest_fails_after_a_read_of_the_header_only() {
    let mut pack = data_pack("fonts", &[("a.txt", b"alpha")]);
    let limits = PackLimits::default();
    let too_long = u32::try_from(limits.max_manifest_bytes + 1).unwrap();
    pack[6..10].copy_from_slice(&too_long.to_le_bytes());
    pack.resize(too_long as usize + 200, 0);
    let source = CountingByteSource::new(SliceSource(pack));
    let result = verify_pack(&source, &empty_index(), None, &limits);
    assert!(
        matches!(result, Err(PackError::ManifestTooLarge { .. })),
        "{result:?}"
    );
    assert_eq!(source.bytes_read(), 10);
}

#[test]
fn a_changed_manifest_fails_the_signature() {
    let pack = data_pack("fonts", &[("a.txt", b"alpha")]);
    let mut changed = pack.clone();
    let at = pack
        .windows(5)
        .position(|window| window == b"1.0.0")
        .unwrap();
    changed[at + 4] = b'1';
    assert!(matches!(check(&changed), Err(PackError::BadSignature)));
    let other_signer = raw_pack(
        &manifest("data", vec![]),
        b"",
        &SigningKey::from_seed([8; 32]),
    );
    assert!(matches!(check(&other_signer), Err(PackError::BadSignature)));
}

#[test]
fn a_pack_with_one_changed_byte_or_a_missing_end_is_never_verified() {
    let pack = data_pack("fonts", &[("a.txt", b"alpha")]);
    let index = empty_index();
    let verifies = |bytes: &[u8]| {
        UnverifiedPack::new(&SliceSource(bytes))
            .verify(&index, None, &PackLimits::default())
            .is_ok()
    };
    assert!(verifies(&pack));
    for at in 0..pack.len() {
        let mut changed = pack.clone();
        changed[at] ^= 1;
        assert!(!verifies(&changed), "changed byte {at}");
        assert!(!verifies(&pack[..at]), "cut at byte {at}");
    }
}

#[test]
fn a_changed_payload_byte_fails_the_file_sha256_or_the_index_sha256() {
    let pack = data_pack("fonts", &[("a.txt", b"alpha")]);
    let mut changed = pack.clone();
    *changed.last_mut().unwrap() ^= 0x20;
    assert!(matches!(check(&changed), Err(PackError::FileHashMismatch(path)) if path == "a.txt"));
    let index = verified_index(&index_json(1, &[("fonts", &pack)]));
    let entry = index.pack(&name("fonts"));
    let result = verify_pack(
        &SliceSource(changed.as_slice()),
        &index,
        entry,
        &PackLimits::default(),
    );
    assert!(matches!(result, Err(PackError::PackHashMismatch { .. })));
    let longer = [pack.as_slice(), b"x"].concat();
    let result = verify_pack(
        &SliceSource(longer.as_slice()),
        &index,
        entry,
        &PackLimits::default(),
    );
    assert!(matches!(result, Err(PackError::SizeMismatch { .. })));
}

#[test]
fn a_revoked_or_unknown_key_fails_before_the_signature() {
    let pack = data_pack("fonts", &[("a.txt", b"alpha")]);
    let mut revoked = index_json(1, &[]);
    revoked["revoked_keys"] = json!([KEY_ID]);
    let result = verify_pack(
        &SliceSource(pack.as_slice()),
        &verified_index(&revoked),
        None,
        &PackLimits::default(),
    );
    assert!(matches!(result, Err(PackError::RevokedKey(key)) if key == KEY_ID));
    let mut unknown = index_json(1, &[]);
    unknown["keys"] = json!([]);
    let result = verify_pack(
        &SliceSource(pack.as_slice()),
        &verified_index(&unknown),
        None,
        &PackLimits::default(),
    );
    assert!(matches!(result, Err(PackError::UnknownKey(key)) if key == KEY_ID));
}

#[test]
fn a_revoked_pack_fails_to_load() {
    let pack = data_pack("fonts", &[("a.txt", b"alpha")]);
    let mut index = index_json(1, &[]);
    index["revoked_packs"] = json!([Sha256Digest::of(&pack).to_string()]);
    let result = verify_pack(
        &SliceSource(pack.as_slice()),
        &verified_index(&index),
        None,
        &PackLimits::default(),
    );
    assert!(matches!(result, Err(PackError::RevokedPack(sha)) if sha == Sha256Digest::of(&pack)));
}

#[test]
fn files_must_lie_after_the_signature_inside_the_pack_and_apart() {
    let payload = b"abcdef";
    let cases = [
        (
            vec![entry("a", 0, b"abc", "MIT"), entry("b", 2, b"cde", "MIT")],
            "overlap",
        ),
        (
            vec![entry("a", 0, b"abcdef", "MIT"), entry("b", 5, b"f", "MIT")],
            "overlap",
        ),
        (
            vec![entry("a", 3, b"def", "MIT"), entry("b", 0, b"abcd", "MIT")],
            "overlap",
        ),
    ];
    for (files, what) in cases {
        let result = check(&raw_pack(&manifest("data", files), payload, &signer()));
        assert!(
            matches!(result, Err(PackError::OverlappingFiles { .. })),
            "{what} {result:?}"
        );
    }
    let mut before = entry("a", 0, b"abc", "MIT");
    before["offset"] = json!(RAW_PAYLOAD_START - 1);
    let past_end = entry("a", 4, b"efg", "MIT");
    for file in [before, past_end] {
        let result = check(&raw_pack(&manifest("data", vec![file]), payload, &signer()));
        assert!(
            matches!(result, Err(PackError::FileOutOfRange(_))),
            "{result:?}"
        );
    }
    let mut huge = entry("a", 0, b"abc", "MIT");
    huge["size"] = json!(u64::MAX);
    let result = check(&raw_pack(&manifest("data", vec![huge]), payload, &signer()));
    assert!(
        matches!(
            result,
            Err(PackError::TooLarge {
                total: u64::MAX,
                ..
            })
        ),
        "{result:?}"
    );
    let touching = vec![
        entry("a", 0, b"abc", "MIT"),
        entry("b", 3, b"def", "MIT"),
        entry("c", 6, b"", "MIT"),
    ];
    check(&raw_pack(&manifest("data", touching), payload, &signer())).unwrap();
}

#[test]
fn an_unsafe_or_repeated_path_fails() {
    for path in [
        "../a",
        "/abs",
        "a\\b",
        "a/../b",
        "a//b",
        "C:a",
        "",
        "CON",
        "a/nul.txt",
        "a/b.",
        "a/b ",
    ] {
        let files = vec![entry(path, 0, b"x", "MIT")];
        let result = check(&raw_pack(&manifest("data", files), b"x", &signer()));
        assert!(
            matches!(result, Err(PackError::InvalidPath(_))),
            "{path:?} {result:?}"
        );
    }
    let files = vec![entry("a", 0, b"x", "MIT"), entry("a", 1, b"y", "MIT")];
    let result = check(&raw_pack(&manifest("data", files), b"xy", &signer()));
    assert!(
        matches!(result, Err(PackError::InvalidManifest(_))),
        "{result:?}"
    );
}

#[test]
fn a_copyleft_or_unknown_licence_fails() {
    for licence in [
        "GPL-3.0-only",
        "AGPL-3.0-or-later",
        "MIT OR GPL-2.0-only",
        "LicenseRef-Proprietary",
        "",
    ] {
        let files = vec![entry("a", 0, b"x", licence)];
        let result = check(&raw_pack(&manifest("data", files), b"x", &signer()));
        assert!(
            matches!(result, Err(PackError::LicenceRefused { .. })),
            "{licence:?} {result:?}"
        );
    }
}

#[test]
fn only_an_executable_pack_has_a_target() {
    let result = check(&raw_pack(&manifest("executable", vec![]), b"", &signer()));
    assert!(matches!(
        result,
        Err(PackError::InvalidTarget(PackKind::Executable))
    ));
    for kind in ["data", "wasm"] {
        let mut with_target = manifest(kind, vec![]);
        with_target["target"] = json!("x86_64-unknown-linux-gnu");
        let result = check(&raw_pack(&with_target, b"", &signer()));
        assert!(matches!(result, Err(PackError::InvalidTarget(_))), "{kind}");
    }
    for target in [
        "x",
        "linux-gnu",
        "a-b-c-d-e",
        "x86_64--linux",
        "x86_64-unknown-linux/gnu",
    ] {
        let mut executable = manifest("executable", vec![]);
        executable["target"] = json!(target);
        let result = check(&raw_pack(&executable, b"", &signer()));
        assert!(
            matches!(result, Err(PackError::InvalidTarget(_))),
            "{target}"
        );
    }
    let mut executable = manifest("executable", vec![]);
    executable["target"] = json!("aarch64-apple-darwin");
    let verified = check(&raw_pack(&executable, b"", &signer())).unwrap();
    assert_eq!(
        verified.manifest().target.as_deref(),
        Some("aarch64-apple-darwin")
    );
}

#[test]
fn a_manifest_with_a_schema_error_fails() {
    let mut unknown_kind = manifest("data", vec![]);
    unknown_kind["kind"] = json!("library");
    let mut negative = manifest("data", vec![entry("a", 0, b"x", "MIT")]);
    negative["files"][0]["size"] = json!(-1);
    let mut no_notice = manifest("data", vec![entry("a", 0, b"x", "MIT")]);
    no_notice["files"][0]
        .as_object_mut()
        .unwrap()
        .remove("notice");
    let mut bad_name = manifest("data", vec![]);
    bad_name["name"] = json!("../fonts");
    for (value, payload) in [
        (unknown_kind, &b""[..]),
        (negative, b"x"),
        (no_notice, b"x"),
        (bad_name, b""),
    ] {
        let result = check(&raw_pack(&value, payload, &signer()));
        assert!(
            matches!(
                result,
                Err(PackError::InvalidManifest(_) | PackError::InvalidName(_))
            ),
            "{result:?}"
        );
    }
    let fields =
        format!(r#""name":"fonts","version":"1","kind":"data","key_id":"{KEY_ID}","files":[]"#);
    for text in [
        format!(r#"{{{fields},"kind":"wasm"}}"#),
        format!("{{{fields}}} x"),
    ] {
        let result = check(&raw_text_pack(&text, b"", &signer()));
        assert!(
            matches!(result, Err(PackError::InvalidManifest(_))),
            "{text} {result:?}"
        );
    }
}

#[test]
fn the_count_and_the_total_size_of_the_files_have_limits() {
    let pack = data_pack("fonts", &[("a", b"12345"), ("b", b"678")]);
    let limits = PackLimits {
        max_files: 1,
        ..PackLimits::default()
    };
    let result = verify_pack(&SliceSource(pack.as_slice()), &empty_index(), None, &limits);
    assert!(matches!(
        result,
        Err(PackError::TooManyFiles { count: 2, limit: 1 })
    ));
    let limits = PackLimits {
        max_total_bytes: 7,
        ..PackLimits::default()
    };
    let result = verify_pack(&SliceSource(pack.as_slice()), &empty_index(), None, &limits);
    assert!(matches!(
        result,
        Err(PackError::TooLarge { total: 8, limit: 7 })
    ));
}

#[test]
fn the_builder_refuses_a_manifest_that_the_check_refuses() {
    let file = SliceSource(&b"x"[..]);
    let cases = [
        PackBuilder::new(name("p"), "1", PackKind::Data, KEY_ID).file("../x", "MIT", "", &file),
        PackBuilder::new(name("p"), "1", PackKind::Data, KEY_ID).file(
            "x",
            "GPL-3.0-only",
            "",
            &file,
        ),
        PackBuilder::new(name("p"), "1", PackKind::Executable, KEY_ID),
        PackBuilder::new(name("p"), "1", PackKind::Wasm, KEY_ID).target("wasm32-unknown-unknown"),
        PackBuilder::new(name("p"), "", PackKind::Data, KEY_ID),
    ];
    for builder in cases {
        let mut out = Vec::new();
        assert!(builder.write_to(&signer(), &mut out).is_err());
        assert!(out.is_empty());
    }
}

#[test]
fn a_large_pack_streams_in_bounded_reads() {
    let big: Vec<u8> = (0..3_000_000u32).map(|n| (n % 251) as u8).collect();
    let small = vec![9u8; 70_000];
    let pack = data_pack("big", &[("big.bin", &big), ("small.bin", &small)]);
    let manifest_len = u64::from(u32::from_le_bytes(pack[6..10].try_into().unwrap()));
    let needed = 10 + manifest_len + 64 + pack.len() as u64 + (big.len() + small.len()) as u64;
    let source =
        CountingByteSource::new(BoundedByteSource::new(SliceSource(pack.as_slice()), needed));
    let verified = verify_pack(&source, &empty_index(), None, &PackLimits::default()).unwrap();
    assert_eq!(verified.manifest().files.len(), 2);
    assert_eq!(source.bytes_read(), needed);
    assert!(
        source.largest_read() <= READ_CHUNK,
        "{}",
        source.largest_read()
    );
    let short = BoundedByteSource::new(SliceSource(pack.as_slice()), needed - 1);
    let result = verify_pack(&short, &empty_index(), None, &PackLimits::default());
    assert!(matches!(result, Err(PackError::Io(_))));
}

#[test]
fn each_error_has_its_stable_code() {
    let cases = [
        (PackError::BadMagic, "E_PACK_FORMAT"),
        (PackError::BadSignature, "E_PACK_SIGNATURE"),
        (PackError::RevokedKey("k".into()), "E_PACK_REVOKED"),
        (
            PackError::RevokedPack(Sha256Digest::of(b"")),
            "E_PACK_REVOKED",
        ),
        (
            PackError::RollbackDetected {
                previous: 5,
                received: 4,
            },
            "E_PACK_ROLLBACK",
        ),
        (PackError::UnknownKey("k".into()), "E_PACK_UNKNOWN_KEY"),
        (
            PackError::LicenceRefused {
                path: "a".into(),
                licence: "GPL-3.0-only".into(),
            },
            "E_PACK_LICENCE",
        ),
        (PackError::FileHashMismatch("a".into()), "E_PACK_HASH"),
        (
            PackError::TooManyFiles { count: 2, limit: 1 },
            "E_PACK_LIMIT",
        ),
        (PackError::UnknownPack("p".into()), "E_PACK_NOT_FOUND"),
        (PackError::InvalidIndex("x".into()), "E_PACK_INDEX"),
        (PackError::Io(std::io::ErrorKind::NotFound.into()), "E_IO"),
    ];
    for (error, code) in cases {
        let entry = error.to_diagnostic_entry();
        assert_eq!(entry.diagnostic().code, code);
        assert_eq!(entry.diagnostic().message, error.to_string());
    }
}

#[test]
fn a_byte_after_a_revoked_pack_does_not_hide_the_pack() {
    let pack = data_pack("fonts", &[("a.txt", b"alpha")]);
    let mut index = index_json(1, &[]);
    index["revoked_packs"] = json!([Sha256Digest::of(&pack).to_string()]);
    let index = verified_index(&index);
    let longer = [pack.as_slice(), &[0]].concat();
    let result = verify_pack(
        &SliceSource(longer.as_slice()),
        &index,
        None,
        &PackLimits::default(),
    );
    assert!(
        matches!(result, Err(PackError::InvalidManifest(_))),
        "{result:?}"
    );
}

#[test]
fn each_byte_after_the_signature_belongs_to_a_file() {
    let cases = [
        (
            vec![entry("a", 1, b"a", "MIT")],
            &b"xa"[..],
            "a gap before the first file",
        ),
        (
            vec![entry("a", 0, b"a", "MIT"), entry("b", 2, b"b", "MIT")],
            b"axb",
            "a gap between two files",
        ),
        (
            vec![entry("a", 0, b"a", "MIT")],
            b"ax",
            "a byte after the last file",
        ),
        (vec![], b"x", "a byte and no file"),
    ];
    for (files, payload, what) in cases {
        let result = check(&raw_pack(&manifest("data", files), payload, &signer()));
        assert!(
            matches!(result, Err(PackError::InvalidManifest(_))),
            "{what}: {result:?}"
        );
    }
    let empty_files = vec![
        entry("a", 0, b"", "MIT"),
        entry("b", 0, b"ab", "MIT"),
        entry("c", 2, b"", "MIT"),
    ];
    check(&raw_pack(&manifest("data", empty_files), b"ab", &signer())).unwrap();
}

#[test]
fn an_unsigned_manifest_gets_no_json_parse_before_the_signature_check() {
    let mut bomb = format!(r#"{{"key_id":"{KEY_ID}","x":["#);
    bomb.push_str(&"0,".repeat(2 << 20));
    bomb.push_str(r#"0],"x":0}"#);
    let unsigned = framed(bomb.as_bytes(), b"", &SigningKey::from_seed([8; 32]));
    let result = check(&unsigned);
    assert!(matches!(result, Err(PackError::BadSignature)), "{result:?}");
}

#[test]
fn a_signed_manifest_has_a_limit_of_json_values_from_the_file_limit() {
    let mut text = manifest("data", vec![]);
    text["x"] = json!(vec![0; 200]);
    let pack = raw_pack(&text, b"", &signer());
    let limits = PackLimits {
        max_files: 1,
        ..PackLimits::default()
    };
    let result = verify_pack(&SliceSource(pack.as_slice()), &empty_index(), None, &limits);
    assert!(
        matches!(result, Err(PackError::InvalidManifest(_))),
        "{result:?}"
    );
    check(&pack).unwrap();
}

#[test]
fn the_key_id_comes_from_the_top_level_object_with_its_escapes_decoded() {
    let text = |key_id: &str| {
        format!(r#"{{"name":"fonts","version":"1","kind":"data",{key_id},"files":[]}}"#)
    };
    for key_id in [
        format!(r#""meta":{{"key_id":"other","list":[{{"key_id":7}}]}},"key_id":"{KEY_ID}""#),
        format!(r#""\u006bey_id":"{KEY_ID}""#),
        r#""key_id":"\u0073igner-a""#.to_owned(),
    ] {
        let verified = check(&raw_text_pack(&text(&key_id), b"", &signer()))
            .unwrap_or_else(|error| panic!("{key_id}: {error:?}"));
        assert_eq!(verified.manifest().key_id, KEY_ID);
    }
}

#[test]
fn a_repeated_missing_or_non_string_key_id_fails_before_the_signature_check() {
    let other_key = SigningKey::from_seed([8; 32]);
    for (text, what) in [
        (
            format!(r#"{{"key_id":"{KEY_ID}","\u006bey_id":"{KEY_ID}","files":[]}}"#),
            "a plain and an escaped key_id",
        ),
        (r#"{"files":[]}"#.to_owned(), "no key_id"),
        (r#"{"key_id":7,"files":[]}"#.to_owned(), "a number"),
        (r#"{"key_id":null}"#.to_owned(), "null"),
        (format!(r#"["key_id","{KEY_ID}"]"#), "an array"),
        (
            format!(r#"{{"key_id":"{KEY_ID}","x":[1,]}}"#),
            "a syntax error",
        ),
        (
            format!(r#"{{"key_id":"{KEY_ID}","x":"\ud800"}}"#),
            "a lone surrogate",
        ),
    ] {
        let result = check(&raw_text_pack(&text, b"", &other_key));
        assert!(
            matches!(result, Err(PackError::InvalidManifest(_))),
            "{what}: {result:?}"
        );
    }
}

#[test]
fn the_index_entry_must_name_the_pack_of_the_manifest() {
    let pack = data_pack("fonts", &[("a.txt", b"alpha")]);
    let mut other_version = index_json(1, &[("fonts", &pack)]);
    other_version["packs"][0]["version"] = json!("2.0.0");
    let mut other_kind = index_json(1, &[("fonts", &pack)]);
    other_kind["packs"][0]["kind"] = json!("wasm");
    let other_name = index_json(1, &[("other", &pack)]);
    for (index, listed) in [
        (other_name, "other"),
        (other_version, "fonts"),
        (other_kind, "fonts"),
    ] {
        let index = verified_index(&index);
        let result = verify_pack(
            &SliceSource(pack.as_slice()),
            &index,
            index.pack(&name(listed)),
            &PackLimits::default(),
        );
        assert!(
            matches!(result, Err(PackError::InvalidManifest(_))),
            "{result:?}"
        );
    }
}

#[test]
fn each_pack_kind_has_its_licence_rule() {
    let pack = |kind: &str, licence: &str, notice: &str| {
        let mut file = entry("a", 0, b"x", licence);
        file["notice"] = json!(notice);
        let mut text = manifest(kind, vec![file]);
        if kind == "executable" {
            text["target"] = json!("x86_64-unknown-linux-gnu");
        }
        raw_pack(&text, b"x", &signer())
    };
    let mpl_notice = "This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. The source is at https://example.org/src.";
    for (kind, licence, notice) in [
        ("wasm", "MPL-2.0", mpl_notice),
        ("wasm", "MIT OR MPL-2.0", mpl_notice),
        ("wasm", "MIT", ""),
        ("executable", "BSD-3-Clause", ""),
        ("executable", "Apache-2.0 WITH LLVM-exception", ""),
        (
            "executable",
            "(GPL-2.0-or-later WITH Classpath-exception-2.0) OR MIT",
            "",
        ),
        ("executable", "LicenseRef-Vendor", ""),
    ] {
        check(&pack(kind, licence, notice))
            .unwrap_or_else(|error| panic!("{kind} {licence:?}: {error:?}"));
    }
    for (kind, licence) in [
        ("data", "MPL-2.0"),
        ("data", "GPL-3.0-only"),
        ("wasm", "GPL-3.0-only"),
        ("wasm", "LGPL-2.1-only"),
        ("wasm", "Apache-2.0 WITH LLVM-exception"),
        ("executable", ""),
        ("executable", "NONE"),
        ("executable", "noassertion"),
        ("executable", "MIT AND"),
        ("executable", "MIT WITH"),
        ("executable", "(MIT) WITH LLVM-exception"),
        ("executable", "MIT/BSD"),
    ] {
        let result = check(&pack(kind, licence, mpl_notice));
        assert!(
            matches!(result, Err(PackError::LicenceRefused { .. })),
            "{kind} {licence:?}: {result:?}"
        );
    }
    for notice in ["", "  "] {
        let result = check(&pack("wasm", "MPL-2.0", notice));
        assert!(
            matches!(result, Err(PackError::MissingNotice(_))),
            "{notice:?}: {result:?}"
        );
    }
}

#[test]
fn the_builder_checks_the_manifest_before_it_reads_a_file() {
    let file = CountingByteSource::new(SliceSource(&b"x"[..]));
    let cases = [
        PackBuilder::new(name("p"), "1", PackKind::Data, KEY_ID).file("../x", "MIT", "", &file),
        PackBuilder::new(name("p"), "1", PackKind::Data, KEY_ID).file(
            "x",
            "GPL-3.0-only",
            "",
            &file,
        ),
        PackBuilder::new(name("p"), "", PackKind::Data, KEY_ID).file("x", "MIT", "", &file),
        PackBuilder::new(name("p"), "1", PackKind::Executable, KEY_ID).file("x", "MIT", "", &file),
    ];
    for builder in cases {
        assert!(builder.write_to(&signer(), &mut Vec::new()).is_err());
    }
    assert_eq!(file.bytes_read(), 0);
}

struct ChangesAfterOneRead {
    reads: AtomicUsize,
}

impl ByteSource for ChangesAfterOneRead {
    fn len(&self) -> u64 {
        3
    }

    fn read_at(&self, _offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let fill = if self.reads.fetch_add(1, Ordering::Relaxed) == 0 {
            b'a'
        } else {
            b'b'
        };
        let count = buf.len().min(3);
        buf[..count].fill(fill);
        Ok(count)
    }
}

#[test]
fn a_file_that_changes_during_the_build_fails_the_build() {
    let file = ChangesAfterOneRead {
        reads: AtomicUsize::new(0),
    };
    let builder =
        PackBuilder::new(name("p"), "1", PackKind::Data, KEY_ID).file("x", "MIT", "", &file);
    let result = builder.write_to(&signer(), &mut Vec::new());
    assert!(
        matches!(result, Err(PackError::FileHashMismatch(ref path)) if path == "x"),
        "{result:?}"
    );
}

#[test]
fn an_io_error_message_is_one_sentence() {
    let error = PackError::Io(std::io::ErrorKind::NotFound.into());
    assert_eq!(
        error.to_string(),
        "A pack read or write failed (entity not found)."
    );
}
