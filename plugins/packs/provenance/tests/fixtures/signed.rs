use provenance::c2pa::cbor::Value;

use super::CERTIFICATE;
use super::credential::sized;
use super::der::{
    GENERALIZED_TIME, UTC_TIME, certificate, certificate_with, element, ocsp_response,
    ocsp_response_with, sequence, stamp, stamp_info, stamp_response, stamp_with,
};
use super::tampered::{FORGED, signed_with};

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
