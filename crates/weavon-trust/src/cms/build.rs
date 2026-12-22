use super::algorithm::write_signature_algorithm;
use crate::asn1::writer::{octets, oid as oid_value, sequence, set_of, small_integer, tlv};
use crate::asn1::{SET, context, oid};
use crate::crypto::{HashAlgorithm, KeyBackend};
use crate::error::{Result, TrustError};
use crate::x509::Certificate;

/// The signed attributes are the ones that ETSI EN 319 142-1 (6.3) asks of
/// a baseline signature.
pub(crate) fn signed_data(
    key: &dyn KeyBackend,
    signer: &Certificate,
    digest: &[u8],
) -> Result<Vec<u8>> {
    let algorithm = key.algorithm();
    let hash = algorithm.hash();
    let attributes = set_of(vec![
        attribute(oid::CONTENT_TYPE, oid_value(oid::DATA)),
        attribute(oid::MESSAGE_DIGEST, octets(digest)),
        attribute(
            oid::SIGNING_CERTIFICATE_V2,
            certificate_id(hash, signer.der()),
        ),
    ]);
    let signature = key.sign(&attributes).map_err(TrustError::Key)?;
    let mut implicit_attributes = attributes;
    implicit_attributes[0] = context(0);

    let hash_id = sequence(&[&oid_value(hash.oid())]);
    let issuer_and_serial = signer.issuer_and_serial();
    let signer_info = sequence(&[
        &small_integer(1),
        &issuer_and_serial,
        &hash_id,
        &implicit_attributes,
        &write_signature_algorithm(algorithm),
        &octets(&signature),
    ]);
    let body = sequence(&[
        &small_integer(1),
        &tlv(SET, &hash_id),
        &sequence(&[&oid_value(oid::DATA)]),
        &tlv(context(0), &key.certificates().concat()),
        &tlv(SET, &signer_info),
    ]);
    Ok(sequence(&[
        &oid_value(oid::SIGNED_DATA),
        &tlv(context(0), &body),
    ]))
}

fn attribute(id: &[u8], value: Vec<u8>) -> Vec<u8> {
    sequence(&[&oid_value(id), &set_of(vec![value])])
}

/// Writes a `SigningCertificateV2` with one `ESSCertIDv2` (RFC 5035, 4).
/// DER leaves out the hash when it is SHA-256, the default.
fn certificate_id(hash: HashAlgorithm, certificate: &[u8]) -> Vec<u8> {
    let digest = octets(&hash.digest(certificate));
    let id = match hash {
        HashAlgorithm::Sha256 => sequence(&[&digest]),
        _ => sequence(&[&sequence(&[&oid_value(hash.oid())]), &digest]),
    };
    sequence(&[&sequence(&[&id])])
}
