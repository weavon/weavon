//! Checks against the values that OpenSSL made (`tools/make_fixtures.sh`).

use super::*;
use crate::asn1::writer::{self, sequence};
use crate::asn1::{NULL, oid};
use crate::crypto::{BuiltinVerifier, Curve, Ed25519Backend, HashAlgorithm, KeyBackend, PublicKey};
use crate::x509::{PathError, TrustAnchors};

const MESSAGE: &[u8] = b"The signed bytes of a PDF file.";
const IN_2026: i64 = 1_780_000_000;
const RSA: SignatureAlgorithm = SignatureAlgorithm::RsaPkcs1(HashAlgorithm::Sha256);
const ECDSA: SignatureAlgorithm = SignatureAlgorithm::Ecdsa(HashAlgorithm::Sha256);

fn data(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(path).unwrap()
}

fn certificate(name: &str) -> Certificate {
    Certificate::from_der(&data(&format!("{name}.der"))).unwrap()
}

fn check(cms: &[u8], message: &[u8]) -> std::result::Result<Signer, CmsError> {
    SignedData::from_der(cms)
        .unwrap()
        .verify(oid::DATA, message, &BuiltinVerifier)
}

fn positions(whole: &[u8], part: &[u8]) -> std::ops::Range<usize> {
    let start = whole
        .windows(part.len())
        .position(|window| window == part)
        .unwrap();
    start..start + part.len()
}

const VALID: [(&str, &str, SignatureAlgorithm); 10] = {
    use HashAlgorithm::{Sha256, Sha384, Sha512};
    use SignatureAlgorithm::{Ecdsa, Ed25519, RsaPkcs1, RsaPss};
    [
        ("rsa-pkcs1", "rsa", RsaPkcs1(Sha256)),
        ("rsa-pkcs1-sha512", "rsa", RsaPkcs1(Sha512)),
        (
            "rsa-pss",
            "rsa",
            RsaPss {
                hash: Sha256,
                salt_len: 32,
            },
        ),
        (
            "rsa2049-pss",
            "rsa2049",
            RsaPss {
                hash: Sha384,
                salt_len: 20,
            },
        ),
        ("rsa2049-pkcs1", "rsa2049", RsaPkcs1(Sha384)),
        ("p256", "p256", Ecdsa(Sha256)),
        ("p384", "p384", Ecdsa(Sha384)),
        ("p521", "p521", Ecdsa(Sha512)),
        ("p256-no-attributes", "p256", Ecdsa(Sha256)),
        ("ed25519", "signer", Ed25519),
    ]
};

#[test]
fn the_signatures_of_openssl_are_valid() {
    for (name, signer, algorithm) in VALID {
        let found = check(&data(&format!("{name}.p7s")), MESSAGE).unwrap();
        assert_eq!(found.algorithm, algorithm, "{name}");
        assert_eq!(found.certificate, certificate(signer), "{name}");
    }
}

#[test]
fn a_change_of_one_bit_makes_a_signature_invalid() {
    for (name, ..) in VALID {
        let cms = data(&format!("{name}.p7s"));
        let parsed = SignedData::from_der(&cms).unwrap();
        let mut message = MESSAGE.to_vec();
        for at in 0..message.len() {
            message[at] ^= 1 << (at % 8);
            assert!(check(&cms, &message).is_err(), "{name}, byte {at}");
            message[at] ^= 1 << (at % 8);
        }
        let mut signed_parts = vec![parsed.signer.signature.to_vec()];
        signed_parts.extend(
            parsed
                .signer
                .attributes
                .map(|attributes| attributes.signed[2..].to_vec()),
        );
        for part in signed_parts {
            for at in positions(&cms, &part).step_by(5) {
                let mut changed = cms.clone();
                changed[at] ^= 1;
                let passes = SignedData::from_der(&changed)
                    .is_ok_and(|cms| cms.verify(oid::DATA, MESSAGE, &BuiltinVerifier).is_ok());
                assert!(!passes, "{name}, byte {at}");
            }
        }
    }
}

#[test]
fn a_weak_or_an_old_algorithm_is_not_valid() {
    let error = |name| check(&data(name), MESSAGE).unwrap_err();
    assert_eq!(error("rsa1024.p7s"), CmsError::Verify(VerifyError::WeakKey));
    assert_eq!(
        error("rsa-sha1.p7s"),
        CmsError::Verify(VerifyError::Unsupported)
    );
}

#[test]
fn an_ecdsa_signature_with_numbers_out_of_range_is_not_valid() {
    let key = certificate("p256");
    let cms = data("p256-no-attributes.p7s");
    let whole = SignedData::from_der(&cms).unwrap().signer.signature;
    let mut parts = Reader::new(whole).enter(SEQUENCE).unwrap();
    let r = parts.whole(INTEGER).unwrap();
    let s = parts.whole(INTEGER).unwrap();
    let verify = |signature: &[u8]| {
        BuiltinVerifier.verify(
            key.public_key(),
            SignatureAlgorithm::Ecdsa(HashAlgorithm::Sha256),
            MESSAGE,
            signature,
        )
    };
    let order = [
        &[INTEGER, 33, 0][..],
        &[0xFF; 4],
        &[0; 4],
        &[0xFF; 8],
        &[
            0xBC, 0xE6, 0xFA, 0xAD, 0xA7, 0x17, 0x9E, 0x84, 0xF3, 0xB9, 0xCA, 0xC2, 0xFC, 0x63,
            0x25, 0x51,
        ],
    ]
    .concat();
    let zero = [INTEGER, 1, 0];
    let long = [&[INTEGER, 34, 1][..], &[0; 33]].concat();
    assert_eq!(verify(&sequence(&[r, s])), Ok(()));
    for signature in [
        sequence(&[&zero, s]),
        sequence(&[r, &zero]),
        sequence(&[&zero, &zero]),
        sequence(&[&order, s]),
        sequence(&[r, &order]),
        sequence(&[&long, s]),
        sequence(&[s, r]),
        sequence(&[r]),
        sequence(&[r, s, &zero]),
        [&sequence(&[r, s])[..], &[0]].concat(),
        Vec::new(),
    ] {
        assert_eq!(verify(&signature), Err(VerifyError::Invalid));
    }
}

#[test]
fn a_malformed_key_does_not_pass() {
    let PublicKey::Rsa { modulus, exponent } = certificate("rsa").public_key().clone() else {
        panic!("the certificate has an RSA key");
    };
    let cms = data("rsa-pkcs1.p7s");
    let signature = SignedData::from_der(&cms).unwrap().signer.signature;
    let mut even = modulus.clone();
    even[255] &= 0xFE;
    let rsa = |modulus: &[u8], exponent: &[u8]| PublicKey::Rsa {
        modulus: modulus.to_vec(),
        exponent: exponent.to_vec(),
    };
    let ecdsa = |curve, point: Vec<u8>| PublicKey::Ecdsa { curve, point };
    let on_no_curve = [&[4][..], &[1; 64]].concat();
    use VerifyError::{Invalid, Unsupported, WeakKey};
    for (key, algorithm, error) in [
        (rsa(&[], &[]), RSA, WeakKey),
        (rsa(&modulus[..255], &exponent), RSA, WeakKey),
        (rsa(&even, &exponent), RSA, Unsupported),
        (rsa(&modulus, &[]), RSA, Unsupported),
        (rsa(&modulus, &[1]), RSA, Unsupported),
        (rsa(&modulus, &[2]), RSA, Unsupported),
        (rsa(&[0xFF; 1025], &exponent), RSA, Unsupported),
        (ecdsa(Curve::P256, Vec::new()), ECDSA, Unsupported),
        (ecdsa(Curve::P256, vec![0]), ECDSA, Unsupported),
        (ecdsa(Curve::P256, on_no_curve), ECDSA, Invalid),
        (PublicKey::Other(Vec::new()), RSA, Unsupported),
        (rsa(&modulus, &exponent), ECDSA, Unsupported),
    ] {
        let found = BuiltinVerifier.verify(&key, algorithm, MESSAGE, signature);
        assert_eq!(found, Err(error), "{key:?}");
    }
    let key = rsa(&modulus, &exponent);
    for signature in [&[][..], &signature[1..], &modulus, &[0; 256]] {
        assert_eq!(
            BuiltinVerifier.verify(&key, RSA, MESSAGE, signature),
            Err(Invalid)
        );
    }
    let salt_too_long = SignatureAlgorithm::RsaPss {
        hash: HashAlgorithm::Sha256,
        salt_len: usize::MAX,
    };
    assert_eq!(
        BuiltinVerifier.verify(&key, salt_too_long, MESSAGE, signature),
        Err(Invalid)
    );
}

/// The block that an RSA signature with 2048 bits must open to (RFC 8017,
/// 9.2), when the hash algorithm has these `parameters`.
fn pkcs1_block(message: &[u8], parameters: &[u8]) -> Vec<u8> {
    let hash = HashAlgorithm::Sha256;
    let algorithm = sequence(&[&writer::oid(hash.oid()), parameters]);
    let info = sequence(&[&algorithm, &writer::octets(&hash.digest(message))]);
    let filler = vec![0xFF; 256 - 3 - info.len()];
    [&[0, 1], &filler[..], &[0], &info].concat()
}

#[test]
fn zeros_in_front_do_not_change_an_rsa_key() {
    let PublicKey::Rsa { modulus, exponent } = certificate("rsa").public_key().clone() else {
        panic!("the certificate has an RSA key");
    };
    let cms = data("rsa-pkcs1.p7s");
    let signature = SignedData::from_der(&cms).unwrap().signer;
    let signed = signature.attributes.unwrap().signed;
    let verify = |modulus: &[u8], exponent: &[u8], algorithm, message: &[u8], signature: &[u8]| {
        let (modulus, exponent) = (modulus.to_vec(), exponent.to_vec());
        let key = PublicKey::Rsa { modulus, exponent };
        BuiltinVerifier.verify(&key, algorithm, message, signature)
    };
    let with_zeros = |number: &[u8]| [&[0; 3], number].concat();
    let long_key = (with_zeros(&modulus), with_zeros(&exponent));
    assert_eq!(
        verify(&long_key.0, &long_key.1, RSA, &signed, signature.signature),
        Ok(())
    );

    let block = pkcs1_block(MESSAGE, &writer::null());
    for exponent in [&[1][..], &[0, 1], &[0, 0, 0, 1], &[0], &[0, 0], &[0, 2]] {
        let found = verify(&modulus, exponent, RSA, MESSAGE, &block);
        assert_eq!(found, Err(VerifyError::Unsupported), "{exponent:?}");
    }
}

#[test]
fn a_short_rsa_modulus_with_zeros_in_front_is_too_weak() {
    let pss = SignatureAlgorithm::RsaPss {
        hash: HashAlgorithm::Sha256,
        salt_len: 32,
    };
    let short = [&[0; 256][..], &[1, 1]].concat();
    for algorithm in [pss, RSA] {
        for modulus in [&short[..], &[0; 256], &[0; 2048]] {
            let key = PublicKey::Rsa {
                modulus: modulus.to_vec(),
                exponent: vec![3],
            };
            let found = BuiltinVerifier.verify(&key, algorithm, MESSAGE, &[0, 1]);
            assert_eq!(found, Err(VerifyError::WeakKey), "{algorithm:?}");
        }
    }
}

/// Returns `digit` * 2^`bits`, which has 2048 bits.
fn shifted(digit: u8, bits: usize) -> Vec<u8> {
    let mut number = vec![0; 256];
    number[255 - bits / 8] = digit << (bits % 8);
    number
}

fn difference(large: &[u8], small: &[u8]) -> Vec<u8> {
    let mut difference = large.to_vec();
    let mut borrow = 0;
    for (digit, part) in difference.iter_mut().zip(small).rev() {
        let rest = 0x100 + i32::from(*digit) - i32::from(*part) - borrow;
        *digit = rest as u8;
        borrow = i32::from(rest < 0x100);
    }
    difference
}

#[test]
fn an_rsa_signature_names_its_hash_with_a_null_parameter() {
    let hash = HashAlgorithm::Sha256;
    let mut messages = (0u8..).map(|byte| [byte]);
    let message = messages
        .find(|message| hash.digest(message)[31] % 2 == 1)
        .unwrap();
    let signature = shifted(3, 681);
    let cube_of_signature = shifted(27, 3 * 681);
    let verify = |parameters: &[u8]| {
        let block = pkcs1_block(&message, parameters);
        let modulus = difference(&cube_of_signature, &block);
        let exponent = vec![3];
        let key = PublicKey::Rsa { modulus, exponent };
        BuiltinVerifier.verify(&key, RSA, &message, &signature)
    };
    assert_eq!(verify(&writer::null()), Ok(()));
    assert_eq!(verify(&[]), Err(VerifyError::Invalid));
}

#[test]
fn a_signature_of_another_certificate_is_not_valid() {
    let cms = data("rsa-pkcs1-sha512.p7s");
    let mut parsed = SignedData::from_der(&cms).unwrap();
    let attributes = parsed.signer.attributes.as_mut().unwrap();
    let mut digest = attributes.certificates[0].digest.to_vec();
    digest[0] ^= 1;
    attributes.certificates[0].digest = &digest;
    let found = parsed.verify(oid::DATA, MESSAGE, &BuiltinVerifier);
    assert_eq!(found.unwrap_err(), CmsError::WrongCertificate);

    let mut parsed = SignedData::from_der(&cms).unwrap();
    let own = certificate("rsa");
    parsed
        .path_certificates
        .retain(|certificate| *certificate != own);
    let found = parsed.verify(oid::DATA, MESSAGE, &BuiltinVerifier);
    assert_eq!(found.unwrap_err(), CmsError::WrongCertificate);
}

#[test]
fn a_timestamp_of_openssl_covers_the_digest_of_the_message() {
    let cms = data("timestamp.p7s");
    let token = SignedData::from_der(&cms).unwrap();
    let content = token.content.unwrap();
    let signer = token
        .verify(oid::TST_INFO, content, &BuiltinVerifier)
        .unwrap();
    assert!(signer.certificate.stamps_time());
    assert!(!certificate("rsa").stamps_time());
    let stamp = TimeStamp::from_der(content).unwrap();
    assert_eq!(stamp.hash, Some(HashAlgorithm::Sha256));
    assert_eq!(stamp.digest, HashAlgorithm::Sha256.digest(MESSAGE));
    let error = token.verify(oid::DATA, content, &BuiltinVerifier);
    assert_eq!(error.unwrap_err(), CmsError::WrongContentType);
}

#[test]
fn a_signature_of_a_key_backend_is_valid() {
    let key = Ed25519Backend::new([7; 32], [data("signer.der"), data("issuing.der")]);
    let digest = HashAlgorithm::Sha512.digest(MESSAGE);
    let cms = signed_data(&key, &certificate("signer"), &digest).unwrap();
    let signer = check(&cms, MESSAGE).unwrap();
    assert_eq!(signer.certificate, certificate("signer"));
    assert_eq!(check(&cms, b"other").unwrap_err(), CmsError::WrongDigest);
}

fn edit(der: &[u8], path: &[usize], change: &dyn Fn(&[u8]) -> Vec<u8>) -> Vec<u8> {
    let whole = Reader::new(der).any().unwrap();
    let Some((&number, path)) = path.split_first() else {
        return writer::tlv(whole.tag, &change(whole.value));
    };
    let mut parts = Reader::new(whole.value);
    let mut out = Vec::new();
    for at in 0.. {
        if parts.is_empty() {
            break;
        }
        let part = parts.any().unwrap().whole;
        match at == number {
            true => out.extend(edit(part, path, change)),
            false => out.extend_from_slice(part),
        }
    }
    writer::tlv(whole.tag, &out)
}

fn append(der: &[u8], path: &[usize], more: &[u8]) -> Vec<u8> {
    edit(der, path, &|value| [value, more].concat())
}

const SIGNED_DATA: &[usize] = &[1, 0];
const DIGEST_ALGORITHMS: &[usize] = &[1, 0, 1];
const CERTIFICATES: &[usize] = &[1, 0, 3];
const SIGNER: &[usize] = &[1, 0, 4, 0];
const SIGNER_DIGEST_ALGORITHM: &[usize] = &[1, 0, 4, 0, 2];
const ATTRIBUTES: &[usize] = &[1, 0, 4, 0, 3];
const SIGNATURE_ALGORITHM: &[usize] = &[1, 0, 4, 0, 4];

fn ed25519_signature() -> Vec<u8> {
    let key = Ed25519Backend::new([7; 32], [data("signer.der"), data("issuing.der")]);
    let digest = HashAlgorithm::Sha512.digest(MESSAGE);
    signed_data(&key, &certificate("signer"), &digest).unwrap()
}

fn sign_again(cms: &[u8]) -> Vec<u8> {
    let key = Ed25519Backend::new([7; 32], Vec::new());
    let mut part = cms;
    for &number in ATTRIBUTES {
        let mut parts = Reader::new(Reader::new(part).any().unwrap().value);
        for _ in 0..number {
            parts.any().unwrap();
        }
        part = parts.any().unwrap().whole;
    }
    let attributes = writer::tlv(SET, Reader::new(part).any().unwrap().value);
    let signature = key.sign(&attributes).unwrap();
    edit(cms, &[SIGNER, &[5]].concat(), &|_| signature.clone())
}

fn attribute(cms: &[u8], id: &[u8]) -> usize {
    let attributes = SignedData::from_der(cms).unwrap().signer.attributes;
    let signed = attributes.unwrap().signed;
    let mut parts = Reader::new(&signed).enter(SET).unwrap();
    (0..)
        .find(|_| parts.enter(SEQUENCE).unwrap().value(OID).unwrap() == id)
        .unwrap()
}

fn is_valid(cms: &[u8]) -> bool {
    SignedData::from_der(cms)
        .is_ok_and(|cms| cms.verify(oid::DATA, MESSAGE, &BuiltinVerifier).is_ok())
}

#[test]
fn more_data_in_a_signature_is_refused() {
    let cms = ed25519_signature();
    assert!(is_valid(&sign_again(&cms)));
    let of_certificate = attribute(&cms, oid::SIGNING_CERTIFICATE_V2);
    let named = |path: &[usize]| [ATTRIBUTES, &[of_certificate], path].concat();
    let accepted: Vec<&str> = [
        ("ContentInfo", vec![]),
        ("the content of ContentInfo", vec![1]),
        ("SignedData", SIGNED_DATA.to_vec()),
        ("EncapsulatedContentInfo", [SIGNED_DATA, &[2]].concat()),
        ("SignerInfo", SIGNER.to_vec()),
        ("IssuerAndSerialNumber", [SIGNER, &[1]].concat()),
        ("the digest algorithm", SIGNER_DIGEST_ALGORITHM.to_vec()),
        ("the signature algorithm", SIGNATURE_ALGORITHM.to_vec()),
        ("Attribute", named(&[])),
        ("the values of SigningCertificateV2", named(&[1])),
        ("SigningCertificateV2", named(&[1, 0])),
        ("ESSCertIDv2", named(&[1, 0, 0, 0])),
    ]
    .into_iter()
    .filter(|(_, path)| is_valid(&sign_again(&append(&cms, path, &[NULL, 0, NULL, 0]))))
    .map(|(name, _)| name)
    .collect();
    assert_eq!(accepted, [""; 0]);
}

#[test]
fn the_digest_algorithm_of_the_signer_is_in_the_list() {
    let cms = ed25519_signature();
    let sha256 = sequence(&[&writer::oid(oid::SHA256), &writer::null()]);
    let sha512 = sequence(&[&writer::oid(oid::SHA512), &writer::null()]);
    let with = |list: &[&[u8]]| edit(&cms, DIGEST_ALGORITHMS, &|_| list.concat());
    assert!(is_valid(&with(&[&sha512])));
    assert!(is_valid(&with(&[&sha256, &sha512])));
    let found = [
        is_valid(&with(&[&sha256])),
        is_valid(&with(&[])),
        is_valid(&with(&[&sha512, &[NULL, 0]])),
    ];
    assert_eq!(found, [false; 3]);
}

#[test]
fn an_ed25519_signature_has_a_sha512_digest() {
    let cms = ed25519_signature();
    let of_digest = attribute(&cms, oid::MESSAGE_DIGEST);
    let with = |hash: HashAlgorithm| {
        let id = sequence(&[&writer::oid(hash.oid())]);
        let cms = edit(&cms, DIGEST_ALGORITHMS, &|_| id.clone());
        let cms = edit(&cms, SIGNER_DIGEST_ALGORITHM, &|_| writer::oid(hash.oid()));
        let value = [ATTRIBUTES, &[of_digest, 1, 0]].concat();
        is_valid(&sign_again(&edit(&cms, &value, &|_| hash.digest(MESSAGE))))
    };
    assert!(with(HashAlgorithm::Sha512));
    assert!(!with(HashAlgorithm::Sha256));
    assert!(!with(HashAlgorithm::Sha384));
}

#[test]
fn a_pss_signature_has_the_trailer_of_rfc_8017() {
    let cms = data("rsa-pss.p7s");
    let parameters = [SIGNATURE_ALGORITHM, &[1]].concat();
    let with = |more: &[u8]| is_valid(&append(&cms, &parameters, more));
    let trailer = |number| writer::tlv(context(3), &writer::small_integer(number));
    assert!(with(&[]));
    assert!(with(&trailer(1)));
    let found = [
        with(&trailer(2)),
        with(&writer::tlv(context(3), &[INTEGER, 1, 1, NULL, 0])),
        with(&[NULL, 0]),
    ];
    assert_eq!(found, [false; 3]);
}

/// In RFC 5035 (5.4.1), the first identifier names the certificate of the
/// signer, and the others limit the certificates of its path.
#[test]
fn a_signature_can_name_the_certificates_of_its_path() {
    let cms = ed25519_signature();
    let of_certificate = attribute(&cms, oid::SIGNING_CERTIFICATE_V2);
    let list = [ATTRIBUTES, &[of_certificate, 1, 0, 0]].concat();
    let length_with = |digest: &[u8]| {
        let id = sequence(&[&writer::octets(digest)]);
        let signed = sign_again(&append(&cms, &list, &id));
        let cms = SignedData::from_der(&signed).unwrap();
        let signer = cms.verify(oid::DATA, MESSAGE, &BuiltinVerifier).unwrap();
        TrustAnchors::new([certificate("root")])
            .path(
                &signer.certificate,
                &cms.path_certificates,
                IN_2026,
                &BuiltinVerifier,
            )
            .map(|path| path.len())
    };
    let issuing = HashAlgorithm::Sha256.digest(&data("issuing.der"));
    assert_eq!(length_with(&issuing), Ok(3));
    assert_eq!(length_with(&[0; 32]), Err(PathError::NoTrustedIssuer));
}

#[test]
fn a_damaged_certificate_other_than_the_one_of_the_signer_is_left_out() {
    let cms = ed25519_signature();
    let damaged = |number: usize| {
        let validity = [CERTIFICATES, &[number, 0, 4]].concat();
        edit(&cms, &validity, &|_| vec![NULL, 0])
    };
    assert!(is_valid(&damaged(1)));
    assert!(SignedData::from_der(&damaged(0)).is_err());
}

#[test]
fn a_time_stamp_has_the_form_of_rfc_3161() {
    let cms = data("timestamp.p7s");
    let token = SignedData::from_der(&cms).unwrap();
    let info = token.content.unwrap();
    let time = |text: &[u8]| TimeStamp::from_der(&edit(info, &[4], &|_| text.to_vec()));
    let whole = time(b"20260602000000Z").unwrap();
    assert_eq!(time(b"20260602000000.5Z").unwrap(), whole);
    assert_eq!(time(b"20260602000000.123456Z").unwrap(), whole);
    let accepted: Vec<&str> = [
        ("letters", time(b"20260602000000.BADZ")),
        ("a point only", time(b"20260602000000.Z")),
        ("two points", time(b"20260602000000.1.2Z")),
        ("second 60", time(b"20260602000060Z")),
        ("no zone", time(b"20260602000000.5")),
        (
            "version 99",
            TimeStamp::from_der(&edit(info, &[0], &|_| vec![99])),
        ),
        (
            "more data in the imprint",
            TimeStamp::from_der(&append(info, &[2], &[NULL, 0])),
        ),
        (
            "more data at the end",
            TimeStamp::from_der(&append(info, &[], &[NULL, 0])),
        ),
        (
            "more data after the value",
            TimeStamp::from_der(&[info, &[NULL, 0]].concat()),
        ),
    ]
    .into_iter()
    .filter(|(_, stamp)| stamp.is_ok())
    .map(|(name, _)| name)
    .collect();
    assert_eq!(accepted, [""; 0]);
}

#[test]
fn every_part_of_a_value_reads_without_a_panic() {
    for name in ["rsa-pss.p7s", "p384.p7s", "timestamp.p7s", "tsa.der"] {
        let whole = data(name);
        for end in 0..whole.len() {
            assert!(SignedData::from_der(&whole[..end]).is_err(), "{name}");
            assert!(Certificate::from_der(&whole[..end]).is_err(), "{name}");
        }
        for at in 0..whole.len() {
            for value in [0, 1, 0x7F, 0x80, 0x84, 0xFF] {
                let mut changed = whole.clone();
                changed[at] = value;
                let _ = SignedData::from_der(&changed);
                let _ = Certificate::from_der(&changed);
                let _ = TimeStamp::from_der(&changed);
            }
        }
    }
}

fn path(signer: &str, others: &[&str], time: i64) -> std::result::Result<usize, PathError> {
    let anchors = TrustAnchors::new([certificate("root")]);
    let others: Vec<Certificate> = others.iter().map(|name| certificate(name)).collect();
    anchors
        .path(&certificate(signer), &others, time, &BuiltinVerifier)
        .map(|path| path.len())
}

#[test]
fn a_path_leads_through_the_issuers_to_a_trusted_certificate() {
    for signer in ["rsa", "rsa2049", "p256", "p384", "p521", "signer"] {
        assert_eq!(
            path(signer, &["rsa", "issuing"], IN_2026),
            Ok(3),
            "{signer}"
        );
    }
    assert_eq!(
        path("tsa", &["rsa", "issuing"], IN_2026),
        Err(PathError::WrongPurpose)
    );
    let anchors = TrustAnchors::new([certificate("root")]);
    let others = vec![certificate("rsa"), certificate("issuing")];
    assert_eq!(
        anchors
            .path_for(
                &certificate("tsa"),
                &others,
                IN_2026,
                &BuiltinVerifier,
                crate::x509::Purpose::Timestamp,
            )
            .map(|p| p.len()),
        Ok(3)
    );
}

#[test]
fn a_path_with_a_fault_is_not_trusted() {
    let error = |signer, others: &[&str]| path(signer, others, IN_2026).unwrap_err();
    assert_eq!(error("root", &[]), PathError::NotASigner);
    assert_eq!(error("rsa", &[]), PathError::NoTrustedIssuer);
    assert_eq!(
        error("below-leaf", &["p256", "issuing"]),
        PathError::NotAnIssuer
    );
    assert_eq!(
        error("too-deep", &["sub-issuer", "short-path"]),
        PathError::NotAnIssuer
    );
    assert_eq!(error("expired", &["issuing"]), PathError::NotValidAtTime);
    assert_eq!(
        error("critical", &["issuing"]),
        PathError::UnknownCriticalExtension
    );

    let mut der = data("signer.der");
    let last = der.len() - 1;
    der[last] ^= 1;
    let forged = Certificate::from_der(&der).unwrap();
    let anchors = TrustAnchors::new([certificate("issuing")]);
    assert_eq!(
        anchors.path(&forged, &[], IN_2026, &BuiltinVerifier),
        Err(PathError::Signature(VerifyError::Invalid))
    );
}

#[test]
fn compressed_ecdsa_keys_verify_and_reject_invalid_points() {
    use HashAlgorithm::{Sha256, Sha384, Sha512};
    use SignatureAlgorithm::Ecdsa;

    let anchors = TrustAnchors::new([certificate("root-compressed")]);
    for (name, algorithm, expected_prefix, expected_len) in [
        ("p256-compressed", Ecdsa(Sha256), 0x02u8, 33usize),
        ("p384-compressed", Ecdsa(Sha384), 0x03u8, 49usize),
        ("p521-compressed", Ecdsa(Sha512), 0x03u8, 67usize),
    ] {
        let cert = certificate(name);
        let PublicKey::Ecdsa { point, .. } = cert.public_key() else {
            panic!("expected ECDSA key for {name}");
        };
        assert_eq!(point.first().copied(), Some(expected_prefix), "{name}");
        assert_eq!(point.len(), expected_len, "{name}");

        let found = check(&data(&format!("{name}.p7s")), MESSAGE).unwrap();
        assert_eq!(found.algorithm, algorithm, "{name}");
        assert_eq!(found.certificate, cert, "{name}");

        let chain = anchors.path(&cert, &[], IN_2026, &BuiltinVerifier).unwrap();
        assert_eq!(chain.len(), 2, "{name}");
    }

    for (name, curve, algorithm, len, non_residue_byte) in [
        ("p256", Curve::P256, Ecdsa(Sha256), 32usize, 1u8),
        ("p384", Curve::P384, Ecdsa(Sha384), 48usize, 1u8),
        ("p521", Curve::P521, Ecdsa(Sha512), 66usize, 3u8),
    ] {
        let cert = certificate(name);
        let PublicKey::Ecdsa { point, .. } = cert.public_key() else {
            panic!("expected ECDSA key for {name}");
        };
        let cms = data(&format!("{name}.p7s"));
        let parsed = SignedData::from_der(&cms).unwrap();
        let signed = parsed.signer.attributes.unwrap().signed;
        let signature = parsed.signer.signature;

        let mut compressed = Vec::with_capacity(1 + len);
        compressed.push(0x02 | (point[2 * len] & 1));
        compressed.extend_from_slice(&point[1..1 + len]);
        assert_eq!(
            curve.uncompressed_point(&compressed).as_deref(),
            Some(point.as_slice()),
            "{name} decompresses to exact uncompressed point"
        );
        assert_eq!(
            curve.uncompressed_point(point).as_deref(),
            Some(point.as_slice()),
            "{name} validates uncompressed point"
        );
        let compressed_key = PublicKey::Ecdsa {
            curve,
            point: compressed.clone(),
        };
        assert_eq!(
            BuiltinVerifier.verify(&compressed_key, algorithm, &signed, signature),
            Ok(()),
            "{name} compressed"
        );

        let mut flipped_parity = compressed.clone();
        flipped_parity[0] ^= 1;
        assert_eq!(
            BuiltinVerifier.verify(
                &PublicKey::Ecdsa {
                    curve,
                    point: flipped_parity,
                },
                algorithm,
                &signed,
                signature,
            ),
            Err(VerifyError::Invalid),
            "{name} flipped parity"
        );

        let mut non_residue = vec![0u8; 1 + len];
        non_residue[0] = 0x02;
        non_residue[len] = non_residue_byte;
        let mut non_residue_odd = non_residue.clone();
        non_residue_odd[0] = 0x03;

        let mut x_ge_p = vec![0xFFu8; 1 + len];
        x_ge_p[0] = 0x02;
        let mut x_ge_p_odd = x_ge_p.clone();
        x_ge_p_odd[0] = 0x03;

        let mut inf_uncompressed = vec![0u8; 1 + 2 * len];
        inf_uncompressed[0] = 0x04;

        for bad_point in [
            non_residue,
            non_residue_odd,
            x_ge_p,
            x_ge_p_odd,
            inf_uncompressed,
        ] {
            assert_eq!(curve.uncompressed_point(&bad_point), None, "{name}");
            assert_eq!(
                BuiltinVerifier.verify(
                    &PublicKey::Ecdsa {
                        curve,
                        point: bad_point,
                    },
                    algorithm,
                    &signed,
                    signature,
                ),
                Err(VerifyError::Invalid),
                "{name} invalid point"
            );
        }

        let mut bad_prefix_00 = compressed.clone();
        bad_prefix_00[0] = 0x00;
        let mut bad_prefix_05 = compressed.clone();
        bad_prefix_05[0] = 0x05;
        let short = compressed[..len].to_vec();
        let mut long = compressed.clone();
        long.push(0);

        for unsupported_point in [vec![0x00], bad_prefix_00, bad_prefix_05, short, long] {
            assert_eq!(curve.uncompressed_point(&unsupported_point), None, "{name}");
            assert_eq!(
                BuiltinVerifier.verify(
                    &PublicKey::Ecdsa {
                        curve,
                        point: unsupported_point,
                    },
                    algorithm,
                    &signed,
                    signature,
                ),
                Err(VerifyError::Unsupported),
                "{name} unsupported encoding"
            );
        }
    }
}
