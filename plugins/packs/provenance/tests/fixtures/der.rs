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
        _ => vec![tag, 0x82, (len >> 8) as u8, len as u8],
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

/// A certificate (RFC 5280) with no names. `last_fields` are
/// the fields at the end of its body.
fn certificate_from(tag: u8, dates: [&[u8]; 2], last_fields: &[u8], more: &[u8]) -> Vec<u8> {
    let [first, last] = dates.map(|date| element(tag, date));
    let names = sequence(&[]);
    let body = sequence(&[
        &integer(1),
        &algorithm(),
        &names,
        &sequence(&[&first, &last]),
        &names,
        &sequence(&[&algorithm(), &signature()]),
        last_fields,
    ]);
    sequence(&[&body, &algorithm(), &signature(), more])
}

pub(crate) fn certificate_with(tag: u8, dates: [&[u8]; 2], more: &[u8]) -> Vec<u8> {
    certificate_from(tag, dates, b"", more)
}

pub(crate) fn certificate_with_fields(last: &[u8]) -> Vec<u8> {
    certificate_from(UTC_TIME, [b"260101000000Z", b"460101000000Z"], last, b"")
}

pub(crate) fn certificate() -> Vec<u8> {
    certificate_with(UTC_TIME, [b"260101000000Z", b"460101000000Z"], b"")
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
    pub(crate) more: &'b [u8],
}

/// A time stamp token, a CMS message (RFC 5652).
pub(crate) fn stamp_from(info: &[u8], parts: &StampParts) -> Vec<u8> {
    let explicit = |content: &[u8]| element(0xA0, content);
    let content = sequence(&[&object_id(TST_INFO), &explicit(&element(4, info))]);
    let signer = sequence(&[
        &integer(1),
        &sequence(&[&sequence(&[]), &integer(1)]),
        &algorithm(),
        &algorithm_with(parts.signature_parameters),
        &element(4, &[7; 8]),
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
    sequence(&[&sequence(&[&integer(0)]), &stamp(time)])
}

/// The data of the answer of a certificate check (RFC 6960, section 4.2.1) for
/// one certificate. `more` is after its status and its time.
fn answer_data(more: &[u8]) -> Vec<u8> {
    let time = element(GENERALIZED_TIME, b"20270101083000Z");
    let hash = element(4, &[7; 32]);
    let certificate = sequence(&[&algorithm(), &hash, &hash, &integer(1)]);
    let one = sequence(&[&certificate, b"\x80\0", &time, more]);
    let name = element(0xA1, &sequence(&[]));
    sequence(&[&name, &time, &sequence(&[&one])])
}

fn answer(data: &[u8], more: &[u8]) -> Vec<u8> {
    let basic = sequence(&[data, &algorithm(), &signature()]);
    let bytes = sequence(&[&object_id(BASIC_OCSP), &element(4, &basic)]);
    sequence(&[&element(0x0A, &[0]), &element(0xA0, &bytes), more])
}

/// The answer of a certificate check (RFC 6960).
pub(crate) fn ocsp_response_with(more: &[u8]) -> Vec<u8> {
    answer(&answer_data(b""), more)
}

pub(crate) fn ocsp_response() -> Vec<u8> {
    ocsp_response_with(b"")
}

pub(crate) fn ocsp_response_with_data(data: &[u8]) -> Vec<u8> {
    answer(&sequence(&[data]), b"")
}

pub(crate) fn ocsp_response_with_fields(more: &[u8]) -> Vec<u8> {
    answer(&answer_data(more), b"")
}

/// A certificate revocation list (RFC 5280, section 5) with one certificate.
pub(crate) fn revocation_list(extensions: &[u8]) -> Vec<u8> {
    let time = element(UTC_TIME, b"260101000000Z");
    let revoked = sequence(&[&integer(5), &time, extensions]);
    let body = sequence(&[
        &integer(1),
        &algorithm(),
        &sequence(&[]),
        &time,
        &time,
        &sequence(&[&revoked]),
        &element(0xA0, extensions),
    ]);
    sequence(&[&body, &algorithm(), &signature()])
}
