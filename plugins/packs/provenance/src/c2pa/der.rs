//! X.509 certificates, RFC 3161 time stamps, and OCSP responses in DER. No
//! signature covers the time stamps and the responses in a message. So each
//! reader refuses data that its format does not have.

use weavon_plugin_kit::work::Work;
use weavon_plugin_sdk::Failure;

use super::asn1::{
    BIT_STRING, BOOLEAN, ENUMERATED, Element, Elements, GENERALIZED_TIME, IA5_STRING, INTEGER,
    MAX_VALUE, NULL, OBJECT_IDENTIFIER, OCTET_STRING, SEQUENCE, SET, UTC_TIME, UTF8_STRING, check,
    whole,
};
use super::time::Time;

const UNITS_PER_CERTIFICATE: u64 = 14_500;
const UNITS_PER_ASCII_BYTE: u64 = 100;
const UNITS_PER_NON_ASCII_BYTE: u64 = 450;

const IMPLICIT_0: u8 = 0x80;
const IMPLICIT_1: u8 = 0x81;
const IMPLICIT_2: u8 = 0x82;
const EXPLICIT_0: u8 = 0xA0;
const EXPLICIT_1: u8 = 0xA1;
const EXPLICIT_2: u8 = 0xA2;
const EXPLICIT_3: u8 = 0xA3;
/// The longest digest, of SHA-512.
const MAX_DIGEST: usize = 64;
/// The most bytes of all parts of the text in a status.
const MAX_STATUS_TEXT: usize = 1 << 10;
/// The most bytes of a list of extensions or of attributes.
const MAX_LIST: usize = 32 << 10;

/// An algorithm has an identifier and at most one parameter, which `parameter`
/// reads.
fn algorithm<'b, T>(
    fields: &mut Elements<'b>,
    parameter: impl FnOnce(&mut Elements<'b>) -> Result<T, Failure>,
) -> Result<(), Failure> {
    fields.inside(SEQUENCE, |fields| {
        fields.plain(OBJECT_IDENTIFIER)?;
        if !fields.is_empty() {
            parameter(fields)?;
        }
        Ok(())
    })
}

fn digest_algorithm(fields: &mut Elements<'_>) -> Result<(), Failure> {
    algorithm(fields, |fields| fields.plain(NULL))
}

/// The parameter is `NULL`, or that of RSASSA-PSS (RFC 4055, section 3.1).
fn signature_algorithm(fields: &mut Elements<'_>) -> Result<(), Failure> {
    algorithm(fields, |fields| {
        if fields.has(NULL) {
            return fields.plain(NULL).map(drop);
        }
        fields.inside(SEQUENCE, |fields| {
            fields.optional_inside(EXPLICIT_0, digest_algorithm)?;
            fields.optional_inside(EXPLICIT_1, |mask| algorithm(mask, digest_algorithm))?;
            fields.optional_inside(EXPLICIT_2, |salt| salt.plain(INTEGER))?;
            fields.optional_inside(EXPLICIT_3, |trailer| trailer.plain(INTEGER))
        })
    })
}

fn key_algorithm(fields: &mut Elements<'_>) -> Result<(), Failure> {
    algorithm(fields, |fields| {
        let parameter = fields.any()?;
        check(matches!(parameter.tag, NULL | OBJECT_IDENTIFIER | SEQUENCE))
    })
}

fn digest(fields: &mut Elements<'_>) -> Result<(), Failure> {
    check(fields.take(OCTET_STRING)?.len() <= MAX_DIGEST)
}

/// Reads extensions (RFC 5280, section 4.1).
fn extensions(fields: &mut Elements<'_>) -> Result<(), Failure> {
    fields.inside(SEQUENCE, extension_list)
}

fn extension_list(list: &mut Elements<'_>) -> Result<(), Failure> {
    check(list.len() <= MAX_LIST)?;
    list.each(extension)
}

/// The bytes of the value are one value in DER.
fn extension(list: &mut Elements<'_>) -> Result<(), Failure> {
    list.inside(SEQUENCE, |extension| {
        extension.plain(OBJECT_IDENTIFIER)?;
        extension.optional_plain(BOOLEAN)?;
        let value = extension.take(OCTET_STRING)?;
        check(value.len() <= MAX_VALUE)?;
        whole(value, extension.work, Elements::any)?;
        Ok(())
    })
}

const COMMON_NAME: [u8; 3] = [0x55, 4, 3];
const ORGANIZATION: [u8; 3] = [0x55, 4, 10];

fn each_part_of_name<'b>(
    sets: &mut Elements<'b>,
    mut visit: impl FnMut(&'b [u8], Element<'b>) -> Result<(), Failure>,
) -> Result<(), Failure> {
    sets.each(|sets| {
        sets.inside(SET, |pairs| {
            pairs.each(|pairs| {
                pairs.inside(SEQUENCE, |pair| {
                    let id = pair.plain(OBJECT_IDENTIFIER)?;
                    visit(id, pair.any()?)
                })
            })
        })
    })
}

/// Reads a name. A common name or an organization that is not a text is an error, also
/// in a name that the output does not show.
fn name<'b>(names: &mut Elements<'b>) -> Result<&'b [u8], Failure> {
    let name = names.take(SEQUENCE)?;
    check(name.len() <= MAX_VALUE)?;
    whole(name, names.work, |sets| {
        each_part_of_name(sets, |id, value| {
            let is_shown = [COMMON_NAME, ORGANIZATION].iter().any(|known| id == known);
            check(!is_shown || value.is_text())
        })
    })?;
    Ok(name)
}

fn common_name_and_organization(name: &[u8], work: &Work) -> Result<[Option<String>; 2], Failure> {
    let mut found = [None, None];
    whole(name, work, |sets| {
        each_part_of_name(sets, |id, value| {
            let ids = [COMMON_NAME, ORGANIZATION];
            for (known, found) in ids.iter().zip(&mut found) {
                if id == known {
                    let text = value.text().ok_or(Failure::Malformed)?;
                    found.get_or_insert(text);
                }
            }
            Ok(())
        })
    })?;
    Ok(found)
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
        let fields = whole(bytes, work, fields)?;
        for name in [fields.issuer, fields.subject] {
            let units = if name.is_ascii() {
                UNITS_PER_ASCII_BYTE
            } else {
                UNITS_PER_NON_ASCII_BYTE
            };
            work.spend(name.len(), units)?;
        }
        let [subject, organization] = common_name_and_organization(fields.subject, work)?;
        let [issuer, other_issuer] = common_name_and_organization(fields.issuer, work)?;
        let [first, last] = fields.dates;
        Ok(Certificate {
            subject: subject.unwrap_or_default(),
            organization: organization.unwrap_or_default(),
            issuer: issuer.or(other_issuer).unwrap_or_default(),
            not_before: first.to_string(),
            not_after: last.to_string(),
        })
    }
}

struct Fields<'b> {
    issuer: &'b [u8],
    dates: [Time; 2],
    subject: &'b [u8],
}

fn fields<'b>(certificates: &mut Elements<'b>) -> Result<Fields<'b>, Failure> {
    certificates.inside(SEQUENCE, |certificate| {
        let shown = certificate.inside(SEQUENCE, |body| {
            body.optional_inside(EXPLICIT_0, |version| version.plain(INTEGER))?;
            body.plain(INTEGER)?;
            signature_algorithm(body)?;
            let shown = Fields {
                issuer: name(body)?,
                dates: body.inside(SEQUENCE, |dates| Ok([dates.date()?, dates.date()?]))?,
                subject: name(body)?,
            };
            body.inside(SEQUENCE, |key| {
                key_algorithm(key)?;
                key.plain(BIT_STRING)
            })?;
            body.optional_plain_as(IMPLICIT_1, BIT_STRING)?;
            body.optional_plain_as(IMPLICIT_2, BIT_STRING)?;
            body.optional_inside(EXPLICIT_3, extensions)?;
            Ok(shown)
        })?;
        signature_algorithm(certificate)?;
        certificate.plain(BIT_STRING)?;
        Ok(shown)
    })
}

/// Reads a certificate revocation list (RFC 5280, section 5.1).
fn revocation_list(lists: &mut Elements<'_>) -> Result<(), Failure> {
    lists.inside(SEQUENCE, |list| {
        list.inside(SEQUENCE, |body| {
            body.optional_plain(INTEGER)?;
            signature_algorithm(body)?;
            name(body)?;
            body.date()?;
            if body.has(UTC_TIME) || body.has(GENERALIZED_TIME) {
                body.date()?;
            }
            body.optional_inside(SEQUENCE, |revoked| {
                revoked.each(|revoked| {
                    revoked.inside(SEQUENCE, |one| {
                        one.plain(INTEGER)?;
                        one.date()?;
                        one.optional(SEQUENCE, extensions)
                    })
                })
            })?;
            body.optional_inside(EXPLICIT_0, extensions)
        })?;
        signature_algorithm(list)?;
        list.plain(BIT_STRING)?;
        Ok(())
    })
}

const SIGNED_DATA: [u8; 9] = [0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 1, 7, 2];
const TST_INFO: [u8; 11] = [0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 1, 9, 16, 1, 4];
const OCSP_RESPONSE: [u8; 8] = [0x2B, 6, 1, 5, 5, 7, 16, 2];
const OCSP_BASIC: [u8; 9] = [0x2B, 6, 1, 5, 5, 7, 0x30, 1, 1];

/// Gives `None` for data that breaks a rule of its format.
fn unless_malformed<T>(value: Result<T, Failure>) -> Result<Option<T>, Failure> {
    match value {
        Err(Failure::Malformed) => Ok(None),
        value => value.map(Some),
    }
}

/// The data of a time stamp (RFC 3161) is the token, or the response of the
/// authority with its status and the token.
pub(super) fn stamp_time(bytes: &[u8], work: &Work) -> Result<Option<String>, Failure> {
    let time = whole(bytes, work, |data| {
        data.inside(SEQUENCE, |fields| {
            if fields.has(SEQUENCE) {
                response(fields)
            } else {
                token(fields)
            }
        })
    });
    Ok(unless_malformed(time)?.map(|time| time.to_string()))
}

/// The authority gives a time stamp with the status 0, or 1 when it changed the
/// request.
fn response(fields: &mut Elements<'_>) -> Result<Time, Failure> {
    let status = fields.inside(SEQUENCE, |status| {
        let number = status.plain(INTEGER)?;
        status.optional_inside(SEQUENCE, status_text)?;
        Ok(number)
    })?;
    check(matches!(status, [0 | 1]))?;
    fields.inside(SEQUENCE, token)
}

/// Reads the text of a status (RFC 4210, section 5.1.1), which is one part or
/// more.
fn status_text(parts: &mut Elements<'_>) -> Result<(), Failure> {
    let mut left = MAX_STATUS_TEXT;
    check(!parts.is_empty())?;
    parts.each(|parts| {
        let part = parts.plain(UTF8_STRING)?;
        left = left.checked_sub(part.len()).ok_or(Failure::Malformed)?;
        Ok(())
    })
}

/// A token is a message of the type `SignedData` (RFC 5652, section 5.1).
fn token(message: &mut Elements<'_>) -> Result<Time, Failure> {
    message.id(&SIGNED_DATA)?;
    message.inside(EXPLICIT_0, |content| {
        content.inside(SEQUENCE, |signed| {
            signed.plain(INTEGER)?;
            signed.inside(SET, |digests| digests.each(digest_algorithm))?;
            let time = signed.inside(SEQUENCE, |content| {
                content.id(&TST_INFO)?;
                content.inside(EXPLICIT_0, |info| info.inside(OCTET_STRING, stamp_info))
            })?;
            signed.optional_inside(EXPLICIT_0, |chain| chain.each(fields))?;
            signed.optional_inside(EXPLICIT_1, |lists| lists.each(revocation))?;
            signed.inside(SET, signer)?;
            Ok(time)
        })
    })
}

/// A message has revocation lists, and answers of certificate checks (RFC 5940).
fn revocation(lists: &mut Elements<'_>) -> Result<(), Failure> {
    if !lists.has(EXPLICIT_1) {
        return revocation_list(lists);
    }
    lists.inside(EXPLICIT_1, |other| {
        other.id(&OCSP_RESPONSE)?;
        ocsp_response(other)
    })
}

/// Reads the content of a time stamp (RFC 3161, section 2.4.2).
fn stamp_info(data: &mut Elements<'_>) -> Result<Time, Failure> {
    data.inside(SEQUENCE, |info| {
        info.plain(INTEGER)?;
        info.plain(OBJECT_IDENTIFIER)?;
        info.inside(SEQUENCE, |imprint| {
            digest_algorithm(imprint)?;
            digest(imprint)
        })?;
        info.plain(INTEGER)?;
        let time = info.time()?;
        info.optional_inside(SEQUENCE, |accuracy| {
            accuracy.optional_plain(INTEGER)?;
            accuracy.optional_plain_as(IMPLICIT_0, INTEGER)?;
            accuracy.optional_plain_as(IMPLICIT_1, INTEGER)
        })?;
        info.optional_plain(BOOLEAN)?;
        info.optional_plain(INTEGER)?;
        info.optional_inside(EXPLICIT_0, authority)?;
        info.optional_inside(EXPLICIT_1, extension_list)?;
        Ok(time)
    })
}

/// Reads the name of an authority (RFC 5280, section 4.2.1.6), which is the name
/// in its certificate, an email address, a host, or a URI.
fn authority(names: &mut Elements<'_>) -> Result<(), Failure> {
    const EMAIL: u8 = 0x81;
    const HOST: u8 = 0x82;
    const URI: u8 = 0x86;
    const DIRECTORY: u8 = 0xA4;
    if names.has(DIRECTORY) {
        names.inside(DIRECTORY, name)?;
        return Ok(());
    }
    let mut tags = [EMAIL, HOST, URI].into_iter();
    let tag = tags.find(|&tag| names.has(tag));
    names.plain_as(tag.ok_or(Failure::Malformed)?, IA5_STRING)?;
    Ok(())
}

/// Reads the one signer of a time stamp (RFC 5652, section 5.3).
fn signer(signers: &mut Elements<'_>) -> Result<(), Failure> {
    signers.inside(SEQUENCE, |signer| {
        signer.plain(INTEGER)?;
        if signer.has(IMPLICIT_0) {
            signer.plain(IMPLICIT_0)?;
        } else {
            signer.inside(SEQUENCE, |id| {
                name(id)?;
                id.plain(INTEGER)
            })?;
        }
        digest_algorithm(signer)?;
        signer.optional_inside(EXPLICIT_0, attributes)?;
        signature_algorithm(signer)?;
        signer.plain(OCTET_STRING)?;
        signer.optional_inside(EXPLICIT_1, attributes)
    })
}

fn attributes(list: &mut Elements<'_>) -> Result<(), Failure> {
    check(list.len() <= MAX_LIST)?;
    list.each(|list| {
        list.inside(SEQUENCE, |attribute| {
            attribute.plain(OBJECT_IDENTIFIER)?;
            attribute.inside(SET, |values| values.each(Elements::any))
        })
    })
}

/// Tells whether `bytes` is one answer of a certificate check with the status
/// "successful" (RFC 6960, section 4.2.1), and no other data.
pub(super) fn is_ocsp_response(bytes: &[u8], work: &Work) -> Result<bool, Failure> {
    let response = unless_malformed(whole(bytes, work, ocsp_response))?;
    Ok(response.is_some())
}

fn ocsp_response(data: &mut Elements<'_>) -> Result<(), Failure> {
    data.inside(SEQUENCE, |response| {
        check(response.take(ENUMERATED)? == [0])?;
        response.inside(EXPLICIT_0, |bytes| {
            bytes.inside(SEQUENCE, |bytes| {
                bytes.id(&OCSP_BASIC)?;
                bytes.inside(OCTET_STRING, basic_ocsp_response)
            })
        })
    })
}

fn basic_ocsp_response(data: &mut Elements<'_>) -> Result<(), Failure> {
    data.inside(SEQUENCE, |response| {
        response.inside(SEQUENCE, response_data)?;
        signature_algorithm(response)?;
        response.plain(BIT_STRING)?;
        response.optional_inside(EXPLICIT_0, |chain| {
            chain.inside(SEQUENCE, |chain| chain.each(fields))
        })
    })
}

/// Reads the data that the signature of a certificate check covers.
fn response_data(data: &mut Elements<'_>) -> Result<(), Failure> {
    data.optional_inside(EXPLICIT_0, |version| version.plain(INTEGER))?;
    if data.has(EXPLICIT_1) {
        data.inside(EXPLICIT_1, name)?;
    } else {
        data.inside(EXPLICIT_2, digest)?;
    }
    data.time()?;
    data.inside(SEQUENCE, |answers| {
        check(!answers.is_empty())?;
        answers.each(ocsp_answer)
    })?;
    data.optional_inside(EXPLICIT_1, extensions)
}

fn ocsp_answer(answers: &mut Elements<'_>) -> Result<(), Failure> {
    answers.inside(SEQUENCE, |answer| {
        answer.inside(SEQUENCE, |certificate| {
            digest_algorithm(certificate)?;
            digest(certificate)?;
            digest(certificate)?;
            certificate.plain(INTEGER)
        })?;
        if answer.has(EXPLICIT_1) {
            answer.inside(EXPLICIT_1, |revoked| {
                revoked.time()?;
                revoked.optional_inside(EXPLICIT_0, |reason| reason.plain(ENUMERATED))
            })?;
        } else {
            let status = answer.any()?;
            let is_status = matches!(status.tag, IMPLICIT_0 | IMPLICIT_2);
            check(is_status && status.content.is_empty())?;
        }
        answer.time()?;
        answer.optional_inside(EXPLICIT_0, |next| next.time())?;
        answer.optional_inside(EXPLICIT_1, extensions)
    })
}
