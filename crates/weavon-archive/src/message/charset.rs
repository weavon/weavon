/// The character sets that the parser decodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Charset {
    Utf8,
    Latin1,
    Windows1252,
}

const LABELS: [(&str, Charset); 16] = [
    ("utf-8", Charset::Utf8),
    ("utf8", Charset::Utf8),
    ("us-ascii", Charset::Utf8),
    ("ascii", Charset::Utf8),
    ("ansi_x3.4-1968", Charset::Utf8),
    ("iso-8859-1", Charset::Latin1),
    ("iso8859-1", Charset::Latin1),
    ("iso_8859-1", Charset::Latin1),
    ("latin1", Charset::Latin1),
    ("latin-1", Charset::Latin1),
    ("l1", Charset::Latin1),
    ("cp819", Charset::Latin1),
    ("windows-1252", Charset::Windows1252),
    ("cp1252", Charset::Windows1252),
    ("x-cp1252", Charset::Windows1252),
    ("windows1252", Charset::Windows1252),
];

/// The characters of the bytes from 0x80 to 0x9F in Windows-1252, from the
/// Unicode mapping table `CP1252.TXT`. Each byte that the table leaves
/// undefined becomes U+FFFD.
const WINDOWS_1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{FFFD}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{FFFD}', '\u{017D}', '\u{FFFD}',
    '\u{FFFD}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{FFFD}', '\u{017E}', '\u{0178}',
];

fn lookup(label: &str) -> Option<Charset> {
    let label = label.trim();
    LABELS
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(label))
        .map(|&(_, charset)| charset)
}

pub(super) fn is_known(label: &str) -> bool {
    lookup(label).is_some()
}

pub(super) fn decode(label: &str, bytes: &[u8]) -> String {
    match lookup(label) {
        Some(Charset::Latin1) => bytes.iter().map(|&byte| char::from(byte)).collect(),
        Some(Charset::Windows1252) => bytes
            .iter()
            .map(|&byte| match byte {
                0x80..=0x9F => WINDOWS_1252_HIGH[usize::from(byte - 0x80)],
                _ => char::from(byte),
            })
            .collect(),
        Some(Charset::Utf8) | None => String::from_utf8_lossy(bytes).into_owned(),
    }
}
