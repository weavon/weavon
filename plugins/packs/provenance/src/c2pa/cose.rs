//! The signature of a claim, a `COSE_Sign1` message (RFC 9052).

use weavon_plugin_kit::work::Work;
use weavon_plugin_sdk::Failure;

use super::cbor::{self, Value};
use super::der;
pub use super::der::Certificate;
use super::jumbf;

const ALGORITHM: i128 = 1;
const CERTIFICATES: i128 = 33;
/// The name of [`CERTIFICATES`] in old messages.
const CERTIFICATES_NAME: &str = "x5chain";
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
    /// Tells whether the message has data that the signature does not cover and
    /// that C2PA does not permit.
    pub has_other_data: bool,
}

impl Signature {
    /// Reads a signature message.
    ///
    /// # Errors
    ///
    /// The errors of [`cbor::parse`], and [`Failure::Malformed`] for a message
    /// that is not a `COSE_Sign1` message.
    pub(super) fn parse(bytes: &[u8], work: &Work) -> Result<Signature, Failure> {
        let message = match cbor::parse_with(bytes, work)? {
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
            cbor::parse_with(protected, work)?
        };
        let headers = [&protected, unprotected];
        let code = headers.iter().find_map(|header| header.get_int(ALGORITHM));
        let algorithm = ALGORITHMS
            .iter()
            .find(|(known, _)| code == Some(&Value::Int(*known)))
            .map(|(_, name)| *name);
        let chain = headers.into_iter().find_map(certificates);
        let certificates = match chain {
            Some(Value::Bytes(one)) => vec![Certificate::parse(one, work)?],
            Some(chain) => chain
                .items()
                .iter()
                .map(|one| Certificate::parse(one.as_bytes().ok_or(Failure::Malformed)?, work))
                .collect::<Result<_, _>>()?,
            None => Vec::new(),
        };
        let stamps = ["sigTst2", "sigTst"]
            .iter()
            .find_map(|name| unprotected.get(name)?.get("tstTokens"));
        let stamp = stamps.and_then(|stamps| stamps.items().first()?.get("val")?.as_bytes());
        let time = stamp
            .map(|stamp| der::stamp_time(stamp, work))
            .transpose()?;
        Ok(Signature {
            algorithm,
            certificates,
            time: time.flatten(),
            len: value.len(),
            has_other_data: !is_padding(claim)
                || !is_permitted(unprotected, self::certificates(&protected).is_some(), work)?,
        })
    }
}

fn certificates(header: &Value) -> Option<&Value> {
    let chain = header.get_int(CERTIFICATES);
    chain.or_else(|| header.get(CERTIFICATES_NAME))
}

/// Tells whether C2PA permits each value of the header `unprotected`. The two
/// headers of a message can have one list of certificates.
fn is_permitted(
    unprotected: &Value,
    mut has_certificates: bool,
    work: &Work,
) -> Result<bool, Failure> {
    let Value::Map(entries) = unprotected else {
        return Ok(false);
    };
    for (key, value) in entries {
        let name = match key {
            Value::Int(CERTIFICATES) => CERTIFICATES_NAME,
            Value::Text(name) => name,
            _ => return Ok(false),
        };
        let is_valid = match name {
            CERTIFICATES_NAME => {
                let is_first = !std::mem::replace(&mut has_certificates, true);
                is_first && (is_der(value) || is_list(value, is_der))
            }
            "pad" | "pad2" => is_padding(value),
            "sigTst" | "sigTst2" => are_time_stamps(value, work)?,
            "rVals" => only(value, "ocspVals").is_some_and(|results| is_list(results, is_der)),
            // The first programs, before C2PA 1.0, wrote this time.
            "temp_signing_time" => value.as_text().is_some_and(is_date_time),
            _ => false,
        };
        if !is_valid {
            return Ok(false);
        }
    }
    Ok(true)
}

fn is_der(value: &Value) -> bool {
    value.as_bytes().is_some_and(der::is_sequence)
}

fn is_list(value: &Value, is_item: impl Fn(&Value) -> bool) -> bool {
    !value.items().is_empty() && value.items().iter().all(is_item)
}

/// The value of a map that has only the key `key`.
fn only<'v>(map: &'v Value, key: &str) -> Option<&'v Value> {
    match map {
        Value::Map(entries) if entries.len() == 1 => map.get(key),
        _ => None,
    }
}

fn are_time_stamps(value: &Value, work: &Work) -> Result<bool, Failure> {
    let tokens = only(value, "tstTokens").map_or(&[][..], Value::items);
    for token in tokens {
        let Some(Value::Bytes(token)) = only(token, "val").filter(|token| is_der(token)) else {
            return Ok(false);
        };
        if der::stamp_time(token, work)?.is_none() {
            return Ok(false);
        }
    }
    Ok(!tokens.is_empty())
}

/// Tells whether `text` has only the characters of a time of RFC 3339, and is
/// not longer than one.
fn is_date_time(text: &str) -> bool {
    const MAX_LEN: usize = "2026-12-22T08:30:00.123456789+00:00".len();
    let is_part = |byte: u8| byte.is_ascii_digit() || b"-:.+TZ".contains(&byte);
    text.len() <= MAX_LEN && text.bytes().all(is_part)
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
