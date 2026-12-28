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

/// A document of Ichitaro whose property `id` has `text` in code page 932.
pub(crate) fn in_page_932(id: u32, text: &[u8]) -> Vec<u8> {
    let properties = [(1, Property::Codepage(932)), (id, Property::Bytes(text))];
    in_jtd(property_set(&properties))
}

/// A document whose title has a million characters.
pub(crate) fn long_title() -> Vec<u8> {
    let title = "\u{6F22}".repeat(1_000_000);
    in_hwp(property_set(&[(2, Property::Utf16(&title))]))
}

pub(crate) fn cases() -> Vec<Case> {
    let titles = |count: usize| {
        let titles: Vec<_> = (0..count).map(|_| (2, Property::Codepage(1))).collect();
        property_set(&titles)
    };
    let text = |text: &str, len: usize| text.repeat(len / text.len());
    let title = |text: &str| property_set(&[(2, Property::Bytes(text.as_bytes()))]);
    let words = text("a ", 100_000);
    let half = &words[..words.len() / 2];
    let two_texts = [2, 3].map(|id| (id, Property::Utf16(half)));
    let damaged = {
        let summary = vec![("\u{5}HwpSummaryInformation", title(&text("a ", 200_000)))];
        hwp::file(0, hwp::info(), vec![0xFF; 16], summary)
    };
    let keywords = text("a,", 40_000);
    let keywords = |id| property_set(&[(id, Property::Bytes(keywords.as_bytes()))]);
    vec![
        (
            "a summary with a title of ten thousand words",
            in_hwp(title(&text("word ", 50_000))),
            SUCCESS,
        ),
        (
            "a summary with a title of too many words",
            in_hwp(title(&words)),
            LIMIT,
        ),
        (
            "a summary with a title of two times too many words",
            in_hwp(title(&text("a ", 200_000))),
            LIMIT,
        ),
        (
            "a summary with a title of too many words before a damaged section",
            damaged,
            LIMIT,
        ),
        (
            "a summary with two texts of too many words",
            in_hwp(property_set(&two_texts)),
            LIMIT,
        ),
        (
            "a JTD summary with a title of too many words",
            in_jtd(title(&words)),
            LIMIT,
        ),
        (
            "a summary with a title of quotation marks",
            in_hwp(title(&text("\"", 110_000))),
            LIMIT,
        ),
        (
            "a summary with a title of control characters",
            in_jtd(title(&text("\u{1}", 100_000))),
            LIMIT,
        ),
        (
            "a summary with a title of commas and letters",
            in_hwp(keywords(2)),
            SUCCESS,
        ),
        (
            "a summary with too many keywords",
            in_hwp(keywords(5)),
            LIMIT,
        ),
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
