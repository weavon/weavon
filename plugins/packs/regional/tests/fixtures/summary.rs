//! Documents with a property set (MS-OLEPS) that has much data.

use super::damage::{Case, LIMIT, SUCCESS};
use super::{Property, cfb, hwp, jtd, property_set};

fn in_hwp(summary: Vec<u8>) -> Vec<u8> {
    let section = hwp::section(&[hwp::para("a")]);
    let summary = vec![("\u{5}HwpSummaryInformation", summary)];
    hwp::file(0, hwp::info(), section, summary)
}

fn in_jtd(summary: Vec<u8>) -> Vec<u8> {
    let text = jtd::store(&[jtd::text_stream(&[], &[])]);
    cfb(&[("DocumentText", text), ("\u{5}SummaryInformation", summary)])
}

/// A property set with `count` properties that have the identifier 0.
fn unknown(count: u32) -> Vec<u8> {
    let mut set = property_set(&[]);
    let at = set.len() - 4;
    set[at..].copy_from_slice(&count.to_le_bytes());
    set.resize(set.len() + count as usize * 8, 0);
    set
}

pub(crate) fn cases() -> Vec<Case> {
    let titles = |count: usize| {
        let titles: Vec<_> = (0..count).map(|_| (2, Property::Codepage(1))).collect();
        property_set(&titles)
    };
    vec![
        (
            "a summary with only commas",
            in_jtd(property_set(&[(5, Property::Bytes(&[b','; 500_000]))])),
            LIMIT,
        ),
        (
            "a summary with four thousand properties",
            in_hwp(unknown(4_000)),
            SUCCESS,
        ),
        (
            "an HWP summary with too many properties",
            in_hwp(unknown(130_000)),
            LIMIT,
        ),
        (
            "a JTD summary with too many properties",
            in_jtd(unknown(130_000)),
            LIMIT,
        ),
        (
            "an HWP summary with many more properties",
            in_hwp(unknown(380_000)),
            LIMIT,
        ),
        (
            "a JTD summary with many more properties",
            in_jtd(unknown(380_000)),
            LIMIT,
        ),
        (
            "a summary with too many titles",
            in_jtd(titles(130_000)),
            LIMIT,
        ),
    ]
}
