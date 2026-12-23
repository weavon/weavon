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

fn algorithm() -> Vec<u8> {
    sequence(&[&object_id(SHA_256)])
}

fn signature() -> Vec<u8> {
    element(3, &[0, 7, 7])
}

/// A certificate (RFC 5280) with no names.
pub(crate) fn certificate_with(tag: u8, dates: [&[u8]; 2], more: &[u8]) -> Vec<u8> {
    let [first, last] = dates.map(|date| element(tag, date));
    let names = sequence(&[]);
    let body = sequence(&[
        &integer(1),
        &algorithm(),
        &names,
        &sequence(&[&first, &last]),
        &names,
        &sequence(&[&algorithm(), &signature()]),
    ]);
    sequence(&[&body, &algorithm(), &signature(), more])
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

/// A time stamp token, a CMS message (RFC 5652).
pub(crate) fn stamp_with(info: &[u8], more: &[u8]) -> Vec<u8> {
    let explicit = |content: &[u8]| element(0xA0, content);
    let content = sequence(&[&object_id(TST_INFO), &explicit(&element(4, info))]);
    let signer = sequence(&[
        &integer(1),
        &sequence(&[&sequence(&[]), &integer(1)]),
        &algorithm(),
        &algorithm(),
        &element(4, &[7; 8]),
    ]);
    let signed = sequence(&[
        &integer(3),
        &element(0x31, &algorithm()),
        &content,
        &element(0xA0, &certificate()),
        &element(0x31, &signer),
    ]);
    sequence(&[&object_id(SIGNED_DATA), &explicit(&signed), more])
}

pub(crate) fn stamp(time: &[u8]) -> Vec<u8> {
    stamp_with(&stamp_info(time, b""), b"")
}

pub(crate) fn stamp_response(time: &[u8]) -> Vec<u8> {
    sequence(&[&sequence(&[&integer(0)]), &stamp(time)])
}

/// The answer of a certificate check (RFC 6960).
pub(crate) fn ocsp_response_with(more: &[u8]) -> Vec<u8> {
    let basic = sequence(&[&sequence(&[]), &algorithm(), &signature()]);
    let bytes = sequence(&[&object_id(BASIC_OCSP), &element(4, &basic)]);
    sequence(&[&element(0x0A, &[0]), &element(0xA0, &bytes), more])
}

pub(crate) fn ocsp_response() -> Vec<u8> {
    ocsp_response_with(b"")
}
