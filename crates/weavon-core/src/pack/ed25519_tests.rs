use super::ed25519::testing::{
    decodes, decodes_to_small_order, equation_holds, group_order, identity_r_signature,
};
use super::{INDEX_DOMAIN, PACK_DOMAIN, PackError, PublicKey, Signature, SigningKey, sha512};

/// The test vectors of RFC 8032, section 7.1: the name, the secret key,
/// the public key, the message and the signature, in hexadecimal.
pub(super) const RFC_8032_VECTORS: [[&str; 5]; 5] = [
    [
        "1",
        "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
        "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
        "",
        concat!(
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46b",
            "d25bf5f0595bbe24655141438e7a100b",
        ),
    ],
    [
        "2",
        "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
        "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
        "72",
        concat!(
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c",
            "387b2eaeb4302aeeb00d291612bb0c00",
        ),
    ],
    [
        "3",
        "c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7",
        "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025",
        "af82",
        concat!(
            "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac18ff9b538d16f290ae67f760984dc659",
            "4a7c15e9716ed28dc027beceea1ec40a",
        ),
    ],
    [
        "1024",
        "f5e5767cf153319517630f226876b86c8160cc583bc013744c6bf255f5cc0ee5",
        "278117fc144c72340f67d0f2316e8386ceffbf2b2428c9c51fef7c597f1d426e",
        concat!(
            "08b8b2b733424243760fe426a4b54908632110a66c2f6591eabd3345e3e4eb98fa6e264bf09efe12ee50f8f54e9f77b1",
            "e355f6c50544e23fb1433ddf73be84d879de7c0046dc4996d9e773f4bc9efe5738829adb26c81b37c93a1b270b20329d",
            "658675fc6ea534e0810a4432826bf58c941efb65d57a338bbd2e26640f89ffbc1a858efcb8550ee3a5e1998bd177e93a",
            "7363c344fe6b199ee5d02e82d522c4feba15452f80288a821a579116ec6dad2b3b310da903401aa62100ab5d1a36553e",
            "06203b33890cc9b832f79ef80560ccb9a39ce767967ed628c6ad573cb116dbefefd75499da96bd68a8a97b928a8bbc10",
            "3b6621fcde2beca1231d206be6cd9ec7aff6f6c94fcd7204ed3455c68c83f4a41da4af2b74ef5c53f1d8ac70bdcb7ed1",
            "85ce81bd84359d44254d95629e9855a94a7c1958d1f8ada5d0532ed8a5aa3fb2d17ba70eb6248e594e1a2297acbbb39d",
            "502f1a8c6eb6f1ce22b3de1a1f40cc24554119a831a9aad6079cad88425de6bde1a9187ebb6092cf67bf2b13fd65f270",
            "88d78b7e883c8759d2c4f5c65adb7553878ad575f9fad878e80a0c9ba63bcbcc2732e69485bbc9c90bfbd62481d9089b",
            "eccf80cfe2df16a2cf65bd92dd597b0707e0917af48bbb75fed413d238f5555a7a569d80c3414a8d0859dc65a46128ba",
            "b27af87a71314f318c782b23ebfe808b82b0ce26401d2e22f04d83d1255dc51addd3b75a2b1ae0784504df543af8969b",
            "e3ea7082ff7fc9888c144da2af58429ec96031dbcad3dad9af0dcbaaaf268cb8fcffead94f3c7ca495e056a9b47acdb7",
            "51fb73e666c6c655ade8297297d07ad1ba5e43f1bca32301651339e22904cc8c42f58c30c04aafdb038dda0847dd988d",
            "cda6f3bfd15c4b4c4525004aa06eeff8ca61783aacec57fb3d1f92b0fe2fd1a85f6724517b65e614ad6808d6f6ee34df",
            "f7310fdc82aebfd904b01e1dc54b2927094b2db68d6f903b68401adebf5a7e08d78ff4ef5d63653a65040cf9bfd4aca7",
            "984a74d37145986780fc0b16ac451649de6188a7dbdf191f64b5fc5e2ab47b57f7f7276cd419c17a3ca8e1b939ae49e4",
            "88acba6b965610b5480109c8b17b80e1b7b750dfc7598d5d5011fd2dcc5600a32ef5b52a1ecc820e308aa342721aac09",
            "43bf6686b64b2579376504ccc493d97e6aed3fb0f9cd71a43dd497f01f17c0e2cb3797aa2a2f256656168e6c496afc5f",
            "b93246f6b1116398a346f1a641f3b041e989f7914f90cc2c7fff357876e506b50d334ba77c225bc307ba537152f3f161",
            "0e4eafe595f6d9d90d11faa933a15ef1369546868a7f3a45a96768d40fd9d03412c091c6315cf4fde7cb68606937380d",
            "b2eaaa707b4c4185c32eddcdd306705e4dc1ffc872eeee475a64dfac86aba41c0618983f8741c5ef68d3a101e8a3b8ca",
            "c60c905c15fc910840b94c00a0b9d0",
        ),
        concat!(
            "0aab4c900501b3e24d7cdf4663326a3a87df5e4843b2cbdb67cbf6e460fec350aa5371b1508f9f4528ecea23c436d94b",
            "5e8fcd4f681e30a6ac00a9704a188a03",
        ),
    ],
    [
        "SHA(abc)",
        "833fe62409237b9d62ec77587520911e9a759cec1d19755b7da901b96dca3d42",
        "ec172b93ad5e563bf4932c70e1245034c35467ef2efd4d64ebf819683467e2bf",
        concat!(
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd",
            "454d4423643ce80e2a9ac94fa54ca49f",
        ),
        concat!(
            "dc2a4459e7369633a52b1bf277839a00201009a3efbf3ecb69bea2186c26b58909351fc9ac90b3ecfdfbc7c66431e030",
            "3dca179c138ac17ad9bef1177331a704",
        ),
    ],
];

/// The eight points of small order, each in its canonical encoding, from
/// the curve equation of RFC 8032, section 5.1.
const SMALL_ORDER_POINTS: [&str; 8] = [
    "0100000000000000000000000000000000000000000000000000000000000000",
    "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
    "0000000000000000000000000000000000000000000000000000000000000080",
    "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
    "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
    "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc85",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
];

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

fn array<const N: usize>(text: &str) -> [u8; N] {
    hex(text).try_into().unwrap()
}

fn rfc_vector_test_3() -> (PublicKey, Vec<u8>, Signature) {
    let [_, _, public, message, signature] = RFC_8032_VECTORS[2];
    (
        PublicKey::from_bytes(array(public)),
        hex(message),
        Signature::from_bytes(array(signature)),
    )
}

#[test]
fn each_rfc_8032_vector_gives_its_public_key_and_signature() {
    for [name, secret, public, message, signature] in RFC_8032_VECTORS {
        let key = SigningKey::from_seed(array(secret));
        let message = hex(message);
        assert_eq!(
            key.public_key(),
            PublicKey::from_bytes(array(public)),
            "TEST {name}"
        );
        let signed = key.sign(&message);
        assert_eq!(
            signed,
            Signature::from_bytes(array(signature)),
            "TEST {name}"
        );
        key.public_key().verify(&message, &signed).unwrap();
    }
}

#[test]
fn the_message_of_test_sha_abc_is_the_sha512_of_abc() {
    let [name, _, _, message, _] = RFC_8032_VECTORS[4];
    assert_eq!(name, "SHA(abc)");
    assert_eq!(hex(message), sha512(b"abc"));
}

#[test]
fn a_flipped_bit_of_the_message_the_signature_or_the_key_fails() {
    let (public, message, signature) = rfc_vector_test_3();
    for bit in 0..message.len() * 8 {
        let mut changed = message.clone();
        changed[bit / 8] ^= 1 << (bit % 8);
        let error = public.verify(&changed, &signature).unwrap_err();
        assert!(
            matches!(error, PackError::BadSignature),
            "message bit {bit}"
        );
    }
    for byte in 0..64 {
        let bit = byte * 8 + byte % 8;
        let mut bytes = signature.to_bytes();
        bytes[bit / 8] ^= 1 << (bit % 8);
        let result = public.verify(&message, &Signature::from_bytes(bytes));
        assert!(
            matches!(result, Err(PackError::BadSignature)),
            "signature bit {bit}"
        );
    }
    for byte in 0..32 {
        let bit = byte * 8 + byte % 8;
        let mut bytes = *public.as_bytes();
        bytes[bit / 8] ^= 1 << (bit % 8);
        let result = PublicKey::from_bytes(bytes).verify(&message, &signature);
        assert!(
            matches!(result, Err(PackError::BadSignature)),
            "key bit {bit}"
        );
    }
}

#[test]
fn s_plus_l_passes_the_equation_and_fails_the_check() {
    let (public, message, signature) = rfc_vector_test_3();
    let mut bytes = signature.to_bytes();
    let order = group_order();
    let mut carry = 0u16;
    for (byte, l) in bytes[32..].iter_mut().zip(order) {
        let sum = u16::from(*byte) + u16::from(l) + carry;
        *byte = sum as u8;
        carry = sum >> 8;
    }
    let malleated = Signature::from_bytes(bytes);
    assert!(equation_holds(public.as_bytes(), &message, &malleated));
    assert!(matches!(
        public.verify(&message, &malleated),
        Err(PackError::BadSignature)
    ));
}

#[test]
fn an_encoding_of_y_at_or_above_p_or_of_x_zero_with_sign_one_does_not_decode() {
    let mut p = [0xff; 32];
    p[0] = 0xed;
    p[31] = 0x7f;
    let mut p_plus_one = p;
    p_plus_one[0] = 0xee;
    let mut identity_with_sign = [0u8; 32];
    identity_with_sign[0] = 1;
    identity_with_sign[31] = 0x80;
    for bytes in [p, p_plus_one, identity_with_sign, [0xff; 32]] {
        assert!(!decodes(&bytes), "{bytes:02x?}");
        let (_, message, signature) = rfc_vector_test_3();
        let key = PublicKey::from_bytes(bytes);
        assert!(matches!(
            key.verify(&message, &signature),
            Err(PackError::BadSignature)
        ));
        let mut with_r = signature.to_bytes();
        with_r[..32].copy_from_slice(&bytes);
        let (public, _, _) = rfc_vector_test_3();
        let result = public.verify(&message, &Signature::from_bytes(with_r));
        assert!(matches!(result, Err(PackError::BadSignature)));
    }
    let mut p_minus_one = p;
    p_minus_one[0] = 0xec;
    assert!(decodes(&p_minus_one));
}

#[test]
fn is_valid_accepts_each_rfc_8032_key_and_refuses_each_key_that_verify_refuses() {
    for [name, _, public, _, _] in RFC_8032_VECTORS {
        assert!(PublicKey::from_hex(public).unwrap().is_valid(), "{name}");
    }
    let identity = PublicKey::from_hex(&format!("01{}", "0".repeat(62))).unwrap();
    assert!(!identity.is_valid());
    for point in SMALL_ORDER_POINTS {
        assert!(!PublicKey::from_bytes(array(point)).is_valid(), "{point}");
    }
    let mut p = [0xff; 32];
    p[0] = 0xed;
    p[31] = 0x7f;
    let mut identity_with_sign = [0u8; 32];
    identity_with_sign[0] = 1;
    identity_with_sign[31] = 0x80;
    for bytes in [p, identity_with_sign, [0xff; 32]] {
        assert!(!PublicKey::from_bytes(bytes).is_valid(), "{bytes:02x?}");
    }
}

#[test]
fn each_key_of_small_order_fails_and_the_identity_key_would_take_any_message() {
    let (_, message, signature) = rfc_vector_test_3();
    for point in SMALL_ORDER_POINTS {
        let bytes: [u8; 32] = array(point);
        assert!(decodes_to_small_order(&bytes), "{point}");
        let result = PublicKey::from_bytes(bytes).verify(&message, &signature);
        assert!(matches!(result, Err(PackError::BadSignature)), "{point}");
    }
    let identity: [u8; 32] = array(SMALL_ORDER_POINTS[0]);
    let mut base_point_r_and_s_one = [0x66; 64];
    base_point_r_and_s_one[0] = 0x58;
    base_point_r_and_s_one[32..].fill(0);
    base_point_r_and_s_one[32] = 1;
    let forged = Signature::from_bytes(base_point_r_and_s_one);
    for text in [&b"any"[..], b"other"] {
        assert!(equation_holds(&identity, text, &forged));
        let result = PublicKey::from_bytes(identity).verify(text, &forged);
        assert!(matches!(result, Err(PackError::BadSignature)));
    }
}

#[test]
fn each_r_of_small_order_fails_and_the_identity_r_needs_no_nonce() {
    let key = SigningKey::from_seed([3; 32]);
    let message = b"manifest";
    let forged = identity_r_signature(&key, message);
    assert!(equation_holds(
        key.public_key().as_bytes(),
        message,
        &forged
    ));
    assert!(matches!(
        key.public_key().verify(message, &forged),
        Err(PackError::BadSignature)
    ));
    let signature = key.sign(message);
    for point in SMALL_ORDER_POINTS {
        let mut bytes = signature.to_bytes();
        bytes[..32].copy_from_slice(&array::<32>(point));
        let result = key
            .public_key()
            .verify(message, &Signature::from_bytes(bytes));
        assert!(matches!(result, Err(PackError::BadSignature)), "{point}");
    }
}

#[test]
fn a_domain_tag_binds_a_signature_to_one_kind_of_message() {
    let key = SigningKey::from_seed([5; 32]);
    let public = key.public_key();
    let manifest = b"{\"name\":\"fonts\"}";
    let index_signature = key.sign_with_domain(INDEX_DOMAIN, manifest);
    public
        .verify_with_domain(INDEX_DOMAIN, manifest, &index_signature)
        .unwrap();
    for result in [
        public.verify_with_domain(PACK_DOMAIN, manifest, &index_signature),
        public.verify(manifest, &index_signature),
    ] {
        assert!(matches!(result, Err(PackError::BadSignature)));
    }
    let mut tagged = INDEX_DOMAIN.to_vec();
    tagged.extend_from_slice(manifest);
    assert_eq!(key.sign(&tagged), index_signature);
}

#[test]
fn a_signing_key_shows_only_its_public_key() {
    let key = SigningKey::from_seed([2; 32]);
    let shown = format!("{key:?}");
    assert_eq!(
        shown,
        format!("SigningKey {{ public: {:?}, .. }}", key.public_key())
    );
    assert_eq!(
        PublicKey::from_hex(&key.public_key().to_string()),
        Some(key.public_key())
    );
    assert_eq!(PublicKey::from_hex(&"A".repeat(64)), None);
    assert_eq!(Signature::from_slice(&[0; 63]), None);
}
