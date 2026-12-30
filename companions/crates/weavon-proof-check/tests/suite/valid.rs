//! Every claim has a certificate that its strongest replay accepts.

use crate::fixtures::{all, fuel, json::Json, standalone};
use std::collections::BTreeSet;
use weavon_base::json::JsonValue;
use weavon_proof_check::wire::{Certificate, ClaimKind};

#[test]
fn each_claim_has_an_accepted_certificate() {
    let mut claims = BTreeSet::new();
    for x in all() {
        assert_eq!(
            standalone(&x.certificate, &mut fuel()),
            Ok(()),
            "{}",
            x.name
        );
        assert_eq!((x.check)(&x.certificate, &mut fuel()), Ok(()), "{}", x.name);
        claims.insert(Json::parse(&x.certificate)["claim"].text().to_owned());
    }
    let expected: BTreeSet<_> = ClaimKind::ALL.iter().map(|x| x.name().to_owned()).collect();
    assert_eq!(claims, expected);
}

#[test]
fn decoded_certificates_encode_to_the_same_bytes() {
    for x in all() {
        let doc = JsonValue::parse(&x.certificate, &mut fuel()).unwrap();
        let certificate = Certificate::decode(&doc, &mut fuel()).unwrap();
        let encoded = certificate.encode(&mut fuel()).unwrap();
        // The fixtures omit no optional flag, so the bytes are equal.
        assert_eq!(
            std::str::from_utf8(&encoded).unwrap(),
            x.certificate,
            "{}",
            x.name
        );
    }
}
