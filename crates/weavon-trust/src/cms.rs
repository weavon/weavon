pub(crate) mod algorithm;
mod build;
#[cfg(test)]
mod tests;
mod timestamp;

use weavon_core::SortCold as _;

use crate::asn1::{
    DerError, INTEGER, OCTET_STRING, OID, Reader, SEQUENCE, SET, context, integer, oid, unsigned,
};
use crate::crypto::{HashAlgorithm, SignatureAlgorithm, SignatureVerifier, VerifyError};
use crate::x509::Certificate;

use algorithm::{hash_algorithm, identifier, signature_algorithm};

pub(crate) use build::signed_data;
pub(crate) use timestamp::TimeStamp;

type Result<T> = std::result::Result<T, DerError>;

#[derive(Debug, Clone)]
pub(crate) struct SignedData {
    /// A signature of a PDF file has none, because the file is the content.
    pub(crate) content: Option<Vec<u8>>,
    content_type: Vec<u8>,
    pub(crate) path_certificates: Vec<Certificate>,
    signer: SignerInfo,
}

#[derive(Debug, Clone)]
struct SignerInfo {
    id: SignerId,
    hash_oid: Vec<u8>,
    hash: Option<HashAlgorithm>,
    algorithm: Option<SignatureAlgorithm>,
    attributes: Option<Attributes>,
    signature: Vec<u8>,
}

#[derive(Debug, Clone)]
enum SignerId {
    IssuerAndSerial { issuer: Vec<u8>, serial: Vec<u8> },
    KeyId(Vec<u8>),
}

#[derive(Debug, Clone)]
struct Attributes {
    /// The bytes that the signer signs, which have the tag of a SET (RFC
    /// 5652, 5.4).
    signed: Vec<u8>,
    content_type: Vec<u8>,
    message_digest: Vec<u8>,
    /// The first digest names the certificate of the signer.
    certificates: Vec<CertificateDigest>,
}

#[derive(Debug, Clone)]
struct CertificateDigest {
    /// `None` for a hash that this crate does not know.
    hash: Option<HashAlgorithm>,
    digest: Vec<u8>,
}

#[derive(Debug, Clone)]
pub(crate) struct Signer {
    pub(crate) certificate: Certificate,
    pub(crate) algorithm: SignatureAlgorithm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CmsError {
    WrongDigest,
    Verify(VerifyError),
    WrongCertificate,
    WrongContentType,
}

impl SignedData {
    pub(crate) fn from_der(der: &[u8]) -> Result<Self> {
        let mut info = Reader::enter_only(der, SEQUENCE)?;
        if info.expect(OID)?.value != oid::SIGNED_DATA {
            return Err(DerError("the value is not a SignedData"));
        }
        let mut body = Reader::enter_only(info.expect(context(0))?.value, SEQUENCE)?;
        info.finish()?;
        body.expect(INTEGER)?;
        let mut list = body.enter(SET)?;
        let mut hash_oids = Vec::new();
        while !list.is_empty() {
            hash_oids.push(identifier(list.enter(SEQUENCE)?)?.0);
        }
        let mut content_info = body.enter(SEQUENCE)?;
        let content_type = content_info.expect(OID)?.value.to_vec();
        let content = content_info
            .optional(context(0))?
            .map(|content| Reader::only(content.value, OCTET_STRING))
            .transpose()?
            .map(|content| content.value.to_vec());
        content_info.finish()?;
        let mut certificates = Vec::new();
        let mut damage = None;
        if let Some(set) = body.optional(context(0))? {
            let mut set = Reader::new(set.value);
            while !set.is_empty() {
                let certificate = set.any()?;
                if certificate.tag == SEQUENCE {
                    match Certificate::from_der(certificate.whole) {
                        Ok(certificate) => certificates.push(certificate),
                        Err(error) => damage = Some(error),
                    }
                }
            }
        }
        body.optional(context(1))?;
        let mut signers = body.enter(SET)?;
        body.finish()?;
        let signer = SignerInfo::read(signers.enter(SEQUENCE)?)?;
        if !signers.is_empty() {
            return Err(DerError("the signature has more than one signer"));
        }
        if !hash_oids.contains(&&signer.hash_oid[..]) {
            return Err(DerError("no digest algorithm is the one of the signer"));
        }
        if let Some(error) = damage
            && !certificates.iter().any(|found| signer.id.names(found))
        {
            return Err(error);
        }
        signer.limit_path(&mut certificates);
        Ok(SignedData {
            content,
            content_type,
            path_certificates: certificates,
            signer,
        })
    }

    pub(crate) fn verify(
        &self,
        content_type: &[u8],
        message: &[u8],
        verifier: &dyn SignatureVerifier,
    ) -> std::result::Result<Signer, CmsError> {
        if self.content_type != content_type {
            return Err(CmsError::WrongContentType);
        }
        let unsupported = CmsError::Verify(VerifyError::Unsupported);
        let algorithm = self.signer.algorithm.ok_or(unsupported)?;
        let certificate = self
            .path_certificates
            .iter()
            .find(|certificate| self.signer.id.names(certificate))
            .ok_or(CmsError::WrongCertificate)?;
        let signed = match &self.signer.attributes {
            None => message,
            Some(attributes) => {
                let hash = self.signer.hash.ok_or(unsupported)?;
                if attributes.content_type != content_type {
                    return Err(CmsError::WrongContentType);
                }
                if attributes.message_digest != hash.digest(message) {
                    return Err(CmsError::WrongDigest);
                }
                attributes.names_certificate(certificate)?;
                &attributes.signed
            }
        };
        verifier
            .verify(
                certificate.public_key(),
                algorithm,
                signed,
                &self.signer.signature,
            )
            .map_err(CmsError::Verify)?;
        Ok(Signer {
            certificate: certificate.clone(),
            algorithm,
        })
    }
}

impl SignerId {
    fn names(&self, certificate: &Certificate) -> bool {
        match self {
            SignerId::IssuerAndSerial { issuer, serial } => {
                certificate.has_issuer_and_serial(issuer, serial)
            }
            SignerId::KeyId(id) => certificate.has_key_id(id),
        }
    }
}

impl SignerInfo {
    fn read(mut parts: Reader<'_>) -> Result<Self> {
        unsigned(parts.expect(INTEGER)?.value)?;
        let id = match parts.optional(SEQUENCE)? {
            Some(name) => {
                let mut name = Reader::new(name.value);
                let issuer = name.expect(SEQUENCE)?.whole.to_vec();
                let serial = integer(name.expect(INTEGER)?.value)?.to_vec();
                name.finish()?;
                SignerId::IssuerAndSerial { issuer, serial }
            }
            None => SignerId::KeyId(parts.expect(KEY_ID)?.value.to_vec()),
        };
        let (hash_oid, _) = identifier(parts.enter(SEQUENCE)?)?;
        let hash = HashAlgorithm::from_oid(hash_oid);
        let attributes = parts
            .optional(context(0))?
            .map(|attributes| Attributes::read(attributes.value))
            .transpose()?;
        let algorithm = signature_algorithm(parts.expect(SEQUENCE)?.value, hash)?;
        if algorithm == Some(SignatureAlgorithm::Ed25519) && hash != Some(HashAlgorithm::Sha512) {
            return Err(DerError("the digest algorithm of Ed25519 is not SHA-512"));
        }
        let signature = parts.expect(OCTET_STRING)?.value.to_vec();
        parts.optional(context(1))?;
        parts.finish()?;
        Ok(SignerInfo {
            id,
            hash_oid: hash_oid.to_vec(),
            hash,
            algorithm,
            attributes,
            signature,
        })
    }

    /// Leaves out each certificate that the signer does not name, when it
    /// names more than its own (RFC 5035, 5.4.1).
    fn limit_path(&self, certificates: &mut Vec<Certificate>) {
        let named = match &self.attributes {
            Some(attributes) if attributes.certificates.len() > 1 => &attributes.certificates,
            _ => return,
        };
        let mut digests: Vec<(&[u8], &[u8])> = named
            .iter()
            .filter_map(|named| Some((named.hash?.oid(), &named.digest[..])))
            .collect();
        digests.sort_cold();
        let mut hashes = HashAlgorithm::ALL.to_vec();
        hashes.retain(|hash| digests.iter().any(|(id, _)| *id == hash.oid()));
        certificates.retain(|found| {
            let is_named = |hash: &HashAlgorithm| {
                let digest = hash.digest(found.der());
                digests.binary_search(&(hash.oid(), &digest)).is_ok()
            };
            self.id.names(found) || hashes.iter().any(is_named)
        });
    }
}

/// The tag of `[0]` for a value with no parts, as `SubjectKeyIdentifier` has
/// it in a `SignerIdentifier`.
const KEY_ID: u8 = 0x80;

impl Attributes {
    fn read(value: &[u8]) -> Result<Self> {
        let mut attributes = Reader::new(value);
        let mut content_type = None;
        let mut message_digest = None;
        let mut certificates = None;
        while !attributes.is_empty() {
            let mut attribute = attributes.enter(SEQUENCE)?;
            let id = attribute.expect(OID)?.value;
            let values = attribute.expect(SET)?.value;
            attribute.finish()?;
            let twice = DerError("a signed attribute occurs two times");
            if id == oid::CONTENT_TYPE {
                let found = Reader::only(values, OID)?.value.to_vec();
                content_type.replace(found).map_or(Ok(()), |_| Err(twice))?;
            } else if id == oid::MESSAGE_DIGEST {
                let found = Reader::only(values, OCTET_STRING)?.value.to_vec();
                message_digest
                    .replace(found)
                    .map_or(Ok(()), |_| Err(twice))?;
            } else if id == oid::SIGNING_CERTIFICATE_V2 {
                let found = certificate_digests(Reader::enter_only(values, SEQUENCE)?)?;
                certificates.replace(found).map_or(Ok(()), |_| Err(twice))?;
            }
        }
        let missing = DerError("the signed attributes lack the type or the digest of the content");
        Ok(Attributes {
            signed: crate::asn1::writer::tlv(SET, value),
            content_type: content_type.ok_or(missing)?,
            message_digest: message_digest.ok_or(missing)?,
            certificates: certificates.unwrap_or_default(),
        })
    }

    fn names_certificate(&self, certificate: &Certificate) -> std::result::Result<(), CmsError> {
        match self.certificates.first() {
            None => Ok(()),
            Some(named) => match named.hash {
                None => Err(CmsError::Verify(VerifyError::Unsupported)),
                Some(hash) if hash.digest(certificate.der()) == named.digest => Ok(()),
                Some(_) => Err(CmsError::WrongCertificate),
            },
        }
    }
}

/// Reads each `ESSCertIDv2` of a `SigningCertificateV2` (RFC 5035, 3 and 4).
fn certificate_digests(mut value: Reader<'_>) -> Result<Vec<CertificateDigest>> {
    let mut list = value.enter(SEQUENCE)?;
    // The policies are advice for the path.
    value.optional(SEQUENCE)?;
    value.finish()?;
    let mut digests = Vec::new();
    while !list.is_empty() {
        let mut id = list.enter(SEQUENCE)?;
        let hash = match id.optional(SEQUENCE)? {
            None => Some(HashAlgorithm::Sha256),
            Some(algorithm) => hash_algorithm(Reader::new(algorithm.value))?,
        };
        let digest = id.expect(OCTET_STRING)?.value.to_vec();
        // The issuer and the serial number.
        id.optional(SEQUENCE)?;
        id.finish()?;
        digests.push(CertificateDigest { hash, digest });
    }
    match digests.is_empty() {
        true => Err(DerError("a SigningCertificateV2 names no certificate")),
        false => Ok(digests),
    }
}
