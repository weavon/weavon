const SIGNED_DATA: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x07\x02";
const TST_INFO: &[u8] = b"\x2A\x86\x48\x86\xF7\x0D\x01\x09\x10\x01\x04";
const BASIC_OCSP: &[u8] = b"\x2B\x06\x01\x05\x05\x07\x30\x01\x01";
const SHA_256: &[u8] = b"\x60\x86\x48\x01\x65\x03\x04\x02\x01";

pub(crate) const UTC_TIME: u8 = 0x17;
pub(crate) const GENERALIZED_TIME: u8 = 0x18;

pub(crate) fn element(tag: u8, content: &[u8]) -> Vec<u8> {
    let len = content.len();
    let head = match len {
        0..=0x7F => vec![tag, len as u8],
        0x80..=0xFF => vec![tag, 0x81, len as u8],
        0x100..=0xFFFF => vec![tag, 0x82, (len >> 8) as u8, len as u8],
        _ => vec![tag, 0x83, (len >> 16) as u8, (len >> 8) as u8, len as u8],
    };
    [&head, content].concat()
}

pub(crate) fn sequence(fields: &[&[u8]]) -> Vec<u8> {
    element(0x30, &fields.concat())
}

fn integer(value: u8) -> Vec<u8> {
    element(2, &[value])
}

fn object_id(id: &[u8]) -> Vec<u8> {
    element(6, id)
}

fn algorithm_with(parameter: &[u8]) -> Vec<u8> {
    sequence(&[&object_id(SHA_256), parameter])
}

fn algorithm() -> Vec<u8> {
    algorithm_with(b"")
}

/// The parameters of RSASSA-PSS (RFC 4055, section 3.1) with SHA-256.
pub(crate) fn rsassa_pss() -> Vec<u8> {
    let digest = algorithm_with(&[5, 0]);
    let mask = sequence(&[&object_id(b"\x2A\x86\x48\x86\xF7\x0D\x01\x01\x08"), &digest]);
    sequence(&[
        &element(0xA0, &digest),
        &element(0xA1, &mask),
        &element(0xA2, &integer(32)),
    ])
}

/// Extensions (RFC 5280, section 4.2) with one value.
pub(crate) fn extensions(value: &[u8]) -> Vec<u8> {
    sequence(&[&sequence(&[
        &object_id(b"\x55\x1D\x0F"),
        &element(4, value),
    ])])
}

fn signature() -> Vec<u8> {
    element(3, &[0, 7, 7])
}

/// The parts of a certificate (RFC 5280) that change in a test.
pub(crate) struct CertificateParts<'b> {
    pub(crate) date_tag: u8,
    pub(crate) dates: [&'b [u8]; 2],
    /// The parts of the names of the issuer and of the subject.
    pub(crate) name: &'b [u8],
    /// The fields at the end of the body.
    pub(crate) last_fields: &'b [u8],
    /// The content of the bit string of the signature.
    pub(crate) signature: &'b [u8],
    pub(crate) more: &'b [u8],
}

impl Default for CertificateParts<'_> {
    fn default() -> Self {
        CertificateParts {
            date_tag: UTC_TIME,
            dates: [b"260101000000Z", b"460101000000Z"],
            name: b"",
            last_fields: b"",
            signature: &[0, 7, 7],
            more: b"",
        }
    }
}

pub(crate) fn certificate_from(parts: &CertificateParts) -> Vec<u8> {
    let [first, last] = parts.dates.map(|date| element(parts.date_tag, date));
    let name = sequence(&[parts.name]);
    let body = sequence(&[
        &integer(1),
        &algorithm(),
        &name,
        &sequence(&[&first, &last]),
        &name,
        &sequence(&[&algorithm(), &signature()]),
        parts.last_fields,
    ]);
    let signature = element(3, parts.signature);
    sequence(&[&body, &algorithm(), &signature, parts.more])
}

pub(crate) fn certificate_with(date_tag: u8, dates: [&[u8]; 2], more: &[u8]) -> Vec<u8> {
    certificate_from(&CertificateParts {
        date_tag,
        dates,
        more,
        ..CertificateParts::default()
    })
}

pub(crate) fn certificate_with_fields(last_fields: &[u8]) -> Vec<u8> {
    certificate_from(&CertificateParts {
        last_fields,
        ..CertificateParts::default()
    })
}

pub(crate) fn certificate() -> Vec<u8> {
    certificate_from(&CertificateParts::default())
}

/// The part of a name (RFC 5280, section 4.1.2.4) with the common name `text`,
/// which has the type `tag`.
pub(crate) fn common_name(tag: u8, text: &[u8]) -> Vec<u8> {
    part_of_name(b"\x55\x04\x03", tag, text)
}

pub(crate) fn organization(tag: u8, text: &[u8]) -> Vec<u8> {
    part_of_name(b"\x55\x04\x0A", tag, text)
}

fn part_of_name(id: &[u8], tag: u8, text: &[u8]) -> Vec<u8> {
    element(0x31, &sequence(&[&object_id(id), &element(tag, text)]))
}

/// The content of a time stamp (RFC 3161, section 2.4.2).
pub(crate) fn stamp_info(time: &[u8], more: &[u8]) -> Vec<u8> {
    let imprint = sequence(&[&algorithm(), &element(4, &[7; 32])]);
    let fields = [
        &integer(1),
        &object_id(b"\x2A\x03\x04"),
        &imprint,
        &integer(9),
        &element(GENERALIZED_TIME, time),
    ];
    sequence(&[&fields.map(Vec::as_slice).concat(), more])
}

/// The optional parts of a time stamp token.
#[derive(Default)]
pub(crate) struct StampParts<'b> {
    pub(crate) digest_parameter: &'b [u8],
    pub(crate) signature_parameters: &'b [u8],
    pub(crate) revocations: &'b [u8],
    pub(crate) attributes: &'b [u8],
    /// The parts of the name of the authority that gave the certificate.
    pub(crate) issuer: &'b [u8],
    /// The signature, or no byte for a short signature.
    pub(crate) signature: &'b [u8],
    pub(crate) more: &'b [u8],
}

/// A time stamp token, a CMS message (RFC 5652).
pub(crate) fn stamp_from(info: &[u8], parts: &StampParts) -> Vec<u8> {
    let explicit = |content: &[u8]| element(0xA0, content);
    let content = sequence(&[&object_id(TST_INFO), &explicit(&element(4, info))]);
    let signature = match parts.signature {
        [] => &[7; 8],
        signature => signature,
    };
    let signer = sequence(&[
        &integer(1),
        &sequence(&[&sequence(&[parts.issuer]), &integer(1)]),
        &algorithm(),
        &algorithm_with(parts.signature_parameters),
        &element(4, signature),
        parts.attributes,
    ]);
    let signed = sequence(&[
        &integer(3),
        &element(0x31, &algorithm_with(parts.digest_parameter)),
        &content,
        &element(0xA0, &certificate()),
        parts.revocations,
        &element(0x31, &signer),
    ]);
    sequence(&[&object_id(SIGNED_DATA), &explicit(&signed), parts.more])
}

pub(crate) fn stamp_with(info: &[u8], more: &[u8]) -> Vec<u8> {
    let parts = StampParts {
        more,
        ..StampParts::default()
    };
    stamp_from(info, &parts)
}

pub(crate) fn stamp(time: &[u8]) -> Vec<u8> {
    stamp_with(&stamp_info(time, b""), b"")
}

pub(crate) fn stamp_response(time: &[u8]) -> Vec<u8> {
    stamp_response_with(b"", time)
}

/// The answer of a time stamp authority. `status` is after the number of its
/// status.
pub(crate) fn stamp_response_with(status: &[u8], time: &[u8]) -> Vec<u8> {
    sequence(&[&sequence(&[&integer(0), status]), &stamp(time)])
}

/// The data of the answer of a certificate check (RFC 6960, section 4.2.1) for
/// one certificate. `name` has the parts of the name of the authority, and `more`
/// is after the status and the time of the certificate.
fn answer_data(name: &[u8], time: &[u8], more: &[u8]) -> Vec<u8> {
    let time = element(GENERALIZED_TIME, time);
    let hash = element(4, &[7; 32]);
    let certificate = sequence(&[&algorithm(), &hash, &hash, &integer(1)]);
    let one = sequence(&[&certificate, b"\x80\0", &time, more]);
    let name = element(0xA1, &sequence(&[name]));
    sequence(&[&name, &time, &sequence(&[&one])])
}

const ANSWER_TIME: &[u8] = b"20270101083000Z";

fn answer(data: &[u8], more: &[u8]) -> Vec<u8> {
    let basic = sequence(&[data, &algorithm(), &signature()]);
    let bytes = sequence(&[&object_id(BASIC_OCSP), &element(4, &basic)]);
    sequence(&[&element(0x0A, &[0]), &element(0xA0, &bytes), more])
}

/// The answer of a certificate check (RFC 6960).
pub(crate) fn ocsp_response_with(more: &[u8]) -> Vec<u8> {
    answer(&answer_data(b"", ANSWER_TIME, b""), more)
}

pub(crate) fn ocsp_response() -> Vec<u8> {
    ocsp_response_with(b"")
}

pub(crate) fn ocsp_response_with_data(data: &[u8]) -> Vec<u8> {
    answer(&sequence(&[data]), b"")
}

pub(crate) fn ocsp_response_with_fields(more: &[u8]) -> Vec<u8> {
    answer(&answer_data(b"", ANSWER_TIME, more), b"")
}

pub(crate) fn ocsp_response_of(name: &[u8]) -> Vec<u8> {
    answer(&answer_data(name, ANSWER_TIME, b""), b"")
}

pub(crate) fn ocsp_response_at(time: &[u8]) -> Vec<u8> {
    answer(&answer_data(b"", time, b""), b"")
}

pub(crate) fn ocsp_response_with_no_answer() -> Vec<u8> {
    let name = element(0xA1, &sequence(&[]));
    let time = element(GENERALIZED_TIME, ANSWER_TIME);
    ocsp_response_with_data(&[name, time, sequence(&[])].concat())
}

/// A certificate revocation list (RFC 5280, section 5) with one certificate.
/// `issuer` has the parts of the name of its authority.
pub(crate) fn revocation_list(issuer: &[u8], extensions: &[u8]) -> Vec<u8> {
    let time = element(UTC_TIME, b"260101000000Z");
    let revoked = sequence(&[&integer(5), &time, extensions]);
    let body = sequence(&[
        &integer(1),
        &algorithm(),
        &sequence(&[issuer]),
        &time,
        &time,
        &sequence(&[&revoked]),
        &element(0xA0, extensions),
    ]);
    sequence(&[&body, &algorithm(), &signature()])
}
