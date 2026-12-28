//! The signature of a claim, a `COSE_Sign1` message (RFC 9052).

use weavon_plugin_kit::work::{Kept, Work, collect, release};
use weavon_plugin_sdk::Failure;

use super::cbor::{self, Value};
use super::der;
pub use super::der::Certificate;
use super::{jumbf, time};

const ALGORITHM: i128 = 1;
const CERTIFICATES: i128 = 33;
/// The name of [`CERTIFICATES`] in old messages.
const CERTIFICATES_NAME: &str = "x5chain";
pub(super) const SIGN1_TAG: u64 = 18;
/// The tag of a time of RFC 3339 (RFC 8949, section 3.4.1).
const DATE_TIME_TAG: u64 = 0;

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

/// The time stamp of a signature. The plugin does not verify it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum TimeStamp {
    /// The message has no time stamp that the plugin can read.
    #[default]
    None,
    /// The time of the one time stamp, for example `2026-12-22 08:30:00 UTC`.
    At(String),
    /// The message has more than one time stamp. No signature covers them, so a
    /// person can add one with a different time.
    Several,
}

/// The signature of a claim.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Signature {
    /// The name of the algorithm, for example `ES256`, or `None` for an
    /// algorithm that C2PA does not permit.
    pub algorithm: Option<&'static str>,
    /// The certificates. The first one is the certificate of the signer.
    pub certificates: Vec<Certificate>,
    /// The time stamp of a time stamp authority.
    pub time: TimeStamp,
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
        /// The most fuel to release the values of one byte.
        const UNITS_PER_RELEASED_BYTE: u64 = 60;
        let message = Kept::new(match cbor::parse_with(bytes, work)? {
            Value::Tag(SIGN1_TAG, message) => *message,
            message => message,
        });
        let [
            Value::Bytes(protected),
            unprotected,
            claim,
            Value::Bytes(value),
        ] = message.items()
        else {
            return Err(Failure::Malformed);
        };
        let protected = Kept::new(if protected.is_empty() {
            Value::Null
        } else {
            cbor::parse_whole(protected, work)?
        });
        let headers = [&*protected, unprotected];
        let code = headers.iter().find_map(|header| header.get_int(ALGORITHM));
        let algorithm = ALGORITHMS
            .iter()
            .find(|(known, _)| code == Some(&Value::Int(*known)))
            .map(|(_, name)| *name);
        let signed_chain = certificates(&protected);
        let unsigned_chain = certificates(unprotected);
        let is_signed = signed_chain.is_some();
        let (certificates, is_valid) = match signed_chain.or(unsigned_chain) {
            None => (Vec::new(), true),
            Some(chain) => match read_certificates(chain, work) {
                Err(Failure::Malformed) if !is_signed => (Vec::new(), false),
                chain => (chain?, true),
            },
        };
        let stamps = unsigned_stamps(unprotected, is_signed, work)?.filter(|_| is_valid);
        let signature = Signature {
            algorithm,
            certificates,
            len: value.len(),
            has_other_data: *claim != Value::Null || stamps.is_none(),
            time: match stamps.unwrap_or_default().as_mut_slice() {
                [] => TimeStamp::None,
                [time] => TimeStamp::At(std::mem::take(time)),
                _ => TimeStamp::Several,
            },
        };
        let units = bytes.len() as u64 * UNITS_PER_RELEASED_BYTE;
        release(protected, units);
        release(message, units);
        Ok(signature)
    }
}

fn certificates(header: &Value) -> Option<&Value> {
    let chain = header.get_int(CERTIFICATES);
    chain.or_else(|| header.get(CERTIFICATES_NAME))
}

fn read_certificates(chain: &Value, work: &Work) -> Result<Vec<Certificate>, Failure> {
    let chain = match chain {
        Value::Bytes(_) => std::slice::from_ref(chain),
        chain => chain.items(),
    };
    if chain.is_empty() {
        return Err(Failure::Malformed);
    }
    collect(chain.iter().map(|one| {
        let one = one.as_bytes().ok_or(Failure::Malformed)?;
        Certificate::parse(one, work)
    }))
}

fn unsigned_stamps(
    unprotected: &Value,
    mut has_certificates: bool,
    work: &Work,
) -> Result<Option<Vec<String>>, Failure> {
    let Value::Map(entries) = unprotected else {
        return Ok(None);
    };
    let mut times = Vec::new();
    for (key, value) in entries {
        let name = match key {
            Value::Int(CERTIFICATES) => CERTIFICATES_NAME,
            Value::Text(name) => name,
            _ => return Ok(None),
        };
        let is_valid = match name {
            // The two headers of a message can have one list of certificates.
            CERTIFICATES_NAME => !std::mem::replace(&mut has_certificates, true),
            "pad" | "pad2" => value.as_bytes().is_some_and(jumbf::is_padding),
            "sigTst" | "sigTst2" => read_stamps(value, &mut times, work)?,
            "rVals" => are_ocsp_responses(value, work)?,
            // The first programs, before C2PA 1.0, wrote this time.
            "temp_signing_time" => match value {
                Value::Text(text) => time::is_rfc_3339(text),
                Value::Tag(DATE_TIME_TAG, text) => {
                    matches!(&**text, Value::Text(text) if time::is_rfc_3339(text))
                }
                _ => false,
            },
            _ => false,
        };
        if !is_valid {
            return Ok(None);
        }
    }
    Ok(Some(times))
}

fn only<'v>(map: &'v Value, key: &str) -> Option<&'v Value> {
    match map {
        Value::Map(entries) if entries.len() == 1 => map.get(key),
        _ => None,
    }
}

fn read_stamps(value: &Value, times: &mut Vec<String>, work: &Work) -> Result<bool, Failure> {
    let stamps = only(value, "tstTokens").map_or(&[][..], Value::items);
    for stamp in stamps {
        let Some(Value::Bytes(stamp)) = only(stamp, "val") else {
            return Ok(false);
        };
        let Some(time) = der::stamp_time(stamp, work)? else {
            return Ok(false);
        };
        times.push(time);
    }
    Ok(!stamps.is_empty())
}

fn are_ocsp_responses(value: &Value, work: &Work) -> Result<bool, Failure> {
    let responses = only(value, "ocspVals").map_or(&[][..], Value::items);
    for response in responses {
        let Value::Bytes(response) = response else {
            return Ok(false);
        };
        if !der::is_ocsp_response(response, work)? {
            return Ok(false);
        }
    }
    Ok(!responses.is_empty())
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
