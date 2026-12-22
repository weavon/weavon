//! The classes, the spaces and the character forms of math symbols.

use super::tree::{Form, Operator, OperatorSize};

/// The class of an atom of a formula. The order is the order of the rows and
/// columns of [`SPACES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Class {
    Ordinary,
    /// A large operator, for example a sum.
    Large,
    /// The name of a function, for example `sin`.
    Function,
    Binary,
    Relation,
    Open,
    Close,
    Punctuation,
    /// A formula between fences.
    Inner,
}

/// The spaces of TeX between two atoms. `1`, `2` and `3` are a thin, a medium
/// and a thick space. `a`, `b` and `c` are the same spaces, which scripts do
/// not have.
const SPACES: [&[u8; 9]; 9] = [
    b"011bc000a",
    b"111bc000a",
    b"111bc000a",
    b"bbb00b00b",
    b"ccc00c00c",
    b"000000000",
    b"011bc000a",
    b"aaa0aaaaa",
    b"a11bca0aa",
];

/// Returns the space between two atoms in em.
pub(super) fn space(before: Class, after: Class, script: bool) -> f64 {
    let eighteenths = match SPACES[before as usize][after as usize] {
        b'1' => 3.0,
        b'a' if !script => 3.0,
        b'b' if !script => 4.0,
        b'c' if !script => 5.0,
        _ => return 0.0,
    };
    eighteenths / 18.0
}

pub(super) fn class_of(operator: &Operator) -> Class {
    match (operator.form, operator.size) {
        (Some(Form::Prefix), _) => return Class::Open,
        (Some(Form::Postfix), _) => return Class::Close,
        (Some(Form::Infix), _) | (None, OperatorSize::Fixed(_)) => return Class::Ordinary,
        (None, _) => {}
    }
    match operator.symbol {
        ',' | ';' => Class::Punctuation,
        '\u{2140}'
        | '\u{220F}'..='\u{2211}'
        | '\u{222B}'..='\u{2233}'
        | '\u{22C0}'..='\u{22C3}'
        | '\u{27D5}'..='\u{27D7}'
        | '\u{2A00}'..='\u{2A21}'
        | '\u{2AFC}'
        | '\u{2AFF}' => Class::Large,
        '!' | '/' | '.' | '\u{2032}'..='\u{2037}' | '\u{2057}' => Class::Ordinary,
        '+'
        | '*'
        | '\u{B1}'
        | '\u{B7}'
        | '\u{D7}'
        | '\u{F7}'
        | '\u{2020}'..='\u{2022}'
        | '\u{2040}'..='\u{204E}'
        | '\u{214B}'
        | '\u{2212}'..='\u{2219}'
        | '\u{2227}'..='\u{222A}'
        | '\u{2238}'
        | '\u{223E}'
        | '\u{2240}'
        | '\u{228C}'..='\u{228E}'
        | '\u{2293}'..='\u{22A1}'
        | '\u{22BA}'..='\u{22BD}'
        | '\u{22C4}'..='\u{22C7}'
        | '\u{22C9}'..='\u{22CC}'
        | '\u{22CE}'..='\u{22CF}'
        | '\u{22D2}'..='\u{22D3}'
        | '\u{2305}'..='\u{2306}'
        | '\u{25B3}'..='\u{25C3}'
        | '\u{25CB}'
        | '\u{25EB}'
        | '\u{27C7}'
        | '\u{27D1}'
        | '\u{27E0}'..='\u{27E5}'
        | '\u{29B5}'..='\u{29C8}'
        | '\u{29F5}'..='\u{29FF}'
        | '\u{2A22}'..='\u{2A65}'
        | '\u{2A71}'..='\u{2A72}' => Class::Binary,
        _ => Class::Relation,
    }
}

/// How a mark covers its base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    /// The glyph `symbol`, which stands for the character `text`.
    Accent { symbol: char, text: char },
    /// A rule.
    Bar,
    /// A symbol that is at least as wide as the base.
    Wide(char),
}

pub(super) fn mark(symbol: char, under: bool) -> Option<Mark> {
    let accent = |form: char| Mark::Accent {
        symbol: form,
        text: symbol,
    };
    Some(match symbol {
        '\u{203E}' => accent('\u{304}'),
        '\u{AF}' | '_' => Mark::Bar,
        '\u{2192}' if !under => accent('\u{20D7}'),
        '\u{2190}' if !under => accent('\u{20D6}'),
        '\u{23B4}' | '\u{23B5}' | '\u{23DC}'..='\u{23E1}' => Mark::Wide(symbol),
        '\u{300}'..='\u{36F}' | '\u{20D0}'..='\u{20F0}' => accent(symbol),
        _ => return None,
    })
}

/// Returns the math italic form of a letter.
pub(super) fn italic(letter: char) -> char {
    let code = u32::from(letter);
    let form = match letter {
        'h' => 0x210E,
        'A'..='Z' => code - 0x41 + 0x1D434,
        'a'..='z' => code - 0x61 + 0x1D44E,
        '\u{3B1}'..='\u{3C9}' => code - 0x3B1 + 0x1D6FC,
        '\u{3F5}' => 0x1D716,
        '\u{3D1}' => 0x1D717,
        '\u{3F0}' => 0x1D718,
        '\u{3D5}' => 0x1D719,
        '\u{3F1}' => 0x1D71A,
        '\u{3D6}' => 0x1D71B,
        '\u{131}' => 0x1D6A4,
        '\u{237}' => 0x1D6A5,
        _ => return letter,
    };
    char::from_u32(form).unwrap_or(letter)
}

/// Returns the character that a reader extracts for a styled letter. A bold,
/// italic, sans-serif or monospaced letter is the plain letter. A script,
/// fraktur or double-struck letter has a meaning of its own.
pub(super) fn source(c: char) -> char {
    match u32::from(c) {
        0x1D400..=0x1D49B
        | 0x1D56C..=0x1D59F
        | 0x1D5A0..=0x1D6A3
        | 0x1D7CE..=0x1D7D7
        | 0x1D7E2..=0x1D7FF => super::plain_letter(c).unwrap_or(c),
        _ => c,
    }
}
