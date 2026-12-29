//! The published vectors of FIPS 180-4 and RFC 4231.

mod common;

use common::TestResult;
use weavon_review_manifest::{
    BlockKind, HmacSha256, NormalizedText, ReviewKey, Sha256, Sha256Digest, constant_time_eq,
};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hmac(key: &[u8], message: &[u8]) -> String {
    let mut hmac = HmacSha256::new(key);
    hmac.update(message);
    hex(&hmac.finalize())
}

#[test]
fn sha256_gives_the_fips_180_4_digests() {
    let million = "a".repeat(1_000_000);
    let cases = [
        (
            "",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            "abc",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
        (
            "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
        ),
        (
            "abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmn\
             hijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu",
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1",
        ),
        (
            million.as_str(),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0",
        ),
    ];
    for (message, digest) in cases {
        assert_eq!(Sha256Digest::of(message.as_bytes()).to_string(), digest);
    }
}

/// The digests of `hashlib` in Python for the message `(7 * i + 3) mod 256`,
/// with lengths around the limits of a block and of the padding.
const LENGTHS: [(usize, &str); 15] = [
    (
        0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        1,
        "084fed08b978af4d7d196a7446a86b58009e636b611db16211b65a9aadff29c5",
    ),
    (
        55,
        "e7313d333c272e639f790978283f9eb392e843d0f29b7016828bb1daa4aac70b",
    ),
    (
        56,
        "4324d65f3c103567f5589c710bc08f8523f929a9272e3af36fc968e52abc6c27",
    ),
    (
        57,
        "35df609437dcfea3279283ab79fd554e2bf78f8f7ae2de532d8ee300b09e8f73",
    ),
    (
        63,
        "81c80242132f230c3bd41b3e63bbcff16107339549214a99614ff26664625055",
    ),
    (
        64,
        "39e3d7b6b5d075d37d053ad89b24b41bef4f3c29760c84447cab3f3be1882241",
    ),
    (
        65,
        "aacca6ff74fdbb296d165a45cecfa04e5127bc008770fbbdd48006f2d2fae95e",
    ),
    (
        111,
        "67d9492e628fd376e0b2efec8ca2b99b123e202cf620deb270728df979b2f73e",
    ),
    (
        119,
        "9ce7368e4daf32341631b492e80359dc9f594b48453cd0dd5bf0b19279cc177e",
    ),
    (
        120,
        "7836b787757e95e58b3ca5aec90b1b004e8deba1e50e9675af9cabf1a13a04b5",
    ),
    (
        127,
        "a8d23e75d936f303d248888d9b165ee543f4cbafcad3c9dd2a79bd84faa11d07",
    ),
    (
        128,
        "d2742f1f4ac6bb7ca2b239ee18402ba8b3f9f8e652d2a72973c2b9ba11c08cf6",
    ),
    (
        129,
        "307f8fc2c1622b92762e818d39a185d4d667ad49a4b07ceae1f4afa008a93ec4",
    ),
    (
        1000,
        "1e9bc38cbf860b9ec31918b065f9b52476c549a782e0e7990bed8ce3868d2371",
    ),
];

#[test]
fn sha256_pads_each_length_at_a_block_limit() {
    for (len, digest) in LENGTHS {
        let message: Vec<u8> = (0..len).map(|i| (i * 7 + 3) as u8).collect();
        assert_eq!(
            Sha256Digest::of(&message).to_string(),
            digest,
            "{len} bytes"
        );
    }
}

#[test]
fn sha256_does_not_depend_on_the_split_of_the_message() {
    let message: Vec<u8> = (0..300).map(|i| (i % 251) as u8).collect();
    let whole = Sha256Digest::of(&message);
    for step in [1, 3, 63, 64, 65, 127, 128, 129] {
        let mut hasher = Sha256::new();
        for chunk in message.chunks(step) {
            hasher.update(chunk);
            hasher.update(&[]);
        }
        assert_eq!(hasher.finalize(), whole, "chunks of {step} bytes");
    }
}

#[test]
fn hmac_gives_the_tags_of_rfc_4231_cases_1_to_7() {
    let counting: Vec<u8> = (0x01..=0x19).collect();
    let cases: [(&[u8], &[u8], &str); 7] = [
        (
            &[0x0b; 20],
            b"Hi There",
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7",
        ),
        (
            b"Jefe",
            b"what do ya want for nothing?",
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
        ),
        (
            &[0xaa; 20],
            &[0xdd; 50],
            "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe",
        ),
        (
            &counting,
            &[0xcd; 50],
            "82558a389a443c0ea4cc819899f2083a85f0faa3e578f8077a2e3ff46729665b",
        ),
        (
            &[0x0c; 20],
            b"Test With Truncation",
            "a3b6167473100ee06e0c796c2955552b",
        ),
        (
            &[0xaa; 131],
            b"Test Using Larger Than Block-Size Key - Hash Key First",
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54",
        ),
        (
            &[0xaa; 131],
            b"This is a test using a larger than block-size key and a larger than \
              block-size data. The key needs to be hashed before being used by the \
              HMAC algorithm.",
            "9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2",
        ),
    ];
    for (number, (key, message, tag)) in (1..).zip(cases) {
        assert_eq!(&hmac(key, message)[..tag.len()], tag, "case {number}");
    }
}

#[test]
fn a_comparison_finds_a_difference_in_each_byte() {
    let left = [0x5A; 32];
    assert!(constant_time_eq(&left, &left));
    for at in 0..32 {
        for bit in 0..8 {
            let mut right = left;
            right[at] ^= 1 << bit;
            assert!(!constant_time_eq(&left, &right), "byte {at}, bit {bit}");
        }
    }
}

#[test]
fn a_digest_reads_only_its_own_form() -> TestResult {
    let digest = Sha256Digest::of(b"abc");
    let text = digest.to_string();
    assert_eq!(text.parse::<Sha256Digest>()?, digest);
    for bad in [
        &text[1..],
        &text.to_uppercase(),
        &format!("{text}\n"),
        &"é".repeat(32),
    ] {
        assert!(bad.parse::<Sha256Digest>().is_err(), "{bad:?}");
    }
    Ok(())
}

#[test]
fn a_tag_is_the_hmac_of_the_block_identifier_and_the_text() -> TestResult {
    let bytes: [u8; 32] = std::array::from_fn(|i| i as u8);
    let key = ReviewKey::from_random_bytes(bytes)?;
    let text = NormalizedText::new(BlockKind::Para, "Hello  world");
    let tag = key.tag(&"blk_0001".parse()?, &text);
    assert_eq!(tag.to_string(), hmac(&bytes, b"blk_0001\0Hello world"));
    Ok(())
}

#[test]
fn a_key_survives_its_file_and_never_prints() -> TestResult {
    let key = common::key()?;
    let file = key.to_key_file();
    let read = ReviewKey::from_key_file(&file)?;
    let text = NormalizedText::new(BlockKind::Para, "text");
    let id = "blk_0001".parse()?;
    assert_eq!(read.tag(&id, &text), key.tag(&id, &text));
    assert_eq!(format!("{key:?}"), "ReviewKey(..)");
    assert!(ReviewKey::from_random_bytes([0; 32]).is_err());
    assert!(ReviewKey::from_key_file("").is_err());
    Ok(())
}

#[test]
fn a_tag_uses_one_nul_and_normalized_utf8() -> TestResult {
    let bytes: [u8; 32] = std::array::from_fn(|i| i as u8);
    let key = ReviewKey::from_random_bytes(bytes)?;
    let text = NormalizedText::new(BlockKind::Para, "Cafe\u{301}  狐");
    let tag = key.tag(&"blk_0001".parse()?, &text);
    assert_eq!(
        tag.to_string(),
        "e6efa0792342e14137035a33fb68ced138187c662cac885a2a7f2dca376a2856"
    );
    Ok(())
}
