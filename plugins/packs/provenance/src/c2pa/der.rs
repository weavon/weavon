//! The parts of X.509 certificates and of RFC 3161 time stamps that name a
//! signer and a time, read from their DER encoding.

use weavon_plugin_kit::work::Work;
use weavon_plugin_sdk::Failure;

/// The measured fuel to read a certificate, a byte of its names, a time stamp,
/// and a byte of a time stamp.
const UNITS_PER_CERTIFICATE: u64 = 9_000;
const UNITS_PER_ASCII_BYTE: u64 = 100;
const UNITS_PER_NAME_BYTE: u64 = 450;
const UNITS_PER_STAMP: u64 = 4_000;
const UNITS_PER_STAMP_BYTE: u64 = 25;

const SEQUENCE: u8 = 0x30;
const SET: u8 = 0x31;
const OBJECT_IDENTIFIER: u8 = 0x06;
const OCTET_STRING: u8 = 0x04;
const UTC_TIME: u8 = 0x17;
const GENERALIZED_TIME: u8 = 0x18;
const BMP_STRING: u8 = 0x1E;
const EXPLICIT_0: u8 = 0xA0;

#[derive(Clone, Copy)]
struct Element<'b> {
    tag: u8,
    content: &'b [u8],
}

struct Elements<'b>(&'b [u8]);

impl<'b> Iterator for Elements<'b> {
    type Item = Element<'b>;

    fn next(&mut self) -> Option<Element<'b>> {
        let [tag, first, rest @ ..] = self.0 else {
            return None;
        };
        let (len, rest) = match first {
            0..=0x7F => (usize::from(*first), rest),
            0x81..=0x84 => {
                let (len, rest) = rest.split_at_checked(usize::from(first - 0x80))?;
                let len = len
                    .iter()
                    .fold(0u64, |len, byte| len << 8 | u64::from(*byte));
                (usize::try_from(len).ok()?, rest)
            }
            _ => return None,
        };
        let (content, rest) = rest.split_at_checked(len)?;
        self.0 = rest;
        Some(Element { tag: *tag, content })
    }
}

fn sequence(bytes: &[u8]) -> Option<Elements<'_>> {
    let first = Elements(bytes).next()?;
    (first.tag == SEQUENCE).then_some(Elements(first.content))
}

/// Tells whether `bytes` is one sequence and nothing more.
pub(super) fn is_sequence(bytes: &[u8]) -> bool {
    let mut elements = Elements(bytes);
    let first = elements.next();
    first.is_some_and(|first| first.tag == SEQUENCE) && elements.0.is_empty()
}

fn string(element: Element<'_>) -> String {
    if element.tag == BMP_STRING {
        let units = element.content.as_chunks().0.iter().copied();
        let units: Vec<u16> = units.map(u16::from_be_bytes).collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(element.content).into_owned()
}

/// Writes a time as `2026-12-22 08:30:00 UTC`.
fn time(element: Element<'_>) -> Option<String> {
    let text = std::str::from_utf8(element.content).ok()?;
    let text = match element.tag {
        // RFC 5280, section 4.1.2.5.1
        UTC_TIME => format!("{}{text}", if text < "50" { "20" } else { "19" }),
        GENERALIZED_TIME => text.to_owned(),
        _ => return None,
    };
    let digits = text.get(..14)?;
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) || !text.ends_with('Z') {
        return None;
    }
    let part = |at: usize| digits.get(at..at + 2).unwrap_or_default();
    Some(format!(
        "{}-{}-{} {}:{}:{} UTC",
        digits.get(..4)?,
        part(4),
        part(6),
        part(8),
        part(10),
        part(12)
    ))
}

const COMMON_NAME: [u8; 3] = [0x55, 4, 3];
const ORGANIZATION: [u8; 3] = [0x55, 4, 10];

/// The value of the attribute `wanted` of a name.
fn attribute(name: Element<'_>, wanted: [u8; 3]) -> Option<String> {
    let sets = Elements(name.content).filter(|set| set.tag == SET);
    let mut pairs = sets.flat_map(|set| Elements(set.content));
    pairs.find_map(|pair| {
        let mut pair = Elements(pair.content);
        let id = pair.next()?;
        let value = pair.next()?;
        (id.tag == OBJECT_IDENTIFIER && id.content == wanted).then(|| string(value))
    })
}

/// The names and the dates of a certificate.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Certificate {
    /// The common name of the subject.
    pub subject: String,
    /// The organization of the subject.
    pub organization: String,
    /// The common name of the issuer, or its organization.
    pub issuer: String,
    /// The first time at which the certificate is valid, for example
    /// `2026-12-22 08:30:00 UTC`.
    pub not_before: String,
    /// The last time at which the certificate is valid, in the same format.
    pub not_after: String,
}

impl Certificate {
    /// Reads a certificate (RFC 5280). It spends from `work`.
    pub(super) fn parse(bytes: &[u8], work: &Work) -> Result<Certificate, Failure> {
        work.spend(1, UNITS_PER_CERTIFICATE)?;
        let [issuer, validity, subject] = names_and_dates(bytes).ok_or(Failure::Malformed)?;
        for field in [issuer, validity, subject] {
            let is_ascii = field.content.is_ascii();
            let units = if is_ascii {
                UNITS_PER_ASCII_BYTE
            } else {
                UNITS_PER_NAME_BYTE
            };
            work.spend(field.content.len(), units)?;
        }
        let mut dates = Elements(validity.content).map_while(time);
        let (Some(not_before), Some(not_after)) = (dates.next(), dates.next()) else {
            return Err(Failure::Malformed);
        };
        Ok(Certificate {
            subject: attribute(subject, COMMON_NAME).unwrap_or_default(),
            organization: attribute(subject, ORGANIZATION).unwrap_or_default(),
            issuer: attribute(issuer, COMMON_NAME)
                .or_else(|| attribute(issuer, ORGANIZATION))
                .unwrap_or_default(),
            not_before,
            not_after,
        })
    }
}

/// The issuer, the validity, and the subject of a certificate.
fn names_and_dates(bytes: &[u8]) -> Option<[Element<'_>; 3]> {
    let body = sequence(bytes)?.next()?;
    let mut fields = Elements(body.content).peekable();
    fields.next_if(|version| version.tag == EXPLICIT_0);
    let (_serial, _algorithm) = (fields.next()?, fields.next()?);
    Some([fields.next()?, fields.next()?, fields.next()?])
}

/// The time in an RFC 3161 time stamp. The content type `id-ct-TSTInfo` comes
/// before the content. It spends from `work`.
pub(super) fn stamp_time(bytes: &[u8], work: &Work) -> Result<Option<String>, Failure> {
    work.spend(1, UNITS_PER_STAMP)?;
    work.spend(bytes.len(), UNITS_PER_STAMP_BYTE)?;
    Ok(find_time(bytes))
}

fn find_time(bytes: &[u8]) -> Option<String> {
    /// The version, the policy, the digest, and the serial number are before
    /// the time.
    const FIELDS: usize = 5;
    const TST_INFO: [u8; 13] = [
        OBJECT_IDENTIFIER,
        11,
        0x2A,
        0x86,
        0x48,
        0x86,
        0xF7,
        0x0D,
        1,
        9,
        16,
        1,
        4,
    ];
    let at = bytes.windows(TST_INFO.len()).position(|w| w == TST_INFO)?;
    let content = Elements(bytes.get(at + TST_INFO.len()..)?).next()?;
    let info = Elements(content.content).next()?;
    if content.tag != EXPLICIT_0 || info.tag != OCTET_STRING {
        return None;
    }
    let mut fields = sequence(info.content)?.take(FIELDS);
    time(fields.find(|field| field.tag == GENERALIZED_TIME)?)
}
