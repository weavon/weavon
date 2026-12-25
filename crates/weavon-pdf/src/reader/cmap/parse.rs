use crate::PdfResult as Result;
use crate::reader::budget::Steps;
use crate::reader::document::Document;
use crate::reader::parser::{Lexer, Token};

use super::{
    CMap, Codespace, MAX_CMAP_DESTINATION, MAX_CMAP_ENTRIES, MAX_CMAP_OPERANDS,
    MAX_CMAP_TEXT_PER_CMAP, be,
};

fn utf16_text(bytes: &[u8]) -> String {
    let units = bytes.chunks(2).map(|pair| {
        u16::from_be_bytes([
            pair.first().copied().unwrap_or(0),
            pair.get(1).copied().unwrap_or(0),
        ])
    });
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// Returns the first [`MAX_CMAP_DESTINATION`] bytes of a destination.
fn destination(bytes: &[u8]) -> &[u8] {
    bytes
        .get(..bytes.len().min(MAX_CMAP_DESTINATION))
        .unwrap_or(bytes)
}

/// Returns the destination bytes plus `offset`, added to the last code
/// unit.
fn increment(bytes: &[u8], offset: u32) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if bytes.len() < 2 {
        let value = bytes.first().copied().map_or(0, u32::from) + offset;
        return char::from_u32(value).map(String::from).unwrap_or_default();
    }
    let mut owned = bytes.to_vec();
    let end = owned.len() - owned.len() % 2;
    if let Some(tail) = owned.get_mut(end - 2..end) {
        let last = u16::from_be_bytes([tail[0], tail[1]]);
        tail.copy_from_slice(&last.wrapping_add(offset as u16).to_be_bytes());
    }
    utf16_text(&owned)
}

/// Parses the CMap of a font. The work takes from the font work of the
/// document.
pub(super) fn font_cmap(document: &mut Document<'_>, data: &[u8]) -> Result<CMap> {
    let mut steps = document.font_steps(MAX_CMAP_ENTRIES);
    let max_text = document.cmap_text.min(MAX_CMAP_TEXT_PER_CMAP);
    let cmap = parse_cmap(data, &mut steps, max_text)?;
    document.spend_font_steps(&steps);
    document.cmap_text = document.cmap_text.saturating_sub(cmap.text);
    document.cmap_truncated |= cmap.truncated;
    Ok(cmap)
}

/// One operand of a CMap section.
#[derive(Debug)]
enum Operand {
    Str(Vec<u8>),
    Array(Vec<Vec<u8>>),
}

/// The kinds of CMap sections that the reader uses.
#[derive(Clone, Copy)]
enum Section {
    Codespace,
    Char,
    Range,
}

impl Section {
    fn of(name: &[u8]) -> Option<Self> {
        Some(match name {
            b"codespacerange" => Self::Codespace,
            b"bfchar" => Self::Char,
            b"bfrange" => Self::Range,
            _ => return None,
        })
    }
}

/// Each code space, each `bfchar` pair and each code of a `bfrange` takes
/// one step, a duplicate code too. So a range such as `<0000> <FFFF>`
/// that repeats many times cannot do unlimited work. Each destination is
/// at most [`MAX_CMAP_DESTINATION`] bytes, and the CMap keeps at most
/// `max_text` bytes of text. The parse stops when no step or no text is
/// left. The error is the deadline.
pub(crate) fn parse_cmap(data: &[u8], steps: &mut Steps<'_>, max_text: usize) -> Result<CMap> {
    let mut cmap = CMap::default();
    let mut lexer = Lexer::new(data, 0);
    let mut operands: Vec<Operand> = Vec::new();
    let mut array: Option<Vec<Vec<u8>>> = None;
    let mut kept = 0usize;
    let mut section: Option<Section> = None;
    let mut wmode = false;
    while let Ok(Some(token)) = lexer.next() {
        let after_wmode = std::mem::replace(
            &mut wmode,
            matches!(&token, Token::Name(name) if name == "WMode"),
        );
        if lexer.tokens.is_multiple_of(4096) {
            steps.check_deadline()?;
        }
        let keep = kept < MAX_CMAP_OPERANDS;
        match token {
            Token::Str(bytes) if keep => {
                kept += 1;
                match &mut array {
                    Some(items) => items.push(bytes),
                    None => operands.push(Operand::Str(bytes)),
                }
            }
            Token::Str(_) => cmap.truncated |= section.is_some(),
            Token::Int(mode) if after_wmode => cmap.vertical = mode == 1,
            Token::ArrayOpen => array = Some(Vec::new()),
            Token::ArrayClose => {
                if let Some(items) = array.take() {
                    if keep {
                        kept += 1;
                        operands.push(Operand::Array(items));
                    } else {
                        cmap.truncated |= section.is_some();
                    }
                }
            }
            Token::Keyword(word) => {
                if let Some(kind) = word.strip_prefix(b"begin").and_then(Section::of) {
                    section = Some(kind);
                } else if word.strip_prefix(b"end").and_then(Section::of).is_some()
                    && let Some(kind) = section.take()
                    && !apply(&mut cmap, kind, &operands, steps, max_text)?
                {
                    cmap.truncated = true;
                    cmap.finish();
                    return Ok(cmap);
                }
                operands.clear();
                array = None;
                kept = 0;
            }
            _ => {}
        }
    }
    cmap.finish();
    Ok(cmap)
}

/// Applies one CMap section. Returns `false` when no step or no text is
/// left.
fn apply(
    cmap: &mut CMap,
    kind: Section,
    operands: &[Operand],
    steps: &mut Steps<'_>,
    max_text: usize,
) -> Result<bool> {
    match kind {
        Section::Codespace => {
            for pair in operands.chunks(2) {
                if !steps.step()? {
                    return Ok(false);
                }
                if let [Operand::Str(low), Operand::Str(high)] = pair
                    && !low.is_empty()
                    && low.len() <= 4
                    && low.len() == high.len()
                    && low <= high
                {
                    cmap.codespaces.push(Codespace {
                        len: low.len(),
                        low: be(low),
                        high: be(high),
                    });
                }
            }
        }
        Section::Char => {
            for pair in operands.chunks(2) {
                if !steps.step()? {
                    return Ok(false);
                }
                if let [Operand::Str(source), Operand::Str(target)] = pair
                    && !source.is_empty()
                    && source.len() <= 4
                    && !cmap.insert(be(source), utf16_text(destination(target)), max_text)
                {
                    return Ok(false);
                }
            }
        }
        Section::Range => {
            for triple in operands.chunks(3) {
                let [Operand::Str(low), Operand::Str(high), target] = triple else {
                    if !steps.step()? {
                        return Ok(false);
                    }
                    continue;
                };
                if low.is_empty() || low.len() > 4 || high.len() != low.len() {
                    if !steps.step()? {
                        return Ok(false);
                    }
                    continue;
                }
                let (low, high) = (be(low), be(high));
                if high < low {
                    if !steps.step()? {
                        return Ok(false);
                    }
                    continue;
                }
                let mut code = low;
                let mut offset = 0u32;
                loop {
                    if !steps.step()? {
                        return Ok(false);
                    }
                    let text = match target {
                        Operand::Array(items) => match items.get(offset as usize) {
                            Some(item) => utf16_text(destination(item)),
                            None => break,
                        },
                        // An empty string is a valid destination: the
                        // code has no text.
                        Operand::Str(target) => increment(destination(target), offset),
                    };
                    if !cmap.insert(code, text, max_text) {
                        return Ok(false);
                    }
                    if code == high {
                        break;
                    }
                    code += 1;
                    offset += 1;
                }
            }
        }
    }
    Ok(true)
}
