use std::collections::BTreeMap;
use std::fmt::Write as _;

use weavon::FormatId;
use weavon::shield::{ShieldInput, ShieldOptions, ShieldReport, scan};

#[derive(Debug, Clone)]
pub(crate) struct Fixture {
    pub(crate) label: String,
    pub(crate) format: FormatId,
    pub(crate) name: String,
    pub(crate) bytes: Vec<u8>,
}

impl Fixture {
    pub(crate) fn new(label: String, format: FormatId, bytes: impl Into<Vec<u8>>) -> Self {
        let name = format!("{}.{}", label.replace('/', "-"), extension(format));
        Fixture {
            label,
            format,
            name,
            bytes: bytes.into(),
        }
    }

    pub(crate) fn scan(&self, options: &ShieldOptions) -> ShieldReport {
        let input = ShieldInput::new(&self.bytes)
            .with_format(self.format)
            .with_source_name(&self.name);
        scan(&input, options)
    }

    pub(crate) fn group(&self) -> &str {
        match self.label.match_indices('/').nth(1) {
            Some((end, _)) => &self.label[..end],
            None => &self.label,
        }
    }
}

fn extension(format: FormatId) -> &'static str {
    match format {
        FormatId::Plain => "txt",
        FormatId::Html => "html",
        FormatId::Markdown => "md",
        FormatId::Latex => "tex",
        FormatId::Rst => "rst",
        FormatId::Asciidoc => "adoc",
        FormatId::Org => "org",
        FormatId::Rtf => "rtf",
        FormatId::Docx => "docx",
        FormatId::Pptx => "pptx",
        FormatId::Xlsx => "xlsx",
        FormatId::Odt => "odt",
        FormatId::Epub => "epub",
        FormatId::Pdf => "pdf",
        _ => "bin",
    }
}

pub(crate) fn census(fixtures: &[Fixture]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for fixture in fixtures {
        *counts.entry(fixture.group().to_owned()).or_insert(0) += 1;
    }
    counts
}

pub(crate) fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

pub(crate) fn escape_latex(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '$' | '%' | '&' | '#' | '_' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            '~' => out.push_str("\\textasciitilde{}"),
            '^' => out.push_str("\\textasciicircum{}"),
            '\\' => out.push_str("\\textbackslash{}"),
            c => out.push(c),
        }
    }
    out
}

pub(crate) fn escape_rtf(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{}?", *unit as i16);
                }
            }
        }
    }
    out
}

pub(crate) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

pub(crate) fn tags(text: &str) -> String {
    text.chars()
        .filter(|c| matches!(c, ' '..='~'))
        .filter_map(|c| char::from_u32(0xE0000 + u32::from(c)))
        .collect()
}

/// Returns the WinAnsiEncoding byte of `c` (ISO 32000-1, Annex D.2).
pub(crate) fn win_ansi(c: char) -> Option<u8> {
    const HIGH: [(char, u8); 27] = [
        ('€', 0x80),
        ('‚', 0x82),
        ('ƒ', 0x83),
        ('„', 0x84),
        ('…', 0x85),
        ('†', 0x86),
        ('‡', 0x87),
        ('ˆ', 0x88),
        ('‰', 0x89),
        ('Š', 0x8A),
        ('‹', 0x8B),
        ('Œ', 0x8C),
        ('Ž', 0x8E),
        ('‘', 0x91),
        ('’', 0x92),
        ('“', 0x93),
        ('”', 0x94),
        ('•', 0x95),
        ('–', 0x96),
        ('—', 0x97),
        ('˜', 0x98),
        ('™', 0x99),
        ('š', 0x9A),
        ('›', 0x9B),
        ('œ', 0x9C),
        ('ž', 0x9E),
        ('Ÿ', 0x9F),
    ];
    match u32::from(c) {
        0x20..=0x7E | 0xA0..=0xFF => u8::try_from(u32::from(c)).ok(),
        _ => HIGH.iter().find(|(k, _)| *k == c).map(|&(_, byte)| byte),
    }
}

pub(crate) fn is_win_ansi(text: &str) -> bool {
    text.chars().all(|c| win_ansi(c).is_some())
}

pub(crate) fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}
