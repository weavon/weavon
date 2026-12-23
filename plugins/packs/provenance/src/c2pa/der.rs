//! X.509 certificates, RFC 3161 time stamps, and OCSP responses in DER. No
//! signature covers the time stamps and the responses in a message. So each
//! reader refuses data that its format does not have.

use weavon_plugin_kit::work::Work;
use weavon_plugin_sdk::Failure;

use super::time;

const UNITS_PER_CERTIFICATE: u64 = 14_500;
const UNITS_PER_ASCII_BYTE: u64 = 100;
const UNITS_PER_NON_ASCII_BYTE: u64 = 450;
const UNITS_PER_MESSAGE_BYTE: u64 = 45;

const BOOLEAN: u8 = 0x01;
const INTEGER: u8 = 0x02;
const BIT_STRING: u8 = 0x03;
const OCTET_STRING: u8 = 0x04;
const OBJECT_IDENTIFIER: u8 = 0x06;
const ENUMERATED: u8 = 0x0A;
const UTC_TIME: u8 = 0x17;
const GENERALIZED_TIME: u8 = 0x18;
const BMP_STRING: u8 = 0x1E;
const SEQUENCE: u8 = 0x30;
const SET: u8 = 0x31;
const IMPLICIT_1: u8 = 0x81;
const IMPLICIT_2: u8 = 0x82;
const EXPLICIT_0: u8 = 0xA0;
const EXPLICIT_1: u8 = 0xA1;
const EXPLICIT_3: u8 = 0xA3;

#[derive(Clone, Copy)]
struct Element<'b> {
    tag: u8,
    content: &'b [u8],
}

/// DER has only one encoding of a length, and a different one is an error.
#[derive(Clone)]
struct Elements<'b>(&'b [u8]);

fn whole<'b, T>(bytes: &'b [u8], read: impl FnOnce(&mut Elements<'b>) -> Option<T>) -> Option<T> {
    let mut elements = Elements(bytes);
    let value = read(&mut elements)?;
    elements.0.is_empty().then_some(value)
}

impl<'b> Elements<'b> {
    fn next(&mut self) -> Option<Element<'b>> {
        const LONG_TAG: u8 = 0x1F;
        let [tag, first, rest @ ..] = self.0 else {
            return None;
        };
        let (len, rest) = match first {
            0..=0x7F => (usize::from(*first), rest),
            0x81..=0x84 => {
                let (len, rest) = rest.split_at_checked(usize::from(first - 0x80))?;
                let is_shortest = len.first() != Some(&0) && !matches!(len, [0..=0x7F]);
                let len = len
                    .iter()
                    .fold(0u64, |len, byte| len << 8 | u64::from(*byte));
                (usize::try_from(len).ok().filter(|_| is_shortest)?, rest)
            }
            _ => return None,
        };
        let (content, rest) = rest.split_at_checked(len)?;
        self.0 = rest;
        (tag & LONG_TAG != LONG_TAG).then_some(Element { tag: *tag, content })
    }

    fn has(&self, tag: u8) -> bool {
        self.0.first() == Some(&tag)
    }

    fn take(&mut self, tag: u8) -> Option<&'b [u8]> {
        let element = self.next()?;
        (element.tag == tag).then_some(element.content)
    }

    fn inside<T>(
        &mut self,
        tag: u8,
        read: impl FnOnce(&mut Elements<'b>) -> Option<T>,
    ) -> Option<T> {
        whole(self.take(tag)?, read)
    }

    fn optional(
        &mut self,
        tag: u8,
        read: impl FnOnce(&mut Elements<'b>) -> Option<()>,
    ) -> Option<()> {
        if self.has(tag) {
            self.inside(tag, read)
        } else {
            Some(())
        }
    }

    fn each(&mut self, mut read: impl FnMut(&mut Self) -> Option<()>) -> Option<()> {
        while !self.0.is_empty() {
            read(self)?;
        }
        Some(())
    }

    fn id(&mut self, id: &[u8]) -> Option<()> {
        (self.take(OBJECT_IDENTIFIER)? == id).then_some(())
    }

    fn integer(&mut self) -> Option<&'b [u8]> {
        self.take(INTEGER).filter(|content| !content.is_empty())
    }

    fn bits(&mut self) -> Option<()> {
        const MAX_UNUSED_BITS: u8 = 7;
        let content = self.take(BIT_STRING)?;
        (*content.first()? <= MAX_UNUSED_BITS).then_some(())
    }

    /// An algorithm has an identifier and at most one parameter.
    fn algorithm(&mut self) -> Option<()> {
        self.inside(SEQUENCE, |fields| {
            fields.take(OBJECT_IDENTIFIER)?;
            if !fields.0.is_empty() {
                fields.next()?;
            }
            Some(())
        })
    }
}

fn unchecked(fields: &mut Elements<'_>) -> Option<()> {
    fields.0 = &[];
    Some(())
}

fn string(element: Element<'_>) -> String {
    if element.tag == BMP_STRING {
        let units = element.content.as_chunks().0.iter().copied();
        let units: Vec<u16> = units.map(u16::from_be_bytes).collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(element.content).into_owned()
}

/// Writes a time of a certificate (RFC 5280, section 4.1.2.5) as
/// `2026-12-22 08:30:00 UTC`.
fn date(element: Element<'_>) -> Option<String> {
    let text = std::str::from_utf8(element.content).ok()?;
    let digits = text.strip_suffix('Z')?;
    match element.tag {
        UTC_TIME => {
            let century = if digits < "50" { "20" } else { "19" };
            time::shown(&format!("{century}{digits}"))
        }
        GENERALIZED_TIME => time::shown(digits),
        _ => None,
    }
}

const COMMON_NAME: [u8; 3] = [0x55, 4, 3];
const ORGANIZATION: [u8; 3] = [0x55, 4, 10];

fn name<'b>(bytes: &'b [u8], mut visit: impl FnMut(&'b [u8], Element<'b>)) -> Option<()> {
    whole(bytes, |sets| {
        sets.each(|sets| {
            sets.inside(SET, |pairs| {
                pairs.each(|pairs| {
                    let (id, value) = pairs.inside(SEQUENCE, |pair| {
                        Some((pair.take(OBJECT_IDENTIFIER)?, pair.next()?))
                    })?;
                    visit(id, value);
                    Some(())
                })
            })
        })
    })
}

fn common_name_and_organization(bytes: &[u8]) -> Option<[Option<String>; 2]> {
    let mut found = [None, None];
    name(bytes, |id, value| {
        let ids = [COMMON_NAME, ORGANIZATION];
        for (known, found) in ids.iter().zip(&mut found) {
            if id == known && found.is_none() {
                *found = Some(string(value));
            }
        }
    })?;
    Some(found)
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
    /// Reads a certificate (RFC 5280).
    pub(super) fn parse(bytes: &[u8], work: &Work) -> Result<Certificate, Failure> {
        work.spend(1, UNITS_PER_CERTIFICATE)?;
        let fields = whole(bytes, fields).ok_or(Failure::Malformed)?;
        for name in [fields.issuer, fields.subject] {
            let units = if name.is_ascii() {
                UNITS_PER_ASCII_BYTE
            } else {
                UNITS_PER_NON_ASCII_BYTE
            };
            work.spend(name.len(), units)?;
        }
        Self::from_fields(&fields).ok_or(Failure::Malformed)
    }

    fn from_fields(fields: &Fields<'_>) -> Option<Certificate> {
        let [subject, organization] = common_name_and_organization(fields.subject)?;
        let [issuer, other_issuer] = common_name_and_organization(fields.issuer)?;
        let [first, last] = fields.dates;
        Some(Certificate {
            subject: subject.unwrap_or_default(),
            organization: organization.unwrap_or_default(),
            issuer: issuer.or(other_issuer).unwrap_or_default(),
            not_before: date(first)?,
            not_after: date(last)?,
        })
    }
}

struct Fields<'b> {
    issuer: &'b [u8],
    dates: [Element<'b>; 2],
    subject: &'b [u8],
}

fn fields<'b>(certificates: &mut Elements<'b>) -> Option<Fields<'b>> {
    certificates.inside(SEQUENCE, |certificate| {
        let shown = certificate.inside(SEQUENCE, |body| {
            body.optional(EXPLICIT_0, |version| version.integer().map(|_| ()))?;
            body.integer()?;
            body.algorithm()?;
            let shown = Fields {
                issuer: body.take(SEQUENCE)?,
                dates: body.inside(SEQUENCE, |dates| Some([dates.next()?, dates.next()?]))?,
                subject: body.take(SEQUENCE)?,
            };
            body.inside(SEQUENCE, |key| {
                key.algorithm()?;
                key.bits()
            })?;
            body.optional(IMPLICIT_1, unchecked)?;
            body.optional(IMPLICIT_2, unchecked)?;
            body.optional(EXPLICIT_3, |extensions| {
                extensions.take(SEQUENCE).map(|_| ())
            })?;
            Some(shown)
        })?;
        certificate.algorithm()?;
        certificate.bits()?;
        Some(shown)
    })
}

const SIGNED_DATA: [u8; 9] = [0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 1, 7, 2];
const TST_INFO: [u8; 11] = [0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 1, 9, 16, 1, 4];
const OCSP_BASIC: [u8; 9] = [0x2B, 6, 1, 5, 5, 7, 0x30, 1, 1];

/// The data of a time stamp (RFC 3161) is the token, or the response of the
/// authority with its status and the token.
pub(super) fn stamp_time(bytes: &[u8], work: &Work) -> Result<Option<String>, Failure> {
    work.spend(bytes.len(), UNITS_PER_MESSAGE_BYTE)?;
    let is_response = whole(bytes, |data| {
        data.inside(SEQUENCE, |fields| {
            let is_response = fields.has(SEQUENCE);
            unchecked(fields)?;
            Some(is_response)
        })
    });
    let time = whole(bytes, |data| {
        if is_response? {
            data.inside(SEQUENCE, response)
        } else {
            token(data)
        }
    });
    Ok(time)
}

/// The authority gives a time stamp with the status 0, or 1 when it changed the
/// request.
fn response(fields: &mut Elements<'_>) -> Option<String> {
    let status = fields.inside(SEQUENCE, Elements::integer)?;
    matches!(status, [0 | 1]).then_some(())?;
    token(fields)
}

/// A token is a message of the type `SignedData` (RFC 5652, section 5.1).
fn token(data: &mut Elements<'_>) -> Option<String> {
    data.inside(SEQUENCE, |message| {
        message.id(&SIGNED_DATA)?;
        message.inside(EXPLICIT_0, |content| {
            content.inside(SEQUENCE, |signed| {
                signed.integer()?;
                signed.inside(SET, |digests| digests.each(Elements::algorithm))?;
                let time = signed.inside(SEQUENCE, |content| {
                    content.id(&TST_INFO)?;
                    let info = content.inside(EXPLICIT_0, |info| info.take(OCTET_STRING))?;
                    whole(info, stamp_info)
                })?;
                signed.optional(EXPLICIT_0, |chain| {
                    chain.each(|one| fields(one).map(|_| ()))
                })?;
                signed.optional(EXPLICIT_1, unchecked)?;
                signed.inside(SET, signer)?;
                Some(time)
            })
        })
    })
}

/// Reads the content of a time stamp (RFC 3161, section 2.4.2).
fn stamp_info(data: &mut Elements<'_>) -> Option<String> {
    data.inside(SEQUENCE, |info| {
        info.integer()?;
        info.take(OBJECT_IDENTIFIER)?;
        info.inside(SEQUENCE, |imprint| {
            imprint.algorithm()?;
            imprint.take(OCTET_STRING)
        })?;
        info.integer()?;
        let time = std::str::from_utf8(info.take(GENERALIZED_TIME)?).ok()?;
        let time = time::shown(time::without_fraction(time.strip_suffix('Z')?)?)?;
        info.optional(SEQUENCE, unchecked)?;
        info.optional(BOOLEAN, unchecked)?;
        info.optional(INTEGER, unchecked)?;
        info.optional(EXPLICIT_0, unchecked)?;
        info.optional(EXPLICIT_1, unchecked)?;
        Some(time)
    })
}

/// Reads the one signer of a time stamp (RFC 5652, section 5.3).
fn signer(signers: &mut Elements<'_>) -> Option<()> {
    const KEY_IDENTIFIER: u8 = 0x80;
    signers.inside(SEQUENCE, |signer| {
        signer.integer()?;
        let id = signer.next()?;
        matches!(id.tag, SEQUENCE | KEY_IDENTIFIER).then_some(())?;
        signer.algorithm()?;
        signer.optional(EXPLICIT_0, unchecked)?;
        signer.algorithm()?;
        signer.take(OCTET_STRING)?;
        signer.optional(EXPLICIT_1, unchecked)
    })
}

/// Tells whether `bytes` is one answer of a certificate check with the status
/// "successful" (RFC 6960, section 4.2.1), and no other data.
pub(super) fn is_ocsp_response(bytes: &[u8], work: &Work) -> Result<bool, Failure> {
    work.spend(bytes.len(), UNITS_PER_MESSAGE_BYTE)?;
    let answer = whole(bytes, |data| {
        data.inside(SEQUENCE, |response| {
            (response.take(ENUMERATED)? == [0]).then_some(())?;
            response.inside(EXPLICIT_0, |bytes| {
                bytes.inside(SEQUENCE, |bytes| {
                    bytes.id(&OCSP_BASIC)?;
                    bytes.inside(OCTET_STRING, basic_ocsp_response)
                })
            })
        })
    });
    Ok(answer.is_some())
}

fn basic_ocsp_response(data: &mut Elements<'_>) -> Option<()> {
    data.inside(SEQUENCE, |response| {
        response.take(SEQUENCE)?;
        response.algorithm()?;
        response.bits()?;
        response.optional(EXPLICIT_0, |chain| {
            chain.inside(SEQUENCE, |chain| chain.each(|one| fields(one).map(|_| ())))
        })
    })
}
