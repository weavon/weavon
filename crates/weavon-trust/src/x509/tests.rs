use super::*;
use crate::asn1::writer::{octets, oid as oid_value, set_of, small_integer};
use crate::asn1::{GENERALIZED_TIME, NULL, UTC_TIME};
use crate::crypto::{BuiltinVerifier, Ed25519Backend, KeyBackend};

const IN_2026: i64 = 1_780_000_000;
const TRUE: &[u8] = &[0xFF];
const FALSE: &[u8] = &[0];
const SERVER_AUTH: &[u8] = &[0x2B, 6, 1, 5, 5, 7, 3, 1];
const UNKNOWN: &[u8] = &[0x2A, 3, 4];

#[derive(Clone)]
struct Draft {
    issuer: u8,
    owner: u8,
    version: Vec<u8>,
    serial: Vec<u8>,
    validity: [Vec<u8>; 2],
    unique_ids: Vec<u8>,
    extensions: Vec<Vec<u8>>,
    last: Vec<u8>,
}

fn draft(issuer: u8, owner: u8, extensions: &[Vec<u8>]) -> Draft {
    Draft {
        issuer,
        owner,
        version: tlv(context(0), &small_integer(2)),
        serial: vec![owner],
        validity: [
            tlv(UTC_TIME, b"250101000000Z"),
            tlv(UTC_TIME, b"450101000000Z"),
        ],
        unique_ids: Vec::new(),
        extensions: extensions.to_vec(),
        last: Vec::new(),
    }
}

impl Draft {
    fn read(&self) -> Result<Certificate> {
        let key = |owner: u8| Ed25519Backend::new([owner; 32], Vec::new());
        let name = |owner: u8| sequence(&[&set_of(vec![small_integer(owner)])]);
        let algorithm = sequence(&[&oid_value(oid::ED25519)]);
        let point = weavon_core::pack::SigningKey::from_seed([self.owner; 32]);
        let point = [&[0][..], point.public_key().as_bytes()].concat();
        let extensions = match &self.extensions[..] {
            [] => Vec::new(),
            extensions => tlv(context(3), &sequence(&[&extensions.concat()])),
        };
        let body = sequence(&[
            &self.version,
            &tlv(INTEGER, &self.serial),
            &algorithm,
            &name(self.issuer),
            &sequence(&[&self.validity.concat()]),
            &name(self.owner),
            &sequence(&[&algorithm, &tlv(BIT_STRING, &point)]),
            &self.unique_ids,
            &extensions,
            &self.last,
        ]);
        let signature = [vec![0], key(self.issuer).sign(&body).unwrap()].concat();
        Certificate::from_der(&sequence(&[
            &body,
            &algorithm,
            &tlv(BIT_STRING, &signature),
        ]))
    }
}

fn extension(id: &[u8], critical: Option<&[u8]>, value: &[u8]) -> Vec<u8> {
    let critical = critical.map_or(Vec::new(), |flag| tlv(BOOLEAN, flag));
    sequence(&[&oid_value(id), &critical, &octets(value)])
}

fn constraints(parts: &[u8]) -> Vec<u8> {
    extension(oid::BASIC_CONSTRAINTS, Some(TRUE), &sequence(&[parts]))
}

fn is_issuer() -> Vec<u8> {
    constraints(&tlv(BOOLEAN, TRUE))
}

fn key_usage(bits: &[u8]) -> Vec<u8> {
    extension(oid::KEY_USAGE, Some(TRUE), &tlv(BIT_STRING, bits))
}

fn purposes(critical: Option<&[u8]>, ids: &[&[u8]]) -> Vec<u8> {
    let ids: Vec<u8> = ids.iter().flat_map(|id| oid_value(id)).collect();
    extension(oid::EXTENDED_KEY_USAGE, critical, &sequence(&[&ids]))
}

fn accepted(drafts: Vec<(&'static str, Draft)>) -> Vec<&'static str> {
    let accepted = drafts.into_iter().filter(|(_, draft)| draft.read().is_ok());
    accepted.map(|(name, _)| name).collect()
}

fn with(change: impl FnOnce(&mut Draft)) -> Draft {
    let mut changed = draft(1, 2, &[is_issuer()]);
    change(&mut changed);
    changed
}

fn path(root: &Draft, signer: &Draft) -> std::result::Result<usize, PathError> {
    let anchors = TrustAnchors::new([root.read().unwrap()]);
    let signer = signer.read().unwrap();
    let path = anchors.path(&signer, &[], IN_2026, &BuiltinVerifier);
    path.map(|path| path.len())
}

#[test]
fn a_long_path_length_is_a_number() {
    let length = |digits: &[u8]| {
        let parts = [tlv(BOOLEAN, TRUE), tlv(INTEGER, digits)].concat();
        path(&draft(1, 1, &[constraints(&parts)]), &draft(1, 2, &[]))
    };
    assert_eq!(length(&[0]), Ok(2));
    assert_eq!(length(&[1, 0, 0, 0, 0, 0, 0, 0, 1]), Ok(2));
    assert_eq!(length(&[0x7F; 20]), Ok(2));
}

#[test]
fn a_flag_has_one_of_two_bytes() {
    let as_issuer = |flag: &[u8]| draft(1, 1, &[constraints(&tlv(BOOLEAN, flag))]);
    let as_critical = |flag| draft(1, 1, &[extension(UNKNOWN, Some(flag), &[NULL, 0])]);
    let found = accepted(vec![
        ("cA 0xFF", as_issuer(TRUE)),
        ("cA 0x00", as_issuer(FALSE)),
        ("cA with no byte", as_issuer(&[])),
        ("cA 0x01", as_issuer(&[1])),
        ("cA with two bytes", as_issuer(&[0xFF, 0xFF])),
        ("critical 0xFF", as_critical(TRUE)),
        ("critical 0x00", as_critical(FALSE)),
        ("critical with no byte", as_critical(&[])),
        ("critical 0x01", as_critical(&[1])),
    ]);
    assert_eq!(
        found,
        ["cA 0xFF", "cA 0x00", "critical 0xFF", "critical 0x00"]
    );
}

#[test]
fn an_extension_occurs_one_time() {
    let twice = |first: Vec<u8>, second: Vec<u8>| draft(1, 2, &[first, second]);
    let not_issuer = constraints(&[]);
    let id = |byte| extension(oid::SUBJECT_KEY_ID, None, &octets(&[byte]));
    let other = || extension(UNKNOWN, None, &[NULL, 0]);
    let found = accepted(vec![
        (
            "two extensions",
            twice(is_issuer(), key_usage(&[1, 0b0000_0110])),
        ),
        ("basicConstraints", twice(not_issuer, is_issuer())),
        ("keyUsage", twice(key_usage(&[7, 0x80]), key_usage(&[2, 4]))),
        ("subjectKeyIdentifier", twice(id(1), id(2))),
        ("an unknown extension", twice(other(), other())),
    ]);
    assert_eq!(found, ["two extensions"]);
}

#[test]
fn an_extension_has_one_value() {
    let after = |id, value: &[u8]| {
        let value = [value, &[NULL, 0]].concat();
        draft(1, 2, &[extension(id, None, &value)])
    };
    let stamps = sequence(&[&oid_value(oid::TIME_STAMPING)]);
    let found = accepted(vec![
        (
            "in basicConstraints",
            draft(1, 2, &[constraints(&[NULL, 0])]),
        ),
        (
            "after basicConstraints",
            after(oid::BASIC_CONSTRAINTS, &sequence(&[])),
        ),
        (
            "after keyUsage",
            after(oid::KEY_USAGE, &tlv(BIT_STRING, &[7, 0x80])),
        ),
        (
            "after extendedKeyUsage",
            after(oid::EXTENDED_KEY_USAGE, &stamps),
        ),
        (
            "after subjectKeyIdentifier",
            after(oid::SUBJECT_KEY_ID, &octets(&[1])),
        ),
    ]);
    assert_eq!(found, [""; 0]);
}

#[test]
fn the_unused_bits_of_a_key_usage_have_no_meaning() {
    let signs_certificates = |bits: &[u8]| {
        let root = draft(1, 1, &[is_issuer(), key_usage(bits)]);
        path(&root, &draft(1, 2, &[]))
    };
    assert_eq!(signs_certificates(&[2, 0b0000_0100]), Ok(2));
    assert_eq!(signs_certificates(&[0, 0b0000_0100]), Ok(2));
    let refused = Err(PathError::NotAnIssuer);
    assert_eq!(signs_certificates(&[6, 0b0000_0100]), refused);
    assert_eq!(signs_certificates(&[3, 0b0000_0100]), refused);
    let usage = |bits| draft(1, 1, &[key_usage(bits)]);
    let found = accepted(vec![
        ("no bits", usage(&[0])),
        ("no count", usage(&[])),
        ("a count with no bits", usage(&[1])),
        ("a count above 7", usage(&[8, 0x80])),
    ]);
    assert_eq!(found, ["no bits"]);
}

#[test]
fn a_signer_needs_a_key_usage_for_signatures() {
    let root = draft(1, 1, &[is_issuer()]);
    let usage = |bits: &[u8]| path(&root, &draft(1, 2, &[key_usage(bits)]));
    let digital_signature = usage(&[7, 0b1000_0000]);
    let content_commitment = usage(&[6, 0b0100_0000]);
    assert_eq!((digital_signature, content_commitment), (Ok(2), Ok(2)));
    assert_eq!(path(&root, &draft(1, 2, &[])), Ok(2));
    let key_encipherment = usage(&[5, 0b0010_0000]);
    let signs_certificates = usage(&[2, 0b0000_0100]);
    let refused = Err(PathError::NotASigner);
    assert_eq!((key_encipherment, signs_certificates), (refused, refused));
}

#[test]
fn a_time_stamp_key_has_one_critical_purpose() {
    let stamps = |critical, ids: &[&[u8]]| {
        let certificate = draft(1, 2, &[purposes(critical, ids)]).read();
        certificate.unwrap().stamps_time()
    };
    assert!(stamps(Some(TRUE), &[oid::TIME_STAMPING]));
    let found = [
        stamps(None, &[oid::TIME_STAMPING]),
        stamps(Some(FALSE), &[oid::TIME_STAMPING]),
        stamps(Some(TRUE), &[SERVER_AUTH, oid::TIME_STAMPING]),
        stamps(Some(TRUE), &[oid::TIME_STAMPING, SERVER_AUTH]),
        stamps(Some(TRUE), &[SERVER_AUTH]),
        stamps(Some(TRUE), &[]),
    ];
    assert_eq!(found, [false; 6]);
}

#[test]
fn a_certificate_has_the_fields_of_its_version() {
    let version = |number| tlv(context(0), &small_integer(number));
    let unique_ids = [tlv(0x81, &[0, 1]), tlv(0x82, &[0, 1])].concat();
    let found = accepted(vec![
        ("version 3", with(|_| {})),
        (
            "version 3 with unique identifiers",
            with(|draft| draft.unique_ids = unique_ids.clone()),
        ),
        (
            "version 2 with unique identifiers",
            with(|draft| {
                draft.version = version(1);
                draft.unique_ids = unique_ids.clone();
                draft.extensions.clear();
            }),
        ),
        (
            "version 1",
            with(|draft| {
                draft.version.clear();
                draft.extensions.clear();
            }),
        ),
        (
            "version 1 with extensions",
            with(|draft| draft.version.clear()),
        ),
        (
            "version 2 with extensions",
            with(|draft| draft.version = version(1)),
        ),
        (
            "version 1 with unique identifiers",
            with(|draft| {
                draft.version.clear();
                draft.unique_ids = unique_ids.clone();
                draft.extensions.clear();
            }),
        ),
        ("version 4", with(|draft| draft.version = version(3))),
        (
            "a version with more data",
            with(|draft| {
                draft.version = tlv(context(0), &[INTEGER, 1, 2, NULL, 0]);
            }),
        ),
        (
            "an unknown last field",
            with(|draft| draft.last = tlv(context(4), &[])),
        ),
        (
            "extensions two times",
            with(|draft| {
                draft.last = tlv(context(3), &sequence(&[&key_usage(&[7, 0x80])]));
            }),
        ),
        (
            "more data after the extensions",
            with(|draft| {
                let list = sequence(&[&draft.extensions.concat()]);
                draft.last = tlv(context(3), &[list, vec![NULL, 0]].concat());
                draft.extensions.clear();
            }),
        ),
    ]);
    assert_eq!(
        found,
        [
            "version 3",
            "version 3 with unique identifiers",
            "version 2 with unique identifiers",
            "version 1"
        ]
    );
}

/// RFC 5280 (4.1.2.2) asks readers to handle a serial number that is zero or
/// negative, because certificates with one exist.
#[test]
fn a_serial_number_has_its_shortest_form() {
    let serial = |bytes: &[u8]| with(|draft| draft.serial = bytes.to_vec());
    let found = accepted(vec![
        ("1", serial(&[1])),
        ("128", serial(&[0, 0x80])),
        ("0", serial(&[0])),
        ("-1", serial(&[0xFF])),
        ("-129", serial(&[0xFF, 0x7F])),
        ("no byte", serial(&[])),
        ("1 with a zero", serial(&[0, 1])),
        ("-1 with two bytes", serial(&[0xFF, 0xFF])),
    ]);
    assert_eq!(found, ["1", "128", "0", "-1", "-129"]);
}

/// RFC 5280 (4.1.2.5) tells an issuer to use UTCTime before 2050. Issuers in
/// use have a GeneralizedTime before 2050, so a reader accepts it.
#[test]
fn a_validity_has_whole_seconds() {
    let ends = |tag, text: &[u8]| with(|draft| draft.validity[1] = tlv(tag, text));
    let found = accepted(vec![
        ("UTCTime", ends(UTC_TIME, b"491231235959Z")),
        ("2050", ends(GENERALIZED_TIME, b"20500101000000Z")),
        ("2030", ends(GENERALIZED_TIME, b"20301217235959Z")),
        ("a fraction", ends(GENERALIZED_TIME, b"20500101000000.5Z")),
        ("no digits", ends(GENERALIZED_TIME, b"20500101000000.Z")),
        ("no number", ends(GENERALIZED_TIME, b"20500101000000.BADZ")),
        ("second 60", ends(GENERALIZED_TIME, b"20500101000060Z")),
        ("UTCTime with second 60", ends(UTC_TIME, b"491231235960Z")),
        ("UTCTime with no second", ends(UTC_TIME, b"4912312359Z")),
        ("another zone", ends(UTC_TIME, b"491231235959+0100")),
    ]);
    assert_eq!(found, ["UTCTime", "2050", "2030"]);
}

#[test]
fn extended_key_usage_restricts_document_signers() {
    let root = draft(1, 1, &[is_issuer()]);
    let check_doc = |ext: Vec<Vec<u8>>| path(&root, &draft(1, 2, &ext));

    for ext in [
        vec![],
        vec![purposes(None, &[oid::DOCUMENT_SIGNING])],
        vec![purposes(Some(TRUE), &[oid::DOCUMENT_SIGNING])],
        vec![purposes(None, &[oid::EMAIL_PROTECTION])],
        vec![purposes(Some(TRUE), &[oid::EMAIL_PROTECTION])],
        vec![purposes(None, &[oid::ANY_EXTENDED_KEY_USAGE])],
        vec![purposes(None, &[SERVER_AUTH, oid::DOCUMENT_SIGNING])],
    ] {
        assert_eq!(check_doc(ext), Ok(2));
    }

    for ext in [
        vec![purposes(None, &[SERVER_AUTH])],
        vec![purposes(Some(TRUE), &[SERVER_AUTH])],
        vec![purposes(None, &[oid::TIME_STAMPING])],
        vec![purposes(Some(TRUE), &[oid::TIME_STAMPING])],
        vec![purposes(None, &[])],
    ] {
        assert_eq!(check_doc(ext), Err(PathError::WrongPurpose));
    }

    let anchors = TrustAnchors::new([root.read().unwrap()]);
    let server_ca = draft(1, 2, &[is_issuer(), purposes(None, &[SERVER_AUTH])])
        .read()
        .unwrap();
    let doc_ca = draft(
        1,
        2,
        &[is_issuer(), purposes(None, &[oid::DOCUMENT_SIGNING])],
    )
    .read()
    .unwrap();
    let plain_leaf = draft(2, 3, &[]).read().unwrap();
    assert_eq!(
        anchors.path(
            &plain_leaf,
            std::slice::from_ref(&server_ca),
            IN_2026,
            &BuiltinVerifier,
        ),
        Err(PathError::WrongPurpose)
    );
    assert_eq!(
        anchors
            .path(&plain_leaf, &[doc_ca], IN_2026, &BuiltinVerifier)
            .map(|p| p.len()),
        Ok(3)
    );

    let tsa_leaf = draft(2, 3, &[purposes(Some(TRUE), &[oid::TIME_STAMPING])])
        .read()
        .unwrap();
    let tsa_ca = draft(1, 2, &[is_issuer(), purposes(None, &[oid::TIME_STAMPING])])
        .read()
        .unwrap();
    assert_eq!(
        anchors.path_for(
            &tsa_leaf,
            &[server_ca],
            IN_2026,
            &BuiltinVerifier,
            Purpose::Timestamp
        ),
        Err(PathError::WrongPurpose)
    );
    assert_eq!(
        anchors
            .path_for(
                &tsa_leaf,
                &[tsa_ca],
                IN_2026,
                &BuiltinVerifier,
                Purpose::Timestamp
            )
            .map(|p| p.len()),
        Ok(3)
    );
    assert_eq!(
        anchors.path_for(
            &plain_leaf,
            &[],
            IN_2026,
            &BuiltinVerifier,
            Purpose::Timestamp
        ),
        Err(PathError::WrongPurpose)
    );
}
