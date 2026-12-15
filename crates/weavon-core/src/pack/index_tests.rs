use serde_json::{Value, json};

use super::test_support::{KEY_ID, index_json, name, root_key, roots, signer};
use super::{
    PackBuilder, PackError, PackIndex, PackKind, PackLimits, PublicKey, SigningKey, verify_pack,
};
use crate::byte_source::SliceSource;

fn signed(index: &Value, key: &SigningKey) -> (Vec<u8>, [u8; 64]) {
    let bytes = index.to_string().into_bytes();
    let signature = PackIndex::sign(&bytes, key).to_bytes();
    (bytes, signature)
}

fn update(index: &Value, previous: Option<u64>) -> Result<PackIndex, PackError> {
    let (bytes, signature) = signed(index, &root_key());
    PackIndex::verify_update(
        &roots(),
        previous,
        &bytes,
        &signature,
        &PackLimits::default(),
    )
}

fn pack_by(key: &SigningKey, key_id: &str) -> Vec<u8> {
    let file = SliceSource(&b"glyphs"[..]);
    let mut out = Vec::new();
    PackBuilder::new(name("fonts"), "2.0.0", PackKind::Data, key_id)
        .file("a.ttf", "OFL-1.1", "Copyright the authors", &file)
        .write_to(key, &mut out)
        .unwrap();
    out
}

#[test]
fn an_index_of_a_root_key_parses_with_each_field() {
    let pack = b"pack bytes";
    let index = update(&index_json(3, &[("fonts", pack)]), None).unwrap();
    assert_eq!(index.sequence, 3);
    assert_eq!(index.keys.len(), 1);
    assert_eq!(index.keys[0].key_id, KEY_ID);
    assert_eq!(index.keys[0].public_key, signer().public_key());
    assert_eq!(index.keys[0].valid_from, "2026-12-01");
    let entry = index.pack(&name("fonts")).unwrap();
    assert_eq!(entry.kind, PackKind::Data);
    assert_eq!(entry.size, pack.len() as u64);
    assert_eq!(entry.url, "https://example.org/packs/fonts.wvpk");
    assert!(index.pack(&name("other")).is_none());
}

#[test]
fn an_index_of_a_different_key_or_with_a_changed_byte_fails() {
    let index = index_json(1, &[]);
    let (bytes, signature) = signed(&index, &SigningKey::from_seed([4; 32]));
    let result =
        PackIndex::verify_update(&roots(), None, &bytes, &signature, &PackLimits::default());
    assert!(matches!(result, Err(PackError::BadSignature)));

    let (mut bytes, signature) = signed(&index, &root_key());
    let at = bytes.iter().position(|&byte| byte == b'1').unwrap();
    bytes[at] = b'9';
    let result =
        PackIndex::verify_update(&roots(), None, &bytes, &signature, &PackLimits::default());
    assert!(matches!(result, Err(PackError::BadSignature)));

    let (bytes, signature) = signed(&index, &root_key());
    let result = PackIndex::verify_update(
        &roots(),
        None,
        &bytes,
        &signature[..63],
        &PackLimits::default(),
    );
    assert!(matches!(result, Err(PackError::BadSignature)));

    let pack_signature = root_key()
        .sign_with_domain(super::PACK_DOMAIN, &bytes)
        .to_bytes();
    let result = PackIndex::verify_update(
        &roots(),
        None,
        &bytes,
        &pack_signature,
        &PackLimits::default(),
    );
    assert!(matches!(result, Err(PackError::BadSignature)));
}

#[test]
fn a_second_root_key_also_signs() {
    let second = SigningKey::from_seed([6; 32]);
    let ring = super::RootKeyRing::new(vec![root_key().public_key(), second.public_key()]);
    let (bytes, signature) = signed(&index_json(1, &[]), &second);
    PackIndex::verify_update(&ring, None, &bytes, &signature, &PackLimits::default()).unwrap();
    assert_eq!(ring.keys().len(), 2);
}

#[test]
fn a_lower_sequence_is_a_rollback_and_the_same_sequence_passes() {
    let result = update(&index_json(4, &[]), Some(5));
    assert!(matches!(
        result,
        Err(PackError::RollbackDetected {
            previous: 5,
            received: 4
        })
    ));
    assert_eq!(update(&index_json(5, &[]), Some(5)).unwrap().sequence, 5);
    assert_eq!(update(&index_json(6, &[]), Some(5)).unwrap().sequence, 6);
    assert_eq!(update(&index_json(0, &[]), None).unwrap().sequence, 0);
}

#[test]
fn both_keys_sign_during_a_key_change_until_the_index_revokes_the_old_key() {
    let old = signer();
    let new = SigningKey::from_seed([11; 32]);
    let old_pack = pack_by(&old, KEY_ID);
    let new_pack = pack_by(&new, "signer-b");
    let mut index = index_json(7, &[]);
    index["keys"].as_array_mut().unwrap().push(json!({
        "key_id": "signer-b",
        "public_key": new.public_key().to_string(),
        "valid_from": "2027-01-01",
    }));
    let both = update(&index, Some(6)).unwrap();
    let limits = PackLimits::default();
    for pack in [&old_pack, &new_pack] {
        verify_pack(&SliceSource(pack.as_slice()), &both, None, &limits).unwrap();
    }
    assert_eq!(
        both.resolve_signing_key("signer-b").unwrap(),
        new.public_key()
    );

    index["sequence"] = json!(8);
    index["revoked_keys"] = json!([KEY_ID]);
    let revoked = update(&index, Some(7)).unwrap();
    let result = verify_pack(&SliceSource(old_pack.as_slice()), &revoked, None, &limits);
    assert!(matches!(result, Err(PackError::RevokedKey(key)) if key == KEY_ID));
    verify_pack(&SliceSource(new_pack.as_slice()), &revoked, None, &limits).unwrap();
    assert!(matches!(
        revoked.resolve_signing_key("signer-z"),
        Err(PackError::UnknownKey(_))
    ));

    let mut rolled_back = index_json(7, &[]);
    rolled_back["keys"] = index["keys"].clone();
    assert!(matches!(
        update(&rolled_back, Some(revoked.sequence)),
        Err(PackError::RollbackDetected { .. })
    ));
}

#[test]
fn an_index_with_a_schema_error_fails() {
    let base = index_json(1, &[("fonts", b"pack")]);
    let mut cases: Vec<(Value, &str)> = Vec::new();
    let mut edit = |change: &dyn Fn(&mut Value), what: &'static str| {
        let mut index = base.clone();
        change(&mut index);
        cases.push((index, what));
    };
    edit(
        &|i| i["keys"][0]["public_key"] = json!("AB".repeat(32)),
        "an uppercase key",
    );
    edit(&|i| i["keys"][0]["public_key"] = json!("ab"), "a short key");
    edit(
        &|i| i["keys"][0]["valid_from"] = json!("2026-1-01"),
        "a bad date",
    );
    for date in [
        "9999-99-99",
        "2026-02-29",
        "2026-13-01",
        "2026-00-10",
        "2026-04-31",
        "1900-02-29",
    ] {
        edit(
            &|i| i["keys"][0]["valid_from"] = json!(date),
            "a date not in the calendar",
        );
    }
    for key in [
        "01".to_owned() + &"00".repeat(31),
        "00".repeat(32),
        "ff".repeat(32),
    ] {
        edit(
            &|i| i["keys"][0]["public_key"] = json!(key),
            "a key of small order or not on the curve",
        );
    }
    for url in [
        "http://example.org/fonts.wvpk",
        "https://",
        "https://example.org/a b.wvpk",
        "https://example.org/a\u{7}.wvpk",
        "https://example.org/a\n",
        "ftp://example.org/fonts.wvpk",
    ] {
        edit(
            &|i| i["packs"][0]["url"] = json!(url),
            "a URL that is not https",
        );
    }
    edit(&|i| i["keys"][0]["key_id"] = json!(""), "an empty key_id");
    edit(
        &|i| {
            let key = i["keys"][0].clone();
            i["keys"].as_array_mut().unwrap().push(key);
        },
        "a repeated key_id",
    );
    edit(
        &|i| i["packs"][0]["kind"] = json!("library"),
        "an unknown kind",
    );
    edit(
        &|i| i["packs"][0]["name"] = json!("../fonts"),
        "an unsafe name",
    );
    edit(
        &|i| i["packs"][0]["sha256"] = json!("00"),
        "a short SHA-256",
    );
    edit(&|i| i["packs"][0]["size"] = json!(1.5), "a fraction");
    edit(
        &|i| {
            let pack = i["packs"][0].clone();
            i["packs"].as_array_mut().unwrap().push(pack);
        },
        "a repeated pack name",
    );
    edit(
        &|i| i["revoked_packs"] = json!(["xyz"]),
        "a bad revoked SHA-256",
    );
    edit(
        &|i| i["revoked_keys"] = json!([1]),
        "a revoked key that is a number",
    );
    edit(
        &|i| {
            i.as_object_mut().unwrap().remove("sequence");
        },
        "no sequence",
    );
    edit(&|i| i["sequence"] = json!(-1), "a negative sequence");
    for (index, what) in cases {
        let result = update(&index, None);
        assert!(
            matches!(result, Err(PackError::InvalidIndex(_))),
            "{what}: {result:?}"
        );
    }
    let text = format!("{base} x");
    let signature = PackIndex::sign(text.as_bytes(), &root_key()).to_bytes();
    let result = PackIndex::verify_update(
        &roots(),
        None,
        text.as_bytes(),
        &signature,
        &PackLimits::default(),
    );
    assert!(matches!(result, Err(PackError::InvalidIndex(_))));
}

#[test]
fn an_index_above_the_limit_fails_before_the_signature() {
    let (bytes, _) = signed(&index_json(1, &[]), &root_key());
    let limits = PackLimits {
        max_index_bytes: bytes.len() as u64 - 1,
        ..PackLimits::default()
    };
    let result = PackIndex::verify_update(&roots(), None, &bytes, &[0; 64], &limits);
    assert!(matches!(result, Err(PackError::IndexTooLarge { .. })));
}

#[test]
fn a_pack_hash_in_revoked_packs_is_refused() {
    let pack = b"pack";
    let sha = crate::revision::Sha256Digest::of(pack);
    let mut index = index_json(1, &[("fonts", pack)]);
    index["revoked_packs"] = json!([sha.to_string()]);
    let index = update(&index, None).unwrap();
    assert!(matches!(
        index.check_pack_revocation(&sha),
        Err(PackError::RevokedPack(_))
    ));
    index
        .check_pack_revocation(&crate::revision::Sha256Digest::of(b"other"))
        .unwrap();
    assert_eq!(
        PublicKey::from_hex(&index.keys[0].public_key.to_string()),
        Some(signer().public_key())
    );
}

#[test]
fn a_leap_day_is_a_date_in_a_leap_year() {
    for date in ["2028-02-29", "2000-02-29", "2026-12-31", "2026-04-30"] {
        let mut index = index_json(1, &[]);
        index["keys"][0]["valid_from"] = json!(date);
        update(&index, None).unwrap_or_else(|error| panic!("{date}: {error:?}"));
    }
}
