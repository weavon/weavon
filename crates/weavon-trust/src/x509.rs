mod path;
#[cfg(test)]
mod tests;

use weavon_core::SortCold as _;

use crate::asn1::writer::{sequence, tlv};
use crate::asn1::{
    BIT_STRING, BOOLEAN, DerError, INTEGER, OCTET_STRING, OID, Reader, SEQUENCE, Tlv, boolean,
    context, integer, oid, read_time, saturating_number, unsigned,
};
use crate::cms::algorithm::{identifier, signature_algorithm};
use crate::crypto::{Curve, PublicKey, SignatureAlgorithm};

pub(crate) use path::Purpose;
pub use path::{PathError, TrustAnchors};

type Result<T> = std::result::Result<T, DerError>;

/// The tags of `issuerUniqueID` and `subjectUniqueID` (RFC 5280, 4.1.2.8).
const UNIQUE_IDS: [u8; 2] = [0x81, 0x82];

/// The bits of the `keyUsage` extension (RFC 5280, 4.2.1.3), bit 0 first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct KeyUsage(u16);

impl KeyUsage {
    fn read(bit_string: &[u8]) -> Result<Self> {
        let (unused, bytes) = match bit_string {
            [0, bytes @ ..] => (0, bytes),
            [unused @ 1..=7, bytes @ ..] if !bytes.is_empty() => (usize::from(*unused), bytes),
            _ => return Err(DerError("a keyUsage has a wrong number of unused bits")),
        };
        let bits = bytes.iter().take(2).enumerate();
        let bits = bits.fold(0, |all, (at, byte)| {
            all | u16::from(byte.reverse_bits()) << (8 * at)
        });
        let used = (8 * bytes.len() - unused).min(16);
        Ok(KeyUsage(bits & ((1u32 << used) - 1) as u16))
    }

    fn allows(self, bit: u32) -> bool {
        self.0 & (1 << bit) != 0
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct BasicConstraints {
    is_issuer: bool,
    max_path_len: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExtendedKeyUsage {
    critical: bool,
    purposes: Vec<Vec<u8>>,
}

/// An X.509 certificate.
#[derive(Debug, Clone, Eq)]
pub struct Certificate {
    der: Vec<u8>,
    to_be_signed: Vec<u8>,
    serial: Vec<u8>,
    issuer: Vec<u8>,
    subject: Vec<u8>,
    not_before: i64,
    not_after: i64,
    public_key: PublicKey,
    basic_constraints: BasicConstraints,
    key_usage: Option<KeyUsage>,
    subject_key_id: Option<Vec<u8>>,
    ext_key_usage: Option<ExtendedKeyUsage>,
    has_unknown_critical_extension: bool,
    algorithm: Option<SignatureAlgorithm>,
    signature: Vec<u8>,
}

impl PartialEq for Certificate {
    fn eq(&self, other: &Self) -> bool {
        self.der == other.der
    }
}

impl Certificate {
    /// Reads a DER certificate.
    ///
    /// # Errors
    ///
    /// [`DerError`] when the bytes are not one certificate.
    pub fn from_der(der: &[u8]) -> Result<Self> {
        let mut outer = Reader::new(der);
        let mut certificate = outer.enter(SEQUENCE)?;
        outer.finish()?;
        let to_be_signed = certificate.expect(SEQUENCE)?;
        let outer_algorithm = certificate.expect(SEQUENCE)?;
        let signature = bit_string(certificate.value(BIT_STRING)?)?;
        certificate.finish()?;

        let mut body = Reader::new(to_be_signed.value);
        let version = match body.optional(context(0))? {
            None => 1,
            Some(field) => match Reader::only(field.value, INTEGER)? {
                [1] => 2,
                [2] => 3,
                _ => return Err(DerError("a certificate has an unknown version")),
            },
        };
        let serial = integer(body.value(INTEGER)?)?;
        if body.whole(SEQUENCE)? != outer_algorithm.whole {
            return Err(DerError("a certificate names two signature algorithms"));
        }
        let issuer = body.whole(SEQUENCE)?;
        let mut validity = body.enter(SEQUENCE)?;
        let not_before = read_time(validity.any()?)?;
        let not_after = read_time(validity.any()?)?;
        validity.finish()?;
        let subject = body.whole(SEQUENCE)?;
        let public_key = public_key(body.whole(SEQUENCE)?)?;
        let mut found = Certificate {
            der: der.to_vec(),
            to_be_signed: to_be_signed.whole.to_vec(),
            serial: serial.to_vec(),
            issuer: issuer.to_vec(),
            subject: subject.to_vec(),
            not_before,
            not_after,
            public_key,
            basic_constraints: BasicConstraints::default(),
            key_usage: None,
            subject_key_id: None,
            ext_key_usage: None,
            has_unknown_critical_extension: false,
            algorithm: signature_algorithm(outer_algorithm.value, None)?,
            signature: signature.to_vec(),
        };
        let later_field = DerError("a certificate has a field of a later version");
        for tag in UNIQUE_IDS {
            if body.optional(tag)?.is_some() && version < 2 {
                return Err(later_field);
            }
        }
        if let Some(field) = body.optional(context(3))? {
            if version < 3 {
                return Err(later_field);
            }
            let mut extensions = Reader::enter_only(field.value, SEQUENCE)?;
            let mut ids = Vec::new();
            let mut damage = None;
            while damage.is_none() && !extensions.is_empty() {
                let extension = extensions.enter(SEQUENCE);
                match extension.and_then(|extension| found.extension(extension)) {
                    Ok(id) => ids.push(id),
                    Err(error) => damage = Some(error),
                }
            }
            ids.sort_cold();
            if ids.windows(2).any(|pair| pair[0] == pair[1]) {
                damage = Some(DerError("an extension occurs two times"));
            }
            if let Some(error) = damage {
                return Err(error);
            }
        }
        body.finish()?;
        Ok(found)
    }

    fn extension<'a>(&mut self, mut extension: Reader<'a>) -> Result<&'a [u8]> {
        let flag = |value: Option<Tlv<'_>>| value.map_or(Ok(false), |flag| boolean(flag.value));
        let id = extension.value(OID)?;
        let critical = flag(extension.optional(BOOLEAN)?)?;
        let value = extension.value(OCTET_STRING)?;
        extension.finish()?;
        if id == oid::BASIC_CONSTRAINTS {
            let mut parts = Reader::enter_only(value, SEQUENCE)?;
            self.basic_constraints = BasicConstraints {
                is_issuer: flag(parts.optional(BOOLEAN)?)?,
                max_path_len: parts
                    .optional(INTEGER)?
                    .map(|length| saturating_number(length.value))
                    .transpose()?,
            };
            parts.finish()?;
        } else if id == oid::KEY_USAGE {
            let bits = Reader::only(value, BIT_STRING)?;
            self.key_usage = Some(KeyUsage::read(bits)?);
        } else if id == oid::EXTENDED_KEY_USAGE {
            let mut list = Reader::enter_only(value, SEQUENCE)?;
            let mut purposes = Vec::new();
            while !list.is_empty() {
                purposes.push(list.value(OID)?.to_vec());
            }
            self.ext_key_usage = Some(ExtendedKeyUsage { critical, purposes });
        } else if id == oid::SUBJECT_KEY_ID {
            self.subject_key_id = Some(Reader::only(value, OCTET_STRING)?.to_vec());
        } else {
            self.has_unknown_critical_extension |= critical;
        }
        Ok(id)
    }

    /// Returns the DER bytes of the certificate.
    pub fn der(&self) -> &[u8] {
        &self.der
    }

    /// Returns the public key.
    pub fn public_key(&self) -> &PublicKey {
        &self.public_key
    }

    /// Returns the DER bytes of the name of the owner.
    pub fn subject(&self) -> &[u8] {
        &self.subject
    }

    /// Returns the DER bytes of the name of the issuer.
    pub fn issuer(&self) -> &[u8] {
        &self.issuer
    }

    /// Returns the first and the last second in which the certificate is
    /// valid, as seconds after 1970-01-01T00:00:00Z.
    pub fn validity(&self) -> (i64, i64) {
        (self.not_before, self.not_after)
    }

    /// Returns whether the key can sign time stamps. RFC 3161 (2.3) asks for
    /// a critical `extKeyUsage` with this one purpose.
    pub(crate) fn stamps_time(&self) -> bool {
        self.ext_key_usage.as_ref().is_some_and(|eku| {
            eku.critical
                && eku.purposes.len() == 1
                && eku.purposes[0].as_slice() == oid::TIME_STAMPING
        })
    }

    pub(super) fn permits_document_signing(&self) -> bool {
        self.ext_key_usage.as_ref().is_none_or(|eku| {
            eku.purposes.iter().any(|purpose| {
                matches!(
                    purpose.as_slice(),
                    oid::ANY_EXTENDED_KEY_USAGE | oid::DOCUMENT_SIGNING | oid::EMAIL_PROTECTION
                )
            })
        })
    }

    pub(super) fn permits_timestamp_issuer(&self) -> bool {
        self.ext_key_usage.as_ref().is_none_or(|eku| {
            eku.purposes.iter().any(|purpose| {
                matches!(
                    purpose.as_slice(),
                    oid::ANY_EXTENDED_KEY_USAGE | oid::TIME_STAMPING
                )
            })
        })
    }

    pub(crate) fn issuer_and_serial(&self) -> Vec<u8> {
        sequence(&[&self.issuer, &tlv(INTEGER, &self.serial)])
    }

    pub(crate) fn has_issuer_and_serial(&self, issuer: &[u8], serial: &[u8]) -> bool {
        self.issuer == issuer && self.serial == serial
    }

    pub(crate) fn has_key_id(&self, id: &[u8]) -> bool {
        self.subject_key_id.as_deref() == Some(id)
    }
}

fn bit_string(value: &[u8]) -> Result<&[u8]> {
    match value {
        [0, bytes @ ..] => Ok(bytes),
        _ => Err(DerError("a key or a signature is not a number of bytes")),
    }
}

fn public_key(info: &[u8]) -> Result<PublicKey> {
    let mut parts = Reader::new(info).enter(SEQUENCE)?;
    let (id, parameters) = identifier(parts.enter(SEQUENCE)?)?;
    let bytes = bit_string(parts.value(BIT_STRING)?)?;
    parts.finish()?;
    let other = || PublicKey::Other(info.to_vec());
    Ok(if id == oid::ED25519 {
        <[u8; 32]>::try_from(bytes).map_or_else(|_| other(), PublicKey::Ed25519)
    } else if id == oid::RSA {
        let mut numbers = Reader::enter_only(bytes, SEQUENCE)?;
        let modulus = unsigned(numbers.value(INTEGER)?)?.to_vec();
        let exponent = unsigned(numbers.value(INTEGER)?)?.to_vec();
        numbers.finish()?;
        PublicKey::Rsa { modulus, exponent }
    } else if id == oid::EC_PUBLIC_KEY {
        let name = parameters.filter(|parameters| parameters.tag == OID);
        let curve = match name.map(|name| name.value) {
            Some(oid::P256) => Curve::P256,
            Some(oid::P384) => Curve::P384,
            Some(oid::P521) => Curve::P521,
            _ => return Ok(other()),
        };
        PublicKey::Ecdsa {
            curve,
            point: bytes.to_vec(),
        }
    } else {
        other()
    })
}
