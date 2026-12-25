use provenance::c2pa::cbor::Value;

use super::CERTIFICATE;
use super::credential::sized;
use super::der::{
    CertificateParts, GENERALIZED_TIME, StampParts, UTC_TIME, certificate, certificate_from,
    certificate_with, certificate_with_fields, common_name, element, extensions, ocsp_response,
    ocsp_response_at, ocsp_response_of, ocsp_response_with, ocsp_response_with_data,
    ocsp_response_with_fields, ocsp_response_with_no_answer, organization, revocation_list,
    rsassa_pss, sequence, stamp, stamp_from, stamp_info, stamp_response, stamp_response_with,
    stamp_with,
};
use super::tampered::{FORGED, signed_with, signed_with_parts};

pub(crate) const TIME: &[u8] = b"20270101083000Z";
const LATER_TIME: &[u8] = b"20301231235959Z";
const CERTIFICATES: Value = Value::Int(33);

fn list(key: &str, items: Vec<Value>) -> Value {
    Value::map([(key, Value::Array(items))])
}

pub(crate) fn stamps<const N: usize>(stamps: [Vec<u8>; N]) -> Value {
    let token = |stamp| Value::map([("val", Value::Bytes(stamp))]);
    list("tstTokens", stamps.into_iter().map(token).collect())
}

pub(crate) fn revocation(answer: Vec<u8>) -> Value {
    list("ocspVals", vec![Value::Bytes(answer)])
}

pub(crate) fn wrong_headers() -> Vec<(&'static str, Value)> {
    let answer = |answer| Value::map([("rVals", revocation(answer))]);
    let stamp2 = |stamp| Value::map([("sigTst2", stamps([stamp]))]);
    let time = |time| Value::map([("temp_signing_time", time)]);
    let forged = FORGED.as_bytes();
    let info = stamp_info(TIME, b"");
    let mut unknown_type = ocsp_response();
    let last = unknown_type
        .windows(3)
        .position(|part| part == [0x30, 1, 1]);
    unknown_type[last.expect("the answer has its type") + 2] = 9;
    let search = [
        forged,
        b"\x06\x0B\x2A\x86\x48\x86\xF7\x0D\x01\x09\x10\x01\x04\xA0\x15\x04\x13\x30\x11\x18\x0F",
        TIME,
        forged,
    ];
    vec![
        (
            "a result of a certificate check that is a text in a sequence",
            answer(sequence(&[forged])),
        ),
        (
            "a result of a certificate check with a text after its fields",
            answer(ocsp_response_with(&element(0x0C, forged))),
        ),
        (
            "a result of a certificate check with a text after its end",
            answer([&ocsp_response(), forged].concat()),
        ),
        (
            "a result of a certificate check with an unknown type",
            answer(unknown_type),
        ),
        (
            "a time stamp with a text before and after its content",
            stamp2(sequence(&[&search.concat()])),
        ),
        (
            "a time stamp with a text after its fields",
            stamp2(stamp_with(&info, &element(0x0C, forged))),
        ),
        (
            "a time stamp with a text after its end",
            stamp2([&stamp(TIME), forged].concat()),
        ),
        (
            "a time stamp with a text after its time",
            stamp2(stamp(b"20270101083000 forgeryZ")),
        ),
        (
            "a time stamp with a text after the fields of its content",
            stamp2(stamp_with(&stamp_info(TIME, &element(0x0C, forged)), b"")),
        ),
        (
            "a time stamp with a day that does not exist",
            stamp2(stamp(b"20270231083000Z")),
        ),
        (
            "a time stamp with a leap second in the middle of a day",
            stamp2(stamp(b"20261231083060Z")),
        ),
        (
            "a time stamp with a leap second in the middle of a month",
            stamp2(stamp(b"20261230235960Z")),
        ),
        (
            "a time stamp with no signer",
            stamp2(sequence(&[&sequence(&[&info])])),
        ),
        ("a time of an old program with no text", time("".into())),
        (
            "a time of an old program with only letters",
            time("Z".repeat(35).as_str().into()),
        ),
        (
            "a time of an old program with only signs",
            time(":::---...+++TTTZZZ".into()),
        ),
        (
            "a time of an old program with an hour that does not exist",
            time("2022-01-11T24:34:41Z".into()),
        ),
        (
            "a time of an old program with a leap second at noon",
            time("2016-12-31T12:59:60Z".into()),
        ),
        (
            "a time of an old program with a leap second that is not at midnight in UTC",
            time("2016-12-31T23:59:60+01:00".into()),
        ),
        (
            "a time of an old program with an unknown tag",
            time(Value::Tag(999, Box::new("2022-01-11T21:34:41Z".into()))),
        ),
        (
            "a time of an old program with two tags",
            time(Value::Tag(
                0,
                Box::new(Value::Tag(0, Box::new("2022-01-11T21:34:41Z".into()))),
            )),
        ),
    ]
}

pub(crate) fn wrong_structures() -> Vec<(&'static str, Value)> {
    let long = FORGED.repeat(1_400).into_bytes();
    let answer = |answer| Value::map([("rVals", revocation(answer))]);
    let stamp2 = |stamp| Value::map([("sigTst2", stamps([stamp]))]);
    let info = |more: &[u8]| stamp2(stamp_with(&stamp_info(TIME, more), b""));
    let from = |parts: StampParts| stamp2(stamp_from(&stamp_info(TIME, b""), &parts));
    let status = |text: &[u8]| {
        let stamp = stamp_response_with(text, TIME);
        Value::map([("sigTst", stamps([stamp]))])
    };
    let nested = (0..200).fold(vec![5, 0], |inner, _| sequence(&[&inner]));
    let attribute = |value: &[u8]| {
        let attribute = sequence(&[b"\x06\x03\x2A\x03\x04", &element(0x31, value)]);
        element(0xA1, &attribute)
    };
    let mut structures = vec![
        (
            "a certificate check with a text in the place of its data",
            answer(ocsp_response_with_data(&long)),
        ),
        (
            "a certificate check with no data",
            answer(ocsp_response_with_data(b"")),
        ),
        (
            "a certificate check with a text in the place of its extensions",
            answer(ocsp_response_with_fields(&element(0xA1, &long))),
        ),
        (
            "a time stamp with a text in the place of its revocation lists",
            from(StampParts {
                revocations: &element(0xA1, &long),
                ..StampParts::default()
            }),
        ),
        (
            "a time stamp with a text in the place of its order",
            info(&element(1, &long)),
        ),
        (
            "a time stamp with an order that is not true or false",
            info(&[1, 1, 1]),
        ),
        (
            "a time stamp with a text in the place of its accuracy",
            info(&sequence(&[&long])),
        ),
        (
            "a time stamp with a nonce that has zeros before it",
            info(&[2, 2, 0, 1]),
        ),
        (
            "a time stamp with a text in the place of its authority",
            info(&element(0xA0, &long)),
        ),
        (
            "a time stamp with a zero byte in the host of its authority",
            info(&element(0xA0, &element(0x82, b"example\0.com"))),
        ),
        (
            "a time stamp with a text in the place of its extensions",
            info(&element(0xA1, &long)),
        ),
        (
            "a time stamp with a text in the place of its attributes",
            from(StampParts {
                attributes: &element(0xA1, &long),
                ..StampParts::default()
            }),
        ),
        (
            "a time stamp with a text in the value of an attribute",
            from(StampParts {
                attributes: &attribute(&long),
                ..StampParts::default()
            }),
        ),
        (
            "a time stamp with too many levels in the value of an attribute",
            from(StampParts {
                attributes: &attribute(&nested),
                ..StampParts::default()
            }),
        ),
        (
            "a time stamp with bytes in the parameter of an algorithm",
            from(StampParts {
                digest_parameter: &element(4, &long),
                ..StampParts::default()
            }),
        ),
        (
            "a time stamp with a zero at the end of its fraction",
            stamp2(stamp(b"20270101083000.50Z")),
        ),
        (
            "a time stamp with a fraction of only zeros",
            stamp2(stamp(b"20270101083000.000000000Z")),
        ),
        (
            "a certificate check with a zero at the end of its fraction",
            answer(ocsp_response_at(b"20270101083000.50Z")),
        ),
        (
            "a certificate check with a fraction of one zero",
            answer(ocsp_response_at(b"20270101083000.0Z")),
        ),
        (
            "a certificate check with an empty list of certificates",
            answer(ocsp_response_with_no_answer()),
        ),
        (
            "a time stamp with an empty text of its authority",
            status(&sequence(&[])),
        ),
        (
            "a time stamp with a text of its authority that is too long",
            status(&sequence(&[&element(0x0C, &long)])),
        ),
        (
            "a time stamp with a line end in the text of its authority",
            status(&sequence(&[&element(0x0C, b"Operation\nOkay")])),
        ),
        (
            "a time stamp with a control character of two bytes in the text of its authority",
            status(&sequence(&[&element(0x0C, "Okay\u{9B}".as_bytes())])),
        ),
        (
            "a time stamp with a signature that is too long",
            from(StampParts {
                signature: &[7; 500_000],
                ..StampParts::default()
            }),
        ),
        (
            "a time stamp with an attribute that is too long",
            from(StampParts {
                attributes: &attribute(&element(4, &[7; 100_000])),
                ..StampParts::default()
            }),
        ),
        (
            "a time stamp with too many attributes",
            from(StampParts {
                attributes: &attribute(&element(4, &[7; 1_000]).repeat(100)),
                ..StampParts::default()
            }),
        ),
        (
            "a time stamp with two parameters of the algorithm of its signature",
            from(StampParts {
                signature_parameters: &[5, 0, 0x30, 0],
                ..StampParts::default()
            }),
        ),
    ];
    structures.extend(
        names_with_a_number()
            .iter()
            .flat_map(|name| structures_with_name(name)),
    );
    structures
}

/// A time stamp and a certificate check with each part that is optional.
pub(crate) fn full_structures() -> Vec<(&'static str, Value)> {
    let extensions = extensions(b"\x03\x02\x07\x80");
    let accuracy = sequence(&[&[2, 1, 1], &[0x80, 1, 5], &[0x81, 1, 5]]);
    let authority = element(0xA0, &element(0xA4, &sequence(&[])));
    let last = [
        &accuracy,
        &[1, 1, 0xFF][..],
        &[2, 1, 9],
        &authority,
        // The context tag is in the place of the tag of the sequence.
        &element(0xA1, &extensions[2..]),
    ];
    let info = stamp_info(TIME, &last.concat());
    let name = [common_name(0x0C, b"A name"), organization(0x13, b"A place")].concat();
    let attribute = sequence(&[b"\x06\x03\x2A\x03\x04", &element(0x31, &extensions)]);
    let parts = StampParts {
        digest_parameter: &[5, 0],
        signature_parameters: &rsassa_pss(),
        revocations: &element(0xA1, &revocation_list(b"", &extensions)),
        attributes: &element(0xA1, &attribute),
        ..StampParts::default()
    };
    let host = element(0xA0, &element(0x86, b"https://example.com/time"));
    let next_time = element(0xA0, &element(GENERALIZED_TIME, LATER_TIME));
    let more = [next_time, element(0xA1, &extensions)].concat();
    let answer = revocation(ocsp_response_with_fields(&more));
    let mut structures = structures_with_name(&name).to_vec();
    structures.extend([
        (
            "a time stamp with each part",
            Value::map([("sigTst2", stamps([stamp_from(&info, &parts)]))]),
        ),
        (
            "a time stamp with the address of its authority",
            Value::map([(
                "sigTst2",
                stamps([stamp_with(&stamp_info(TIME, &host), b"")]),
            )]),
        ),
        (
            "a time stamp with a text of its authority",
            Value::map([(
                "sigTst",
                stamps([stamp_response_with(
                    &sequence(&[&element(0x0C, b"Operation Okay")]),
                    b"20270101083000.05Z",
                )]),
            )]),
        ),
        (
            "a certificate check with each part",
            Value::map([("rVals", answer)]),
        ),
    ]);
    structures
}

/// Each structure that has a name which the output does not show. `name` has the
/// parts of the name.
fn structures_with_name(name: &[u8]) -> [(&'static str, Value); 4] {
    let stamp2 = |stamp| Value::map([("sigTst2", stamps([stamp]))]);
    let from = |parts: StampParts| stamp2(stamp_from(&stamp_info(TIME, b""), &parts));
    let authority = element(0xA0, &element(0xA4, &sequence(&[name])));
    let extensions = extensions(b"\x03\x02\x07\x80");
    [
        (
            "a certificate check with the name of its authority",
            Value::map([("rVals", revocation(ocsp_response_of(name)))]),
        ),
        (
            "a time stamp with the name of its authority",
            stamp2(stamp_with(&stamp_info(TIME, &authority), b"")),
        ),
        (
            "a time stamp with the name of the issuer of its signer",
            from(StampParts {
                issuer: name,
                ..StampParts::default()
            }),
        ),
        (
            "a time stamp with the name of the issuer of its revocation list",
            from(StampParts {
                revocations: &element(0xA1, &revocation_list(name, &extensions)),
                ..StampParts::default()
            }),
        ),
    ]
}

/// A name whose common name, or whose organization, is a number.
fn names_with_a_number() -> [Vec<u8>; 2] {
    const INTEGER: u8 = 2;
    [common_name(INTEGER, &[5]), organization(INTEGER, &[5])]
}

pub(crate) fn full_certificate() -> Vec<u8> {
    let extensions = element(0xA3, &extensions(b"\x03\x02\x07\x80"));
    let last = [&[0x81, 2, 0, 7][..], &[0x82, 2, 0, 7], &extensions];
    unsigned_certificate(Value::Bytes(certificate_with_fields(&last.concat())))
}

/// A certificate with a name in each type of text whose characters have a rule.
pub(crate) fn certificate_with_names() -> Vec<u8> {
    let names = [
        common_name(0x13, b"A-Z (a/z), 'it': 0.9+1=? "),
        common_name(0x12, b"12 345"),
        common_name(0x1A, b"Name* & ~"),
        common_name(0x16, b"name@example.com"),
        common_name(0x0C, "Été".as_bytes()),
        common_name(0x14, b"\xC9t\xE9"),
        common_name(0x1B, b"\xC9t\xE9"),
        // The last byte of each character is a line end.
        common_name(0x1E, &[1, 0x0A, 0x20, 0x0A]),
        common_name(0x1C, &[0, 0, 1, 0x0A]),
    ];
    unsigned_certificate(Value::Bytes(certificate_from(&CertificateParts {
        name: &names.concat(),
        ..CertificateParts::default()
    })))
}

pub(crate) fn with_signer_name(tag: u8, text: &[u8]) -> Vec<u8> {
    with_signer_names(&[common_name(tag, text)])
}

pub(crate) fn with_signer_names(names: &[Vec<u8>]) -> Vec<u8> {
    let certificate = certificate_from(&CertificateParts {
        name: &names.concat(),
        ..CertificateParts::default()
    });
    let header = Value::Map(vec![
        (Value::Int(1), Value::Int(-7)),
        (CERTIFICATES, Value::Bytes(certificate)),
    ]);
    signed_with(0, Value::Bytes(header.to_bytes()))
}

/// The name `A` in the type UniversalString, which has four bytes for each character.
pub(crate) fn with_wide_signer_name() -> Vec<u8> {
    with_signer_name(0x1C, &[0, 0, 0, b'A'])
}

/// A signed image with `certificate` only in the header that the signature does
/// not cover.
pub(crate) fn unsigned_certificate(certificate: Value) -> Vec<u8> {
    let algorithm = Value::Map(vec![(Value::Int(1), Value::Int(-7))]);
    signed_with_parts(&[
        (0, Value::Bytes(algorithm.to_bytes())),
        (1, Value::Map(vec![(CERTIFICATES, certificate)])),
    ])
}

pub(crate) fn wrong_unsigned_certificates() -> Vec<(&'static str, Vec<u8>)> {
    let long = FORGED.repeat(1_400).into_bytes();
    let with = |last: &[u8]| Value::Bytes(certificate_with_fields(last));
    let named = |tag: u8, text: &[u8]| {
        Value::Bytes(certificate_from(&CertificateParts {
            name: &common_name(tag, text),
            ..CertificateParts::default()
        }))
    };
    let of_long_values = element(0x30, &element(4, &[7; 4_000]).repeat(25));
    let cases = [
        (
            "a certificate with control characters in a printable name",
            named(0x13, b"Evil\x00\x01\x07\x7FName"),
        ),
        (
            "a certificate with a character that a printable name cannot have",
            named(0x13, b"Name*"),
        ),
        (
            "a certificate with a letter in a numeric name",
            named(0x12, b"12a"),
        ),
        (
            "a certificate with a control character in a visible name",
            named(0x1A, b"Name\x7F"),
        ),
        (
            "a certificate with a zero byte in a name in UTF-8",
            named(0x0C, b"good.example\0.com"),
        ),
        (
            "a certificate with a zero byte in a name in ASCII",
            named(0x16, b"good.example\0.com"),
        ),
        (
            "a certificate with a line end in a Teletex name",
            named(0x14, b"Good\nName"),
        ),
        (
            "a certificate with an escape character in a general name",
            named(0x1B, b"Good\x1BName"),
        ),
        (
            "a certificate with a zero in a name with two bytes for each character",
            named(0x1E, &[0, b'A', 0, 0]),
        ),
        (
            "a certificate with a line end in a name with four bytes for each character",
            named(0x1C, &[0, 0, 0, b'A', 0, 0, 0, b'\n']),
        ),
        (
            "a certificate with the first control character of two bytes in a name in UTF-8",
            named(0x0C, "Good\u{80}Name".as_bytes()),
        ),
        (
            "a certificate with a control character of two bytes in a name in UTF-8",
            named(0x0C, "Good\u{9B}Name".as_bytes()),
        ),
        (
            "a certificate with a control character above 0x7F in a Teletex name",
            named(0x14, b"Good\x80Name"),
        ),
        (
            "a certificate with a control character above 0x7F in a general name",
            named(0x1B, b"Good\x9FName"),
        ),
        (
            "a certificate with the character 0x9B in a name with two bytes for each character",
            named(0x1E, &[0, b'A', 0, 0x9B]),
        ),
        (
            "a certificate with one half of a UTF-16 pair in its name",
            named(0x1E, &[0xD8, 0]),
        ),
        (
            "a certificate with the second half of a UTF-16 pair before the first half",
            named(0x1E, &[0xDC, 0, 0xD8, 0]),
        ),
        (
            "a certificate with one byte after a name with two bytes for each character",
            named(0x1E, &[0, b'A', 0]),
        ),
        (
            "a certificate with the character 0x80 in a name with four bytes for each character",
            named(0x1C, &[0, 0, 0, b'A', 0, 0, 0, 0x80]),
        ),
        (
            "a certificate with a character above the last one of Unicode",
            named(0x1C, &[0, 0x11, 0, 0]),
        ),
        (
            "a certificate with one half of a UTF-16 pair in a name with four bytes for each character",
            named(0x1C, &[0, 0, 0xD8, 0]),
        ),
        (
            "a certificate with three bytes after a name with four bytes for each character",
            named(0x1C, &[0, 0, 0, b'A', 0, 0, 0]),
        ),
        (
            "a certificate with a name that is too long",
            named(0x0C, &[b'a'; 100_000]),
        ),
        (
            "a certificate with a signature that is too long",
            Value::Bytes(certificate_from(&CertificateParts {
                signature: &[0; 500_000],
                ..CertificateParts::default()
            })),
        ),
        (
            "a certificate with an extension that is too long",
            with(&element(0xA3, &extensions(&element(4, &[7; 100_000])))),
        ),
        (
            "a certificate with an extension of many values",
            with(&element(0xA3, &extensions(&of_long_values))),
        ),
        (
            "a certificate with a text in the place of the number of its issuer",
            with(&element(0x81, &long)),
        ),
        (
            "a certificate with a text in the place of its extensions",
            with(&element(0xA3, &sequence(&[&long]))),
        ),
        (
            "a certificate with a text in the value of an extension",
            with(&element(0xA3, &extensions(&long))),
        ),
        ("a text in the place of a certificate", FORGED.into()),
        ("an empty list of certificates", Value::Array(Vec::new())),
    ];
    let numbers = names_with_a_number().map(|name| {
        let certificate = certificate_from(&CertificateParts {
            name: &name,
            ..CertificateParts::default()
        });
        (
            "a certificate with a number in its name",
            Value::Bytes(certificate),
        )
    });
    let cases = cases.into_iter().chain(numbers);
    let cases = cases.map(|(name, certificate)| (name, unsigned_certificate(certificate)));
    cases.collect()
}

pub(crate) fn two_times() -> Vec<(&'static str, Value)> {
    vec![
        (
            "a time stamp of each type",
            Value::map([
                ("sigTst", stamps([stamp_response(TIME)])),
                ("sigTst2", stamps([stamp(LATER_TIME)])),
            ]),
        ),
        (
            "two time stamps of one type",
            Value::map([("sigTst2", stamps([stamp(LATER_TIME), stamp(TIME)]))]),
        ),
    ]
}

pub(crate) fn wrong_messages() -> Vec<(&'static str, Vec<u8>)> {
    let algorithm = (Value::Int(1), Value::Int(-7));
    let header = |certificate| {
        let certificate = (CERTIFICATES, Value::Bytes(certificate));
        Value::Map(vec![algorithm.clone(), certificate]).to_bytes()
    };
    let protected = |header| signed_with(0, Value::Bytes(header));
    let dates = |tag, first: &[u8]| {
        let last: &[u8] = if tag == UTC_TIME {
            b"460101000000Z"
        } else {
            b"20460101000000Z"
        };
        protected(header(certificate_with(tag, [first, last], b"")))
    };
    let body = sequence(&[&sequence(&[&[2, 1, 1], b"\x30\0\x30\0"])]);
    let fields = sequence(&[
        &[2, 1, 1],
        b"\x30\0\x30\0",
        &sequence(&[&element(UTC_TIME, b"260101000000Z").repeat(2)]),
        b"\x30\0",
    ]);
    vec![
        (
            "a certificate with a text after its end",
            protected(header([&certificate(), FORGED.as_bytes()].concat())),
        ),
        (
            "a certificate with a text after its fields",
            protected(header(certificate_with(
                UTC_TIME,
                [b"260101000000Z", b"460101000000Z"],
                &element(0x0C, FORGED.as_bytes()),
            ))),
        ),
        (
            "a certificate with no key and no signature",
            protected(header(sequence(&[&fields]))),
        ),
        ("a certificate with no dates", protected(header(body))),
        (
            "a certificate with bytes in the place of the text of its name",
            with_signer_name(4, b"Good\0Name"),
        ),
        (
            "a certificate with bytes in the place of the text of its second name",
            with_signer_names(&[common_name(0x0C, b"Good"), common_name(4, b"Evil")]),
        ),
        (
            "a certificate with a number in the place of the text of its second name",
            with_signer_names(&[common_name(0x0C, b"Good"), common_name(2, b"\x07")]),
        ),
        (
            "a certificate with no value in the place of the text of its second name",
            with_signer_names(&[common_name(0x0C, b"Good"), common_name(5, b"")]),
        ),
        (
            "a certificate with bytes in the place of the text of its second organization",
            with_signer_names(&[organization(0x0C, b"Good"), organization(4, b"Evil")]),
        ),
        (
            "a certificate with a text in its first date",
            dates(GENERALIZED_TIME, b"20260101000000FORGERYZ"),
        ),
        (
            "a certificate with a date that has no seconds",
            dates(UTC_TIME, b"2601010000Z"),
        ),
        (
            "a certificate with a month that does not exist",
            dates(UTC_TIME, b"261301000000Z"),
        ),
        (
            "zeros after the header that the signature covers",
            protected([header(CERTIFICATE.to_vec()), vec![0; 32]].concat()),
        ),
    ]
}

pub(crate) fn salt() -> Vec<u8> {
    sized(b"c2sh", b"32 bytes of the unsigned c2pa id")
}
