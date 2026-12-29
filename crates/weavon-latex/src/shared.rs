//! Utilities that other writers also need: URI decoding, number formatting
//! and image dimensions.

use weavon_ast::{Attr, Block, Caption, Inline, Row};

pub(crate) fn no_inline(_: &Inline) -> bool {
    false
}

pub(crate) fn no_block(_: &Block) -> bool {
    false
}

enum WalkMode<'a> {
    Test(fn(&Inline) -> bool, fn(&Block) -> bool),
    Attrs(&'a mut Vec<String>, &'a mut bool),
}

impl WalkMode<'_> {
    fn check_inline(&mut self, inline: &Inline) -> bool {
        match self {
            Self::Test(f, _) => f(inline),
            Self::Attrs(langs, has_dir) => {
                if let Inline::Span(b) = inline {
                    record_attr(&b.0, langs, has_dir);
                }
                false
            }
        }
    }

    fn check_block(&mut self, block: &Block) -> bool {
        match self {
            Self::Test(_, f) => f(block),
            Self::Attrs(langs, has_dir) => {
                if let Block::Div(b) = block {
                    record_attr(&b.0, langs, has_dir);
                }
                false
            }
        }
    }
}

fn record_attr(attr: &Attr, langs: &mut Vec<String>, has_dir: &mut bool) {
    if let Some(lang) = attr.get("lang") {
        langs.push(lang.to_owned());
    }
    *has_dir |= attr.get("dir").is_some();
}

/// Returns `true` when an element of the inlines passes a test, down to
/// `depth` levels. The search looks into notes, citations and each block.
pub(crate) fn inlines_any(
    inlines: &[Inline],
    depth: usize,
    inline_test: fn(&Inline) -> bool,
    block_test: fn(&Block) -> bool,
) -> bool {
    search_inlines(
        inlines,
        depth,
        false,
        &mut WalkMode::Test(inline_test, block_test),
    )
}

/// Returns `true` when an element of the blocks passes a test, down to
/// `depth` levels.
pub(crate) fn blocks_any(
    blocks: &[Block],
    depth: usize,
    inline_test: fn(&Inline) -> bool,
    block_test: fn(&Block) -> bool,
) -> bool {
    search_blocks(
        blocks,
        depth,
        false,
        &mut WalkMode::Test(inline_test, block_test),
    )
}

/// Collects `lang` attributes and whether any `dir` attribute is present across
/// all divs and spans in document order. Returns `false` when `blocks` exceeds `depth`.
pub(crate) fn collect_attr_languages(
    blocks: &[Block],
    depth: usize,
    langs: &mut Vec<String>,
    has_dir: &mut bool,
) -> bool {
    !search_blocks(blocks, depth, true, &mut WalkMode::Attrs(langs, has_dir))
}

/// Returns `true` when the inlines have more than `depth` levels.
pub(crate) fn inlines_deeper(inlines: &[Inline], depth: usize) -> bool {
    search_inlines(
        inlines,
        depth,
        true,
        &mut WalkMode::Test(no_inline, no_block),
    )
}

/// Returns `true` when the blocks have more than `depth` levels.
pub(crate) fn blocks_deeper(blocks: &[Block], depth: usize) -> bool {
    search_blocks(
        blocks,
        depth,
        true,
        &mut WalkMode::Test(no_inline, no_block),
    )
}

/// Searches inlines. Gives `below` for an element below the last level.
#[inline(never)]
fn search_inlines(inlines: &[Inline], depth: usize, below: bool, mode: &mut WalkMode<'_>) -> bool {
    let Some(depth) = depth.checked_sub(1) else {
        return below && !inlines.is_empty();
    };
    for inline in inlines {
        if mode.check_inline(inline) {
            return true;
        }
        let matched = match inline {
            Inline::Emph(items)
            | Inline::Underline(items)
            | Inline::Strong(items)
            | Inline::Strikeout(items)
            | Inline::Superscript(items)
            | Inline::Subscript(items)
            | Inline::SmallCaps(items)
            | Inline::Quoted(_, items) => search_inlines(items, depth, below, mode),
            Inline::Link(b) | Inline::Image(b) => search_inlines(&b.1, depth, below, mode),
            Inline::Span(b) => search_inlines(&b.1, depth, below, mode),
            Inline::Cite(b) => {
                let (citations, items) = &**b;
                citations.iter().any(|c| {
                    search_inlines(&c.prefix, depth, below, mode)
                        || search_inlines(&c.suffix, depth, below, mode)
                }) || search_inlines(items, depth, below, mode)
            }
            Inline::Note(blocks) => search_blocks(blocks, depth, below, mode),
            _ => false,
        };
        if matched {
            return true;
        }
    }
    false
}

/// Searches blocks. Gives `below` for an element below the last level.
#[inline(never)]
fn search_blocks(blocks: &[Block], depth: usize, below: bool, mode: &mut WalkMode<'_>) -> bool {
    let Some(depth) = depth.checked_sub(1) else {
        return below && !blocks.is_empty();
    };
    fn check_caption(
        caption: &Caption,
        depth: usize,
        below: bool,
        mode: &mut WalkMode<'_>,
    ) -> bool {
        caption
            .short
            .as_deref()
            .is_some_and(|s| search_inlines(s, depth, below, mode))
            || search_blocks(&caption.long, depth, below, mode)
    }
    fn check_rows(rows: &[Row], depth: usize, below: bool, mode: &mut WalkMode<'_>) -> bool {
        rows.iter()
            .flat_map(|row| &row.cells)
            .any(|cell| search_blocks(&cell.content, depth, below, mode))
    }
    for block in blocks {
        if mode.check_block(block) {
            return true;
        }
        let matched = match block {
            Block::Plain(items) | Block::Para(items) => search_inlines(items, depth, below, mode),
            Block::Header(b) => search_inlines(&b.2, depth, below, mode),
            Block::LineBlock(lines) => lines
                .iter()
                .any(|line| search_inlines(line, depth, below, mode)),
            Block::BlockQuote(items) => search_blocks(items, depth, below, mode),
            Block::Div(b) => search_blocks(&b.1, depth, below, mode),
            Block::BulletList(items) => items
                .iter()
                .any(|item| search_blocks(item, depth, below, mode)),
            Block::OrderedList(b) => {
                b.1.iter()
                    .any(|item| search_blocks(item, depth, below, mode))
            }
            Block::DefinitionList(items) => items.iter().any(|(term, definitions)| {
                search_inlines(term, depth, below, mode)
                    || definitions
                        .iter()
                        .any(|d| search_blocks(d, depth, below, mode))
            }),
            Block::Figure(b) => {
                check_caption(&b.1, depth, below, mode) || search_blocks(&b.2, depth, below, mode)
            }
            Block::Table(table) => {
                check_caption(&table.caption, depth, below, mode)
                    || check_rows(&table.head.rows, depth, below, mode)
                    || table.bodies.iter().any(|body| {
                        check_rows(&body.head, depth, below, mode)
                            || check_rows(&body.body, depth, below, mode)
                    })
                    || check_rows(&table.foot.rows, depth, below, mode)
            }
            Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => false,
        };
        if matched {
            return true;
        }
    }
    false
}

/// Decodes `%XX` escapes in a URI. Invalid escapes stay as they are.
pub fn unescape_uri(text: &str) -> String {
    weavon_core::shared::percent_decode(text)
}

/// Formats a number with at most five decimals and no trailing zeros, as
/// Pandoc's `showFl` does.
pub fn show_fl(value: f64) -> String {
    let text = format!("{value:.5}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        return "0".to_owned();
    }
    text.to_owned()
}

/// An image dimension from a `width` or `height` attribute.
#[derive(Debug, Clone, PartialEq)]
pub enum Dimension {
    /// Pixels: a number with no unit or with `px`.
    Pixel(f64),
    /// A percentage of the line width or the text height.
    Percent(f64),
    /// A number with a unit that the output keeps, for example `cm`.
    Unit(f64, &'static str),
}

/// The direction of a dimension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// The `width` attribute.
    Width,
    /// The `height` attribute.
    Height,
}

/// Reads the dimension of an image in one direction.
pub fn dimension(direction: Direction, attr: &Attr) -> Option<Dimension> {
    let key = match direction {
        Direction::Width => "width",
        Direction::Height => "height",
    };
    parse_dimension(attr.get(key)?)
}

/// Parses a dimension such as `50%`, `3cm` or `300`.
///
/// The grammar is the one of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->: digits, an optional fraction (`.`
/// and digits), optional spaces and a unit. Pixels keep the integer part only.
pub fn parse_dimension(text: &str) -> Option<Dimension> {
    let integer_end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    if integer_end == 0 {
        return None;
    }
    let (integer, rest) = text.split_at(integer_end);
    let (fraction, rest) = match rest.strip_prefix('.') {
        Some(after) => {
            let end = after
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(after.len());
            if end == 0 {
                return None;
            }
            after.split_at(end)
        }
        None => ("", rest),
    };
    let value: f64 = if fraction.is_empty() {
        integer.parse().ok()?
    } else {
        weavon_ast::join_text!(integer, ".", fraction)
            .parse()
            .ok()?
    };
    weavon_ast::match_name! { rest.trim_start_matches(' '),
        "" | "px" => Some(Dimension::Pixel(integer.parse().ok()?)),
        "%" => Some(Dimension::Percent(value)),
        "cm" => Some(Dimension::Unit(value, "cm")),
        "mm" => Some(Dimension::Unit(value, "mm")),
        "in" | "inch" => Some(Dimension::Unit(value, "in")),
        "em" => Some(Dimension::Unit(value, "em")),
        "pt" => Some(Dimension::Unit(value, "pt")),
        "pc" => Some(Dimension::Unit(value, "pc")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescape_decodes_valid_escapes_only() {
        assert_eq!(unescape_uri("a%20b%zz%4"), "a b%zz%4");
        assert_eq!(unescape_uri("%C3%A9"), "é");
    }

    #[test]
    fn show_fl_drops_trailing_zeros() {
        assert_eq!(show_fl(3.125), "3.125");
        assert_eq!(show_fl(0.5), "0.5");
        assert_eq!(show_fl(3.0), "3");
        assert_eq!(show_fl(1.0 / 3.0), "0.33333");
    }

    #[test]
    fn dimensions_parse_units() {
        assert_eq!(parse_dimension("50%"), Some(Dimension::Percent(50.0)));
        assert_eq!(parse_dimension("300"), Some(Dimension::Pixel(300.0)));
        assert_eq!(parse_dimension("2inch"), Some(Dimension::Unit(2.0, "in")));
        assert_eq!(parse_dimension("2furlong"), None);
        assert_eq!(parse_dimension("cm"), None);
        // Oracle: these widths give no size.
        for bad in [".5in", "5.in", " 3cm", "3\tcm", "5PX", "+5"] {
            assert_eq!(parse_dimension(bad), None, "{bad}");
        }
        assert_eq!(parse_dimension("100.7px"), Some(Dimension::Pixel(100.0)));
        assert_eq!(parse_dimension("5 cm"), Some(Dimension::Unit(5.0, "cm")));
    }
}
