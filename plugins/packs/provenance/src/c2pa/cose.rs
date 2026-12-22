//! The signature of a claim, a `COSE_Sign1` message (RFC 9052).

use weavon_plugin_sdk::Failure;

use super::cbor::{self, Value};
use super::der;
pub use super::der::Certificate;
use super::jumbf;

const ALGORITHM: i128 = 1;
const CERTIFICATES: i128 = 33;
pub(super) const SIGN1_TAG: u64 = 18;

/// The names of the signature algorithms that C2PA permits.
const ALGORITHMS: [(i128, &str); 7] = [
    (-7, "ES256"),
    (-35, "ES384"),
    (-36, "ES512"),
    (-37, "PS256"),
    (-38, "PS384"),
    (-39, "PS512"),
    (-8, "EdDSA"),
];

/// The signature of a claim.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Signature {
    /// The name of the algorithm, for example `ES256`, or `None` for an
    /// algorithm that C2PA does not permit.
    pub algorithm: Option<&'static str>,
    /// The certificates. The first one is the certificate of the signer.
    pub certificates: Vec<Certificate>,
    /// The time in the time stamp of a time stamp authority.
    pub time: Option<String>,
    /// The length of the signature value in bytes.
    pub len: usize,
    /// Tells whether the padding, or the place of a claim in the message, has
    /// data. The signature does not cover such data.
    pub has_other_data: bool,
}

impl Signature {
    /// Reads a signature message.
    ///
    /// # Errors
    ///
    /// The errors of [`cbor::parse`], and [`Failure::Malformed`] for a message
    /// that is not a `COSE_Sign1` message.
    pub(super) fn parse(bytes: &[u8]) -> Result<Signature, Failure> {
        let message = match cbor::parse(bytes)? {
            Value::Tag(SIGN1_TAG, message) => *message,
            message => message,
        };
        let [
            Value::Bytes(protected),
            unprotected,
            claim,
            Value::Bytes(value),
        ] = message.items()
        else {
            return Err(Failure::Malformed);
        };
        let protected = if protected.is_empty() {
            Value::Null
        } else {
            cbor::parse(protected)?
        };
        let headers = [&protected, unprotected];
        let code = headers.iter().find_map(|header| header.get_int(ALGORITHM));
        let algorithm = ALGORITHMS
            .iter()
            .find(|(known, _)| code == Some(&Value::Int(*known)))
            .map(|(_, name)| *name);
        let chain = headers.iter().find_map(|header| {
            header
                .get_int(CERTIFICATES)
                .or_else(|| header.get("x5chain"))
        });
        let certificates = match chain {
            Some(Value::Bytes(one)) => vec![Certificate::parse(one).ok_or(Failure::Malformed)?],
            Some(chain) => chain
                .items()
                .iter()
                .map(|one| Certificate::parse(one.as_bytes()?))
                .collect::<Option<_>>()
                .ok_or(Failure::Malformed)?,
            None => Vec::new(),
        };
        let stamps = ["sigTst2", "sigTst"]
            .iter()
            .find_map(|name| unprotected.get(name)?.get("tstTokens"));
        let time = stamps
            .and_then(|stamps| stamps.items().first()?.get("val")?.as_bytes())
            .and_then(der::stamp_time);
        Ok(Signature {
            algorithm,
            certificates,
            time,
            len: value.len(),
            has_other_data: [Some(claim), unprotected.get("pad"), unprotected.get("pad2")]
                .into_iter()
                .flatten()
                .any(|value| !is_padding(value)),
        })
    }
}

fn is_padding(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bytes(bytes) => jumbf::is_padding(bytes),
        _ => false,
    }
}

/// The protected header with the algorithm and the certificates.
pub(super) fn protected(algorithm: i128, certificates: &[Vec<u8>]) -> Vec<u8> {
    let certificates = match certificates {
        [one] => Value::Bytes(one.clone()),
        many => Value::Array(many.iter().cloned().map(Value::Bytes).collect()),
    };
    Value::Map(vec![
        (Value::Int(ALGORITHM), Value::Int(algorithm)),
        (Value::Int(CERTIFICATES), certificates),
    ])
    .to_bytes()
}

/// The bytes that the signer signs (RFC 9052, section 4.4).
pub(super) fn to_be_signed(protected: &[u8], claim: &[u8]) -> Vec<u8> {
    Value::Array(vec![
        "Signature1".into(),
        Value::Bytes(protected.to_vec()),
        Value::Bytes(Vec::new()),
        Value::Bytes(claim.to_vec()),
    ])
    .to_bytes()
}

/// The signature message. The claim is not in the message.
pub(super) fn message(protected: Vec<u8>, signature: Vec<u8>) -> Vec<u8> {
    let message = Value::Array(vec![
        Value::Bytes(protected),
        Value::Map(Vec::new()),
        Value::Null,
        Value::Bytes(signature),
    ]);
    Value::Tag(SIGN1_TAG, Box::new(message)).to_bytes()
}
