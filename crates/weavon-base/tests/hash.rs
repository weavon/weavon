//! SHA-256, SHA-384, and SHA-512 against the NIST examples, in one call and in parts.

use weavon_base::hash::{Digest32, Digest48, Digest64, HexError, Sha256, Sha384, Sha512};

#[test]
fn nist_short_messages() {
    assert_eq!(
        Sha256::digest(b"").to_string(),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        Sha512::digest(b"").to_string(),
        "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
    );
    assert_eq!(
        Sha256::digest(b"abc").to_string(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        Sha512::digest(b"abc").to_string(),
        "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
    );
    assert_eq!(
        Sha384::digest(b"").to_string(),
        "38b060a751ac96384cd9327eb1b1e36a21fdb71114be07434c0cc7bf63f6e1da274edebfe76f65fbd51ad2f14898b95b"
    );
    assert_eq!(
        Sha384::digest(b"abc").to_string(),
        "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
    );
    assert_eq!(
        Sha384::digest(
            b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmn\
              hijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"
        )
        .to_string(),
        "09330c33f71147e83d192fc782cd1b4753111b173b3b05d22fa08086e3b0f712fcc7c71a557e2db966c3e9fa91746039"
    );
    let mid = Sha384::digest(b"abc");
    assert_eq!(Digest48::from_hex(&mid.to_string()), Ok(mid));
}

#[test]
fn nist_million_a() {
    let mut a = Sha256::new();
    let mut b = Sha512::new();
    for _ in 0..1000 {
        a.update(&[b'a'; 1000]);
        b.update(&[b'a'; 1000]);
    }
    assert_eq!(
        a.finalize().to_string(),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
    assert_eq!(
        b.finalize().to_string(),
        "e718483d0ce769644e2e42c7bc15b4638e1f98b13b2044285632a803afa973ebde0ff244877ea60a4cb0432ce577c31beb009c5c2c49aa2e4eadb217ad8cc09b"
    );
}

#[test]
fn canonical_hex_and_equality() {
    let digest = Sha256::digest(b"abc");
    let hex = format!("{digest:x}");
    assert_eq!(hex.parse(), Ok(digest));
    assert_eq!(
        Digest32::from_hex(&hex.to_uppercase()),
        Err(HexError::Digit)
    );
    assert_eq!(Digest32::from_hex(&hex[1..]), Err(HexError::Length));
    assert_eq!(Digest32::from_hex(&"é".repeat(32)), Err(HexError::Digit));
    let long = Sha512::digest(b"abc");
    assert_eq!(Digest64::from_hex(&long.to_string()), Ok(long));
    assert!(digest.ct_eq(&digest) && long.ct_eq(&long));
    for i in 0..64 {
        let mut altered = long.into_bytes();
        altered[i] ^= 1;
        assert!(!long.ct_eq(&Digest64::from_bytes(altered)));
        if i < 32 {
            let mut altered = digest.into_bytes();
            altered[i] ^= 1;
            assert!(!digest.ct_eq(&Digest32::from_bytes(altered)));
        }
    }
}

#[test]
fn padding_boundaries_and_empty_updates() {
    let data: [u8; 260] = core::array::from_fn(|i| i as u8);
    for n in 0..=260 {
        let data = &data[..n];
        let a = Sha256::digest(data);
        let b = Sha384::digest(data);
        let c = Sha512::digest(data);
        for width in [1, 3, 31, 63, 64, 65, 127, 128, 129] {
            let mut x = Sha256::new();
            let mut y = Sha384::new();
            let mut z = Sha512::new();
            for piece in data.chunks(width) {
                x.update(piece);
                y.update(piece);
                z.update(piece);
                x.update(&[]);
                y.update(&[]);
                z.update(&[]);
            }
            assert_eq!(x.finalize(), a);
            assert_eq!(y.finalize(), b);
            assert_eq!(z.finalize(), c);
        }
    }
}
