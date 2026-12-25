use weavon_plugin_sdk::Failure;

use super::fixtures::credential::{Draft, change_box, sized, store};
use super::fixtures::der::{common_name, ocsp_response, stamp, stamp_response};
use super::fixtures::signed::{
    TIME, certificate_with_names, full_certificate, full_structures, revocation, salt, stamps,
    two_times, with_signer_name, with_signer_names, with_wide_signer_name,
};
use super::fixtures::tampered::{self, removal, signed_with};
use super::fixtures::{
    JPEG, LABEL, LATER_LABEL, PNG, builder, file_type, images_with_more_data, jpeg, media,
    open_ended, pdf, pdf_with_photo, png, provenance_box, revised_files, riff, sidecar,
    signed_jpeg, signer, tiff, tiff_in, with_store,
};
use super::{convert, fact, findings};
use crate::c2pa::cbor::{self, Value};
use crate::c2pa::{Exclusion, Signer};
use crate::digest::{Algorithm, Digest};

const NOT_VERIFIED: &str =
    "The plugin shows the signature and does not verify its value or the trust in the signer.";

fn signature_only() -> String {
    format!("Not checked | {LABEL} | {NOT_VERIFIED}")
}

fn replace(file: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let at = file.windows(from.len()).position(|part| part == from);
    let at = at.expect("the file has the bytes");
    [&file[..at], to, &file[at + from.len()..]].concat()
}

#[test]
fn store_gives_its_claim_signer_and_actions() {
    let outline = convert(&sidecar());
    for (name, value) in [
        ("Container", "JUMBF"),
        ("Title", "Harbour photo"),
        ("Claim generator", "Weavon 1.0"),
        ("Signature algorithm", "ES256"),
        ("Signer", "Test Signer"),
        ("Organization", "Weavon Tests"),
        ("Issuer", "Weavon Test Root"),
        (
            "Certificate validity",
            "2026-12-22 09:17:33 UTC to 2046-12-17 09:17:33 UTC",
        ),
        ("Time stamp", "None"),
    ] {
        assert_eq!(fact(&outline, name), Some(value), "{name}");
    }
    let actions = "\
td: `c2pa.created` | 2026-12-22T08:30:00Z | Weavon 1.0 | digitalCreation
td: `c2pa.converted` |  | Weavon 1.0 |
";
    assert!(outline.contains(actions), "{outline}");
    let no_file = "Not checked | c2pa.hash.data | The manifest store is not in a file, so there is no file to check.";
    assert_eq!(
        findings(&outline),
        format!("{}\n{no_file}", signature_only())
    );
}

#[test]
fn store_in_each_file_type_matches_its_file() {
    let files = [
        ("JPEG", signed_jpeg()),
        ("JPEG", with_store(&signer(), |store| jpeg(store, 300))),
        ("PNG", with_store(&signer(), png)),
        ("PDF", with_store(&signer(), pdf)),
        ("RIFF", with_store(&signer(), riff)),
        ("TIFF", with_store(&signer(), |store| tiff_in(b"II", store))),
        ("TIFF", with_store(&signer(), |store| tiff_in(b"MM", store))),
        ("ISO base media", with_store(&signer(), media)),
    ];
    for (name, file) in files {
        let outline = convert(&file);
        assert_eq!(fact(&outline, "Container"), Some(name));
        assert_eq!(findings(&outline), signature_only(), "{name}");
        assert!(
            outline.contains("para: 1 check not done, 3 checks passed.\n"),
            "{outline}"
        );
    }
}

#[test]
fn change_of_the_file_or_of_an_assertion_is_an_error() {
    let mut file = with_store(&signer(), png);
    let last = file.len() - 1;
    file[last] ^= 1;
    let outline = convert(&file);
    assert!(
        outline.contains("para: The Content Credentials have an error."),
        "{outline}"
    );
    let found = findings(&outline);
    assert!(
        found.starts_with("Error | c2pa.hash.data | The digest does not match the file."),
        "{found}"
    );

    let changed = replace(&sidecar(), b"c2pa.converted", b"c2pa.published");
    let found = findings(&convert(&changed));
    let expected = "Error | c2pa.actions.v2 | The digest does not match the assertion.\n";
    assert!(found.starts_with(expected), "{found}");
}

#[test]
fn claim_and_assertions_must_name_each_other() {
    let store = sidecar();
    let label = b"c2pa.assertions/c2pa.hash.data";
    let changed = replace(&store, label, b"c2pa.assertions/c2pa.hash.datb");
    let found = findings(&convert(&changed));
    assert!(
        found.contains("Error | c2pa.hash.datb | The manifest does not have the assertion."),
        "{found}"
    );
    assert!(
        found.contains("Error | c2pa.hash.data | The claim does not name the assertion."),
        "{found}"
    );
}

#[test]
fn digest_that_does_not_cover_the_file_is_an_error() {
    let long = [&[0u8; 9_000][..], b"end"].concat();
    let file = with_store(&signer(), |store| {
        let (mut file, mut range) = png(store);
        let at = (range.start + range.len) as usize;
        file.splice(at..at, long.iter().copied());
        range.len += long.len() as u64;
        (file, range)
    });
    let found = findings(&convert(&file));
    assert!(
        found.starts_with("Error | c2pa.hash.data | The digest does not cover 9003 bytes that are not the manifest store."),
        "{found}"
    );
}

#[test]
fn manifest_must_have_a_digest_of_the_file() {
    let changed = replace(&sidecar(), b"\x03c2pa.hash.data", b"\x03c2pa.hash_data");
    let changed = replace(
        &changed,
        b"c2pa.assertions/c2pa.hash.data",
        b"c2pa.assertions/c2pa.hash_data",
    );
    let found = findings(&convert(&changed));
    let expected = format!("Error | {LABEL} | The manifest has no digest of the file.");
    assert!(found.contains(&expected), "{found}");
}

#[test]
fn file_with_no_store_is_not_an_error() {
    for (name, file) in [("JPEG", JPEG), ("PNG", PNG), ("PDF", b"%PDF-1.7\n")] {
        let text = format!("para: The plugin found no Content Credentials in this {name} file.");
        assert!(convert(file).ends_with(&text));
    }
}

#[test]
fn store_in_the_data_of_an_image_is_not_the_store_of_the_file() {
    let video = [file_type(), sized(b"mdat", &sidecar())].concat();
    let image = [b"II\x2A\0\0\0\0\0", sidecar().as_slice()].concat();
    for (name, file) in [("ISO base media", video), ("TIFF", image)] {
        let text = format!("para: The plugin found no Content Credentials in this {name} file.");
        assert!(convert(&file).ends_with(&text), "{name}");
    }
}

#[test]
fn update_manifests_of_a_video_are_not_checked() {
    let file = with_store(&signer(), |store| {
        let (file, place) = media(store);
        let file = replace(&file, b"manifest\0", b"original\0");
        ([file, provenance_box("update", &sidecar())].concat(), place)
    });
    let text = "Not checked | Manifest store | The plugin does not read the second store, which has the update manifests.";
    assert_eq!(
        findings(&convert(&file)),
        format!("{}\n{text}", signature_only())
    );
}

#[test]
fn signer_gets_the_bytes_of_rfc_9052() {
    let seen = std::cell::RefCell::new(Vec::new());
    let algorithm = signer().algorithm;
    let sign = |bytes: &[u8]| {
        seen.replace(bytes.to_vec());
        Ok(vec![1; 64])
    };
    let signer = Signer {
        algorithm,
        certificates: signer().certificates,
        sign: &sign,
    };
    let store = builder(JPEG, Vec::new())
        .build(&signer)
        .expect("the store builds");
    let signed = cbor::parse(&seen.borrow()).expect("the bytes are CBOR");
    let [
        Value::Text(context),
        Value::Bytes(protected),
        Value::Bytes(external),
        Value::Bytes(claim),
    ] = signed.items()
    else {
        panic!("the bytes are not a Sig_structure: {signed:?}");
    };
    assert_eq!(
        (context.as_str(), external.as_slice()),
        ("Signature1", &[][..])
    );
    for part in [protected, claim] {
        assert!(store.windows(part.len()).any(|bytes| bytes == part));
    }
}

#[test]
fn builder_refuses_a_manifest_that_is_not_valid() {
    let correct = builder(JPEG, Vec::new());
    let mut cases = vec![correct.clone(); 7];
    cases[0].label = "my photo";
    cases[5].label = "urn:uuid:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20";
    cases[6].actions[0].source_type = "";
    cases[1].actions.remove(0);
    cases[2].actions.clear();
    cases[3].data_hash.algorithm = Algorithm::Sha1;
    cases[4].data_hash.digest = Digest(vec![0; 31]);
    for case in cases {
        assert_eq!(case.build(&signer()), Err(Failure::Malformed), "{case:?}");
    }
    let mut anonymous = signer();
    anonymous.certificates.clear();
    assert_eq!(correct.build(&anonymous), Err(Failure::Malformed));
}

#[test]
fn cbor_reads_the_examples_of_rfc_8949() {
    let cases: [(&[u8], Value); 9] = [
        (
            &[0x1B, 0, 0, 0, 0xE8, 0xD4, 0xA5, 0x10, 0],
            Value::Int(1_000_000_000_000),
        ),
        (
            &[0x3B, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
            Value::Int(-(1 << 64)),
        ),
        (&[0xF9, 0x3C, 0], Value::Float(1.0)),
        (&[0xF9, 0, 1], Value::Float(5.960_464_477_539_063e-8)),
        (&[0xFA, 0x47, 0xC3, 0x50, 0], Value::Float(100_000.0)),
        (
            &[0x5F, 0x42, 1, 2, 0x43, 3, 4, 5, 0xFF],
            Value::Bytes(vec![1, 2, 3, 4, 5]),
        ),
        (
            &[0x9F, 1, 0x82, 2, 3, 0xFF],
            Value::Array(vec![
                Value::Int(1),
                Value::Array(vec![Value::Int(2), Value::Int(3)]),
            ]),
        ),
        (
            &[0xBF, 0x61, 0x61, 1, 0xFF],
            Value::map([("a", Value::Int(1))]),
        ),
        (&[0xC1, 0xF5], Value::Tag(1, Box::new(Value::Bool(true)))),
    ];
    for (bytes, expected) in cases {
        assert_eq!(cbor::parse(bytes).as_ref(), Ok(&expected), "{bytes:02X?}");
        assert_eq!(cbor::parse(&expected.to_bytes()), Ok(expected));
    }
}

#[test]
fn other_boxes_give_their_tree() {
    let store = sidecar();
    // The assertion store is a superbox in the manifest.
    let at = store
        .windows(4)
        .position(|name| name == b"c2as")
        .expect("the assertion store")
        - 16;
    let len = u32::from_be_bytes(store[at..at + 4].try_into().expect("4 bytes")) as usize;
    let outline = convert(&store[at..at + len]);
    let start =
        "meta title: JUMBF boxes\n- plain: `c2pa.assertions`\n- - plain: `c2pa.actions.v2`, cbor ";
    assert!(outline.starts_with(start), "{outline}");
}

#[test]
fn exclusion_after_the_end_of_the_file_does_not_match() {
    let store = |start| {
        let mut builder = builder(PNG, Vec::new());
        builder.data_hash.exclusions = vec![Exclusion { start, len: 5 }];
        builder.build(&signer()).expect("the store builds")
    };
    for start in [0, u64::MAX] {
        let found = findings(&convert(&png(&store(start)).0));
        assert!(
            found.contains("Error | c2pa.hash.data | The digest does not match the file."),
            "{found}"
        );
    }
}

#[test]
fn box_with_no_length_continues_to_the_end_of_its_place() {
    for embed in [png, riff, pdf, tiff, media] {
        let file = with_store(&signer(), embed);
        assert_eq!(convert(&open_ended(file.clone())), convert(&file));
    }
}

#[test]
fn last_revision_of_a_file_has_the_active_store() {
    let warning =
        "Warning | Manifest store | The file has 2 manifest stores. The plugin reads the last one.";
    for (name, file) in revised_files() {
        let outline = convert(&file);
        let label = format!("`{LATER_LABEL}`");
        assert_eq!(fact(&outline, "Label"), Some(label.as_str()), "{name}");
        assert!(!outline.contains(LABEL), "{name}: {outline}");
        assert_eq!(
            findings(&outline),
            format!("{warning}\nNot checked | {LATER_LABEL} | {NOT_VERIFIED}"),
            "{name}"
        );
    }
}

#[test]
fn chunk_after_the_end_of_an_image_is_not_its_store() {
    for file in images_with_more_data() {
        let outline = convert(&file);
        let label = format!("`{LABEL}`");
        assert_eq!(fact(&outline, "Label"), Some(label.as_str()));
        assert_eq!(
            findings(&outline),
            format!(
                "Error | c2pa.hash.data | The digest does not match the file.\n{}",
                signature_only()
            )
        );
    }
}

#[test]
fn store_of_a_photo_in_a_file_is_not_the_store_of_the_file() {
    assert_eq!(findings(&convert(&pdf_with_photo())), signature_only());
}

#[test]
fn later_manifest_can_remove_an_assertion() {
    let found = findings(&convert(&removal(0, "org.example.note", 1)));
    let warning = "Warning | org.example.note | A later manifest removed the assertion.\n";
    assert!(
        found.starts_with(warning) && !found.contains("Error"),
        "{found}"
    );
}

#[test]
fn result_is_not_complete_without_each_digest_check() {
    let outline = convert(&sidecar());
    let text = "para: The Content Credentials have no known error, and the plugin did not check each digest.";
    assert!(outline.contains(text), "{outline}");
}

#[test]
fn header_that_the_signature_does_not_cover_can_have_the_values_of_c2pa() {
    let header = |stamp: (&str, Value)| {
        Value::map([
            ("pad", Value::Bytes(vec![0; 9])),
            ("pad2", Value::Bytes(Vec::new())),
            stamp,
            ("rVals", revocation(ocsp_response())),
            (
                "temp_signing_time",
                "2022-01-11T21:34:41.899598+00:00".into(),
            ),
        ])
    };
    for stamp in [
        ("sigTst", stamps([stamp_response(TIME)])),
        ("sigTst2", stamps([stamp(TIME)])),
        ("sigTst2", stamps([stamp(b"20270101083000.25Z")])),
    ] {
        let outline = convert(&signed_with(1, header(stamp)));
        assert_eq!(
            fact(&outline, "Time stamp"),
            Some("2027-01-01 08:30:00 UTC, not verified")
        );
        assert_eq!(findings(&outline), signature_only());
    }
}

#[test]
fn unsigned_values_with_each_optional_part_are_not_an_error() {
    for (name, header) in full_structures() {
        let outline = convert(&signed_with(1, header));
        assert_eq!(findings(&outline), signature_only(), "{name}");
    }
    for file in [full_certificate(), certificate_with_names()] {
        assert_eq!(findings(&convert(&file)), signature_only());
    }
}

#[test]
fn signer_has_the_text_of_its_name_in_each_encoding() {
    let names = [
        (
            with_signer_name(0x0C, "\u{C9}t\u{E9}".as_bytes()),
            "\u{C9}t\u{E9}",
        ),
        (with_signer_name(0x14, b"\xC9t\xE9"), "\u{C9}t\u{E9}"),
        (with_signer_name(0x1B, b"\xC9t\xE9"), "\u{C9}t\u{E9}"),
        (
            with_signer_name(0x1E, &[0, b'A', 0xD8, 0x3D, 0xDE, 0]),
            "A\u{1F600}",
        ),
        (with_wide_signer_name(), "A"),
        (
            with_signer_names(&[common_name(0x0C, b"First"), common_name(0x13, b"Second")]),
            "First",
        ),
        (with_signer_name(0x1C, &[0, 1, 0xF6, 0]), "\u{1F600}"),
    ];
    for (file, name) in names {
        assert_eq!(fact(&convert(&file), "Signer"), Some(name));
    }
}

#[test]
fn time_of_an_old_program_can_have_the_tag_of_a_time() {
    let times = [
        "2022-01-11T21:34:41Z",
        "2024-02-29T23:59:59.5-08:00",
        "2016-12-31T23:59:60Z",
        "2016-12-31T15:59:60.5-08:00",
        "2017-01-01T00:59:60+01:00",
    ];
    for time in times {
        let time = Value::Tag(0, Box::new(time.into()));
        let outline = convert(&signed_with(1, Value::map([("temp_signing_time", time)])));
        assert_eq!(findings(&outline), signature_only());
    }
}

#[test]
fn signature_with_more_than_one_time_stamp_shows_no_time() {
    for (name, header) in two_times() {
        let outline = convert(&signed_with(1, header));
        assert_eq!(fact(&outline, "Time stamp"), Some("Not known"), "{name}");
    }
}

#[test]
fn salt_of_an_assertion_is_part_of_its_digest() {
    let salted = |content: &[u8]| {
        let (description, rest) = content.split_at(content[3].into());
        let description = [&description[8..24], &[0x13], &description[25..], &salt()].concat();
        [&sized(b"jumd", &description), rest].concat()
    };
    let store = change_box(&sidecar(), "c2pa.actions.v2", &salted);
    let outline = convert(&store);
    let finding = "Error | c2pa.actions.v2 | The digest does not match the assertion.";
    assert!(outline.contains(finding), "{outline}");
    assert!(!outline.contains("the salt of this box"), "{outline}");
}

#[test]
fn long_assertion_does_not_prevent_the_digests_of_short_assertions() {
    let bytes = |len| Value::Bytes(vec![7; len]);
    let short = ["test.a", "test.b", "test.c", "test.d"].map(|label| (label, bytes(6_000)));
    let draft = Draft {
        label: LABEL,
        named: [vec![("test.long", bytes(140_000))], short.into()].concat(),
        other: Vec::new(),
        removed: Vec::new(),
        claim: Vec::new(),
    };
    let outline = convert(&store(&[draft]));
    let finding = "Not checked | test.long | The digest is above the limit of one run.";
    assert!(outline.contains(finding), "{outline}");
    assert!(!outline.contains("Not checked | test.a"), "{outline}");
    assert!(!outline.contains("Not checked | test.d"), "{outline}");
}

#[test]
fn assertion_with_no_check_says_so() {
    let mut cases = tampered::cases().into_iter();
    let name = "digests of the assertions with an unknown algorithm";
    let case = cases.find(|case| case.name == name).expect("the case");
    let outline = convert(&case.file);
    assert!(
        outline.contains("td: `c2pa.created` | not checked\n"),
        "{outline}"
    );
}
