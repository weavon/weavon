//! The plain text of a document tree, as the Pandoc function `stringify` gives it.
//!
//! The rules come from the oracle (`pandoc.utils.stringify` of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->):
//!
//! - `Str`, `Code` and `Math` give their text.
//! - `Space`, `SoftBreak` and `LineBreak` give one space.
//! - `Quoted` gives curly quotation marks around its content.
//! - `Note` gives no text. A `RawInline` gives one space when its format is
//!   exactly `html` and its text starts with `<br`, and no text in each other
//!   case. `Cite` gives its content only, not the prefix or the suffix of a
//!   citation.
//! - A block gives the text of all its inlines, with no separator. `CodeBlock`,
//!   `RawBlock` and `HorizontalRule` give no text. A caption comes before the
//!   content of a figure or a table.
//! - `MetaBool` gives `true` or `false`. A metadata map gives its values in
//!   key order.
//!
//! The traversal uses a stack on the heap, so a deep tree cannot overflow the
//! call stack. Time is linear in the size of the tree.
//!
//! The file also holds small text parsers: [`read_as_int`],
//! [`normalize_line_endings`] and [`parse_a1_range`].

use super::emoji::replace_emoji_with_aliases;
use super::is_haskell_space;
use crate::FormatId;
use weavon_ast::{Attr, Block, Caption, Format, Inline, MetaValue, QuoteType, Row, Text};

/// Splits an integer that Haskell can `read` into its sign, its base and its
/// digits. Spaces and parentheses can be around it, spaces can follow the `-`,
/// and `0x` and `0o` start other bases. `None` means that it is no integer.
pub fn haskell_integer(text: &str) -> Option<(bool, u32, &str)> {
    let mut text = text.trim_matches(is_haskell_space);
    while let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        text = inner.trim_matches(is_haskell_space);
    }
    let (negative, literal) = match text.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start_matches(is_haskell_space)),
        None => (false, text),
    };
    let (radix, digits) = match literal.as_bytes() {
        [b'0', b'x' | b'X', ..] => (16, literal.get(2..)?),
        [b'0', b'o' | b'O', ..] => (8, literal.get(2..)?),
        _ => (10, literal),
    };
    let valid = !digits.is_empty() && digits.chars().all(|c| c.is_digit(radix));
    valid.then_some((negative, radix, digits))
}

/// Returns the value of a Roman numeral in one case, or `None` when `s` does
/// not match `M* CM? D? CD? C* XC? L? XL? X* IX? V? IV? I*` (oracle probes:
/// `IIIII`, `IVI`, `XCXX` and `LXL` are numerals, `ID`, `IC`, `VV` and `IIV`
/// are not).
pub fn parse_roman_numeral(s: &str) -> Option<u64> {
    const PARTS: [(u8, u8, u16, bool); 13] = [
        (b'M', 0, 1000, true),
        (b'C', b'M', 900, false),
        (b'D', 0, 500, false),
        (b'C', b'D', 400, false),
        (b'C', 0, 100, true),
        (b'X', b'C', 90, false),
        (b'L', 0, 50, false),
        (b'X', b'L', 40, false),
        (b'X', 0, 10, true),
        (b'I', b'X', 9, false),
        (b'V', 0, 5, false),
        (b'I', b'V', 4, false),
        (b'I', 0, 1, true),
    ];
    let bytes = s.as_bytes();
    if bytes.is_empty()
        || !(bytes.iter().all(u8::is_ascii_uppercase) || bytes.iter().all(u8::is_ascii_lowercase))
    {
        return None;
    }
    let mut rest = bytes;
    let mut total: u64 = 0;
    for (first, second, value, repeats) in PARTS {
        loop {
            let matched = if second == 0 {
                rest.first()
                    .is_some_and(|b| b.to_ascii_uppercase() == first)
            } else {
                rest.len() >= 2
                    && rest[0].to_ascii_uppercase() == first
                    && rest[1].to_ascii_uppercase() == second
            };
            if !matched {
                break;
            }
            rest = &rest[if second == 0 { 1 } else { 2 }..];
            total = total.saturating_add(u64::from(value));
            if !repeats {
                break;
            }
        }
    }
    rest.is_empty().then_some(total)
}

/// Reads an integer as `readAsInt` of citeproc does: an optional `-`, then
/// ASCII digits only. The value wraps at 64 bits as a Haskell `Int`.
pub fn read_as_int(text: &str) -> Option<i64> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value = digits.bytes().fold(0i64, |acc, b| {
        acc.wrapping_mul(10).wrapping_add(i64::from(b - b'0'))
    });
    Some(if negative {
        value.wrapping_neg()
    } else {
        value
    })
}

/// Reads an integer as Haskell's `read :: String -> Int` does. A number that
/// is too large keeps its low 64 bits.
pub fn read_haskell_int(text: &str) -> Option<i64> {
    let (is_negative, radix, digits) = haskell_integer(text)?;
    let value = digits
        .chars()
        .filter_map(|c| c.to_digit(radix))
        .fold(0i64, |value, digit| {
            value.wrapping_mul(radix.into()).wrapping_add(digit.into())
        });
    Some(if is_negative {
        value.wrapping_neg()
    } else {
        value
    })
}

/// Returns `true` when `text` contains the ASCII character `byte`. On a long
/// text, `memchr` is faster than `str::contains`.
#[cfg_attr(weavon_dist, optimize(speed))]
pub fn has_byte(text: &str, byte: u8) -> bool {
    memchr::memchr(byte, text.as_bytes()).is_some()
}

/// Changes each tab to spaces up to the next tab stop.
///
/// Returns `None` when the result would be longer than `max_len` bytes. Pandoc
/// runs out of memory for such a tab stop.
pub fn expand_tabs(text: String, tab_stop: usize, max_len: usize) -> Option<String> {
    if tab_stop == 0 || !has_byte(&text, b'\t') {
        return Some(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut column = 0;
    for c in text.chars() {
        if c == '\t' {
            let spaces = tab_stop - column % tab_stop;
            out.len()
                .checked_add(spaces)
                .filter(|&len| len <= max_len)?;
            out.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else {
            out.push(c);
            column = if c == '\n' { 0 } else { column + 1 };
        }
    }
    Some(out)
}

/// Returns `text` with each `\r\n` and each lone `\r` changed to `\n`.
pub fn normalize_line_endings(text: &str) -> String {
    if !has_byte(text, b'\r') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(ch);
        }
    }
    out
}

/// Parses a spreadsheet A1 range (`A1:D20` or `B2`) into the 1-based inclusive
/// `(start_row, start_col, end_row, end_col)`.
pub fn parse_a1_range(range: &str) -> Option<(usize, usize, usize, usize)> {
    let trimmed = range.trim();
    let (start_str, end_str) = match trimmed.split_once(':') {
        Some((a, b)) => (a.trim(), b.trim()),
        None => (trimmed, trimmed),
    };
    let (r1, c1) = parse_a1_cell(start_str)?;
    let (r2, c2) = parse_a1_cell(end_str)?;
    (r1 <= r2 && c1 <= c2).then_some((r1, c1, r2, c2))
}

fn parse_a1_cell(cell: &str) -> Option<(usize, usize)> {
    let split = cell.bytes().position(|b| !b.is_ascii_alphabetic())?;
    let (letters, digits) = cell.split_at(split);
    if letters.is_empty() || digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let col = letters.bytes().try_fold(0usize, |acc, byte| {
        let upper = byte.to_ascii_uppercase();
        acc.checked_mul(26)?
            .checked_add(usize::from(upper - b'A' + 1))
    })?;
    let row = digits.parse::<usize>().ok()?;
    (row > 0 && col > 0).then_some((row, col))
}

enum Node<'a> {
    Inline(&'a Inline),
    Block(&'a Block),
    Meta(&'a MetaValue),
    Literal(&'static str),
}

/// Returns the plain text of inlines.
///
/// ```
/// use weavon_ast::Inline;
/// use weavon_core::shared::stringify;
///
/// let inlines = [Inline::Emph(vec![Inline::Str("a".into())]), Inline::LineBreak, Inline::Str("b".into())];
/// assert_eq!(stringify(&inlines), "a b");
/// ```
pub fn stringify(inlines: &[Inline]) -> Text {
    collect(
        inlines.iter().rev().map(Node::Inline).collect(),
        Purpose::Text,
    )
}

/// The use of a plain text, which decides the rules for emoji.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Purpose {
    /// The text of `stringify`.
    Text,
    /// Identifier text with the CommonMark rules: an emoji span gives its alias.
    /// The caller changes each other emoji in the whole text.
    CommonmarkIdentifier,
    /// Identifier text with the Pandoc rules: an emoji span gives its alias, and
    /// an emoji character in a `Str` gives its first alias. Emoji in code, math
    /// and alias values stay.
    PandocIdentifier,
}

/// Returns the plain text of inlines for a purpose.
///
/// An emoji span has no identifier, the one class `emoji` and the one attribute
/// `data-emoji`.
pub(super) fn identifier_text(inlines: &[Inline], purpose: Purpose) -> Text {
    collect(inlines.iter().rev().map(Node::Inline).collect(), purpose)
}

/// Returns the plain text of blocks: the text of each inline, with no separator.
///
/// ```
/// use weavon_ast::{Block, Inline};
/// use weavon_core::shared::stringify_blocks;
///
/// let blocks = [Block::Para(vec![Inline::Str("a".into())]), Block::Plain(vec![Inline::Str("b".into())])];
/// assert_eq!(stringify_blocks(&blocks), "ab");
/// ```
pub fn stringify_blocks(blocks: &[Block]) -> Text {
    collect(
        blocks.iter().rev().map(Node::Block).collect(),
        Purpose::Text,
    )
}

/// Returns the plain text of a metadata value.
///
/// ```
/// use weavon_ast::MetaValue;
/// use weavon_core::shared::stringify_meta;
///
/// assert_eq!(stringify_meta(&MetaValue::MetaBool(true)), "true");
/// ```
pub fn stringify_meta(value: &MetaValue) -> Text {
    collect(vec![Node::Meta(value)], Purpose::Text)
}

fn collect(mut stack: Vec<Node<'_>>, purpose: Purpose) -> Text {
    let mut out = Text::default();
    while let Some(node) = stack.pop() {
        match node {
            Node::Literal(text) => out.push_str(text),
            Node::Inline(inline) => push_inline(inline, purpose, &mut out, &mut stack),
            Node::Block(block) => push_block(block, &mut stack),
            Node::Meta(value) => push_meta(value, &mut out, &mut stack),
        }
    }
    out
}

fn push_inlines<'a>(inlines: &'a [Inline], stack: &mut Vec<Node<'a>>) {
    stack.extend(inlines.iter().rev().map(Node::Inline));
}

fn push_blocks<'a>(blocks: &'a [Block], stack: &mut Vec<Node<'a>>) {
    stack.extend(blocks.iter().rev().map(Node::Block));
}

pub(super) fn emoji_alias(attr: &Attr) -> Option<&str> {
    match (
        attr.id.as_str(),
        attr.classes.as_slice(),
        attr.attributes.as_slice(),
    ) {
        ("", [class], [(key, alias)]) if class == "emoji" && key == "data-emoji" => Some(alias),
        _ => None,
    }
}

fn push_inline<'a>(
    inline: &'a Inline,
    purpose: Purpose,
    out: &mut Text,
    stack: &mut Vec<Node<'a>>,
) {
    match inline {
        Inline::Str(text) if purpose == Purpose::PandocIdentifier => {
            out.push_str(&replace_emoji_with_aliases(text));
        }
        Inline::Str(text) | Inline::Math(_, text) => out.push_str(text),
        Inline::Code(b) => {
            let (_, text) = &**b;
            out.push_str(text)
        }
        Inline::Space | Inline::SoftBreak | Inline::LineBreak => out.push(' '),
        Inline::RawInline(b) if is_html_break(b) => {
            out.push(' ');
        }
        Inline::RawInline(..) | Inline::Note(_) => {}
        Inline::Span(b) => {
            let (attr, content) = &**b;
            match emoji_alias(attr).filter(|_| purpose != Purpose::Text) {
                Some(alias) => out.push_str(alias),
                None => push_inlines(content, stack),
            }
        }
        Inline::Quoted(kind, content) => {
            let (open, close) = match kind {
                QuoteType::SingleQuote => ("\u{2018}", "\u{2019}"),
                QuoteType::DoubleQuote => ("\u{201C}", "\u{201D}"),
            };
            out.push_str(open);
            stack.push(Node::Literal(close));
            push_inlines(content, stack);
        }
        _ => push_inlines(inline.children().unwrap_or_default(), stack),
    }
}

fn push_block<'a>(block: &'a Block, stack: &mut Vec<Node<'a>>) {
    match block {
        Block::Plain(inlines) | Block::Para(inlines) => {
            push_inlines(inlines, stack);
        }
        Block::Header(b) => {
            let (_, _, inlines) = &**b;
            push_inlines(inlines, stack);
        }
        Block::LineBlock(lines) => {
            for line in lines.iter().rev() {
                push_inlines(line, stack);
            }
        }
        Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
        Block::BlockQuote(blocks) => push_blocks(blocks, stack),
        Block::Div(b) => {
            let (_, blocks) = &**b;
            push_blocks(blocks, stack)
        }
        Block::BulletList(items) => {
            for item in items.iter().rev() {
                push_blocks(item, stack);
            }
        }
        Block::OrderedList(b) => {
            let (_, items) = &**b;
            for item in items.iter().rev() {
                push_blocks(item, stack);
            }
        }
        Block::DefinitionList(items) => {
            for (term, definitions) in items.iter().rev() {
                for definition in definitions.iter().rev() {
                    push_blocks(definition, stack);
                }
                push_inlines(term, stack);
            }
        }
        Block::Figure(b) => {
            let (_, caption, blocks) = &**b;
            push_blocks(blocks, stack);
            push_caption(caption, stack);
        }
        Block::Table(table) => {
            push_rows(&table.foot.rows, stack);
            for body in table.bodies.iter().rev() {
                push_rows(&body.body, stack);
                push_rows(&body.head, stack);
            }
            push_rows(&table.head.rows, stack);
            push_caption(&table.caption, stack);
        }
    }
}

fn push_caption<'a>(caption: &'a Caption, stack: &mut Vec<Node<'a>>) {
    push_blocks(&caption.long, stack);
    if let Some(short) = &caption.short {
        push_inlines(short, stack);
    }
}

fn push_rows<'a>(rows: &'a [Row], stack: &mut Vec<Node<'a>>) {
    for row in rows.iter().rev() {
        for cell in row.cells.iter().rev() {
            push_blocks(&cell.content, stack);
        }
    }
}

fn push_meta<'a>(value: &'a MetaValue, out: &mut Text, stack: &mut Vec<Node<'a>>) {
    match value {
        MetaValue::MetaMap(map) => stack.extend(map.values().rev().map(Node::Meta)),
        MetaValue::MetaList(values) => stack.extend(values.iter().rev().map(Node::Meta)),
        MetaValue::MetaBool(true) => out.push_str("true"),
        MetaValue::MetaBool(false) => out.push_str("false"),
        MetaValue::MetaString(text) => out.push_str(text),
        MetaValue::MetaInlines(inlines) => push_inlines(inlines, stack),
        MetaValue::MetaBlocks(blocks) => push_blocks(blocks, stack),
    }
}

#[inline]
pub(super) fn is_html_break((format, text): &(Format, Text)) -> bool {
    format.0 == FormatId::Html && text.starts_with("<br")
}

#[cfg(test)]
mod tests {
    use weavon_ast::Format;

    use super::*;

    // pandoc.utils.stringify of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
    #[test]
    fn a_raw_html_line_break_gives_a_space() {
        let raw = |format: &str, text: &str| {
            vec![
                Inline::Str("a".into()),
                Inline::raw_inline(Format(format.into()), text.into()),
                Inline::Str("b".into()),
            ]
        };
        assert_eq!(stringify(&raw("html", "<br>")), "a b");
        assert_eq!(stringify(&raw("html", "<br class=x>")), "a b");
        assert_eq!(stringify(&raw("html", "<BR>")), "ab");
        assert_eq!(stringify(&raw("html5", "<br>")), "ab");
        assert_eq!(stringify(&raw("html", " <br>")), "ab");
    }

    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->, `-f markdown+gfm_auto_identifiers`: `[x]{.emoji data-emoji=foo}` gives `foo`,
    // and a second class or attribute keeps the text `x`.
    #[test]
    fn only_an_exact_emoji_span_gives_its_alias() {
        let span = |classes: &[&str], attributes: &[(&str, &str)]| {
            Inline::span(
                Attr {
                    id: weavon_ast::Text::default(),
                    classes: classes.iter().map(|c| Text::new(c)).collect(),
                    attributes: attributes
                        .iter()
                        .map(|(k, v)| (Text::new(k), Text::new(v)))
                        .collect(),
                },
                vec![Inline::Str("x".into())],
            )
        };
        assert_eq!(
            identifier_text(
                &[span(&["emoji"], &[("data-emoji", "foo")])],
                Purpose::CommonmarkIdentifier
            ),
            "foo"
        );
        assert_eq!(
            identifier_text(
                &[span(&["emoji", "b"], &[("data-emoji", "foo")])],
                Purpose::CommonmarkIdentifier
            ),
            "x"
        );
        assert_eq!(
            identifier_text(
                &[span(&["emoji"], &[("data-emoji", "foo"), ("k", "v")])],
                Purpose::CommonmarkIdentifier
            ),
            "x"
        );
        assert_eq!(
            identifier_text(
                &[span(&["emoji"], &[("data-emojo", "foo")])],
                Purpose::CommonmarkIdentifier
            ),
            "x"
        );
        assert_eq!(
            identifier_text(
                &[span(&["emojo"], &[("data-emoji", "foo")])],
                Purpose::CommonmarkIdentifier
            ),
            "x"
        );
        assert_eq!(
            stringify(&[span(&["emoji"], &[("data-emoji", "foo")])]),
            "x"
        );
    }
}
