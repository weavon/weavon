mod windows;
mod words;

use crate::CrateResult as Result;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::{Error, SourceSpan};

pub(crate) use words::Word;

#[derive(Clone, Copy)]
pub(crate) enum Token<'a> {
    Open(usize),
    Close,
    Word(Word, Option<i64>),
    Text(&'a str),
    Hex(u8),
    Binary(&'a str),
    Symbol(char),
}

pub(crate) fn tokenize<'a>(
    input: &'a str,
    max_depth: usize,
    mut ranges: Option<&mut Vec<SourceSpan>>,
) -> Result<Vec<Token<'a>>> {
    let mut tokens = Vec::new();
    let mut groups = Vec::new();
    let mut skipped_depth = None;
    let mut recent = words::WordCache::new();
    let mut pos = 0;
    let bytes = input.as_bytes();
    while let Some(&byte) = bytes.get(pos) {
        let start = pos;
        pos += 1;
        let token = match byte {
            b'{' => {
                if groups.len() >= max_depth {
                    return Err(crate::app_err("RTF groups are nested too deeply.").into());
                }
                groups.push(tokens.len());
                Token::Open(0)
            }
            b'}' => {
                let Some(open) = groups.pop() else { break };
                if let Some(depth) = skipped_depth {
                    if groups.len() >= depth {
                        continue;
                    }
                    skipped_depth = None;
                }
                *tokens.at_mut(open) = Token::Open(tokens.len());
                Token::Close
            }
            b'\r' | b'\n' => continue,
            b'\\' if bytes.get(pos).is_some_and(u8::is_ascii_alphabetic) => {
                let name;
                (name, pos) = recent.word(input, pos);
                let negative = bytes.get(pos) == Some(&b'-')
                    && bytes.get(pos + 1).is_some_and(u8::is_ascii_digit);
                pos += usize::from(negative);
                let number_start = pos;
                let mut value = 0u64;
                while let Some(&byte @ b'0'..=b'9') = bytes.get(pos) {
                    let digit = u64::from(byte - b'0');
                    value = value.saturating_mul(10).saturating_add(digit);
                    if name == Word::U {
                        value &= 0xffff;
                    }
                    pos += 1;
                }
                let number = (number_start != pos).then(|| {
                    if negative {
                        0i64.saturating_sub_unsigned(value)
                    } else {
                        0i64.saturating_add_unsigned(value)
                    }
                });
                if bytes.get(pos) == Some(&b' ') {
                    pos += 1;
                }
                if name == Word::Bin {
                    let count = number.unwrap_or(0);
                    let count = usize::try_from(count).unwrap_or_default();
                    let mut rest = weavon_core::shared::str_from(input, pos).chars();
                    for _ in 0..count {
                        if rest.next().is_none() {
                            return Err(parse_error(input, input.len()));
                        }
                    }
                    let end = input.len() - rest.as_str().len();
                    let token = Token::Binary(weavon_core::shared::str_range(input, pos, end));
                    pos = end;
                    token
                } else {
                    Token::Word(name, number)
                }
            }
            b'\\' if bytes.get(pos) == Some(&b'\'') => {
                pos += 1;
                let digit = |index: usize| {
                    bytes
                        .get(index)
                        .and_then(|b| (*b as char).to_digit(16))
                        .ok_or_else(|| parse_error(input, index.min(input.len())))
                };
                let value = 16 * digit(pos)? + digit(pos + 1)?;
                pos += 2;
                Token::Hex(value as u8)
            }
            b'\\' => {
                let Some(symbol) = weavon_core::shared::str_from(input, pos).chars().next() else {
                    return Err(parse_error(input, pos));
                };
                pos += symbol.len_utf8();
                if symbol == '\r' && bytes.get(pos) == Some(&b'\n') {
                    pos += 1;
                }
                Token::Symbol(symbol)
            }
            _ => {
                while let Some(byte) = bytes.get(pos)
                    && !matches!(byte, b'{' | b'}' | b'\\' | b'\r' | b'\n')
                {
                    pos += 1;
                }
                Token::Text(weavon_core::shared::str_range(input, start, pos))
            }
        };
        if skipped_depth.is_some() {
            continue;
        }
        let range = || SourceSpan::from_range(start..pos).unwrap_or_default();
        // An unknown word writes nothing, so one token stands for a run of them. It
        // has the range of the last one, because the end of a table span can be there.
        if let (Token::Word(Word::Other, _), Some(Token::Word(Word::Other, _))) =
            (token, tokens.last())
        {
            if let Some(last) = ranges.as_mut().and_then(|ranges| ranges.last_mut()) {
                *last = range();
            }
            continue;
        }
        if let Token::Word(Word::Opaque, _) = token
            && let Some(&open) = groups.last()
            && matches!(
                tokens.get(open + 1..).unwrap_or_default(),
                [Token::Symbol('*')]
            )
        {
            // Keep the destination header. Validate the payload without storing its tokens.
            skipped_depth = Some(groups.len());
        }
        tokens.push(token);
        if let Some(ranges) = &mut ranges {
            ranges.push(range());
        }
    }
    if !groups.is_empty() {
        return Err(parse_error(input, input.len()));
    }
    Ok(tokens)
}

#[cold]
fn parse_error(input: &str, pos: usize) -> crate::BoxError {
    let before = weavon_core::shared::str_to(input, pos);
    let line =
        before.bytes().filter(|byte| *byte == b'\n').count() + 1 + usize::from(pos == input.len());
    let start = before.rfind('\n').map_or(0, |index| index + 1);
    let column = weavon_core::shared::str_from(before, start).chars().count() + 1;
    let source = weavon_core::shared::str_from(input, start)
        .split('\n')
        .next()
        .unwrap_or_default()
        .replace('\t', " ");
    let unexpected = weavon_core::shared::str_from(input, pos)
        .chars()
        .next()
        .map_or_else(
            || "end of input".to_owned(),
            |character| format!("{character:?}"),
        );
    Error::Parse(weavon_core::shared::text_owned(weavon_data::concat_slices(
        &[
            "Error at (line ",
            &weavon_data::usize_str(line),
            ", column ",
            &weavon_data::usize_str(column),
            "):\nunexpected ",
            &unexpected,
            "\n",
            &source,
            "\n",
            &(" ".repeat(column - 1)),
            "^",
        ],
    )))
    .into()
}

#[derive(Clone, Copy, Default)]
pub(crate) enum CodePage {
    #[default]
    Ansi,
    Mac,
    Pc,
    Pca,
    Windows(u8),
}

impl CodePage {
    pub(crate) fn windows(number: i64) -> Option<Self> {
        Some(match number {
            1250 => Self::Windows(3),
            1251 => Self::Windows(4),
            1252 => Self::Ansi,
            1253 => Self::Windows(5),
            1254 => Self::Windows(6),
            1255 => Self::Windows(7),
            1256 => Self::Windows(8),
            1257 => Self::Windows(9),
            1258 => Self::Windows(10),
            _ => return None,
        })
    }

    pub(crate) fn decode(self, byte: u8) -> char {
        let value = match byte.checked_sub(128) {
            None => u16::from(byte),
            Some(i) => {
                let idx = usize::from(i);
                match self {
                    Self::Ansi => ANSI.get(idx).copied().unwrap_or(u16::from(byte)),
                    Self::Mac => windows::lookup(windows::MAC_IDX, idx),
                    Self::Pc => windows::lookup(windows::PC_IDX, idx),
                    Self::Pca => windows::lookup(windows::PCA_IDX, idx),
                    Self::Windows(page) => windows::lookup(usize::from(page), idx),
                }
            }
        };
        char::from_u32(u32::from(value)).unwrap_or('\u{fffd}')
    }
}

const ANSI: [u16; 32] = [
    8364, 129, 8218, 402, 8222, 8230, 8224, 8225, 710, 8240, 352, 8249, 338, 141, 381, 143, 144,
    8216, 8217, 8220, 8221, 8226, 8211, 8212, 732, 8482, 353, 8250, 339, 157, 382, 376,
];

#[cfg(test)]
mod tests {
    use super::{CodePage, Token, Word, tokenize, windows};

    #[test]
    fn validates_opaque_destinations_without_retaining_their_payload() {
        let payload = r"{\ignored\bin3 a}b}";
        let input = format!(r"{{\rtf1{{\*\datafield {}}}X}}", payload.repeat(8192));
        let Ok(tokens) = tokenize(&input, 3, None) else {
            panic!("Expected a valid opaque destination");
        };
        assert_eq!(tokens.len(), 8);
        assert!(matches!(
            &tokens[2..7],
            [
                Token::Open(5),
                Token::Symbol('*'),
                Token::Word(Word::Opaque, None),
                Token::Close,
                Token::Text("X")
            ]
        ));
        assert!(tokenize(&input, 2, None).is_err());
        assert!(tokenize(r"{\rtf1{\*\datafield \'zz}}", 3, None).is_err());
    }

    #[test]
    fn maps_the_selected_code_page() {
        for (code_page, byte, expected) in [
            (CodePage::Ansi, 0x80, '€'),
            (CodePage::Ansi, 0x81, '\u{81}'),
            (CodePage::Mac, 0xa0, 'Ý'),
            (CodePage::Pc, 0x9b, '¢'),
            (CodePage::Pca, 0x9b, 'ø'),
        ] {
            assert_eq!(code_page.decode(byte), expected);
        }
        let mut flat = Vec::with_capacity(windows::PAGE_COUNT * 128 * 2);
        for page in 0..windows::PAGE_COUNT {
            for i in 0..128 {
                flat.extend_from_slice(&windows::lookup(page, i).to_le_bytes());
            }
        }
        assert_eq!(
            weavon_core::revision::Sha256Digest::of(&flat).to_string(),
            "7579a363adf3fea94558a2e4e235efe283b1a1b5265673ee86a46fe6ab8e0951"
        );
    }
}
