use crate::CrateResult as Result;
use weavon_ast::{Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle};
use weavon_core::Extension;

use super::Parser;
use super::blocks::Boundaries;

#[derive(Clone, Copy)]
pub(super) struct Marker<'a> {
    indent: usize,
    ordering: Option<(ListNumberStyle, ListNumberDelim)>,
    text: &'a str,
}

pub(super) fn marker(line: &str, fancy: bool) -> Option<Marker<'_>> {
    let text = line.trim_start_matches([' ', '\t']);
    let indent = line.len() - text.len();
    let bytes = text.as_bytes();
    let bullet = *bytes.first()?;
    let (ordering, end) = if matches!(bullet, b'-' | b'+') || (bullet == b'*' && indent > 0) {
        (None, 1)
    } else {
        let (style, end) = if bullet.is_ascii_digit() {
            (
                if fancy {
                    ListNumberStyle::Decimal
                } else {
                    ListNumberStyle::DefaultStyle
                },
                bytes.iter().take_while(|b| b.is_ascii_digit()).count(),
            )
        } else if fancy && bullet.is_ascii_alphabetic() {
            (
                if bullet.is_ascii_lowercase() {
                    ListNumberStyle::LowerAlpha
                } else {
                    ListNumberStyle::UpperAlpha
                },
                1,
            )
        } else {
            return None;
        };
        let delimiter = match (bytes.get(end), fancy) {
            (Some(b'.'), true) => ListNumberDelim::Period,
            (Some(b')'), true) => ListNumberDelim::OneParen,
            (Some(b'.' | b')'), false) => ListNumberDelim::DefaultDelim,
            _ => return None,
        };
        (Some((style, delimiter)), end + 1)
    };
    let tail = text.get(end..)?;
    if !tail.starts_with([' ', '\t']) && !tail.is_empty() {
        return None;
    }
    let text = tail.trim_start_matches([' ', '\t']);
    Some(Marker {
        indent,
        ordering,
        text,
    })
}

impl Marker<'_> {
    fn same_list(self, item: Self) -> bool {
        self.indent == item.indent && self.ordering.is_some() == item.ordering.is_some()
    }
}

impl Parser<'_> {
    /// Reads the list that starts at `lines[start]` and returns it with its
    /// number of lines. `boundaries` belong to `lines`.
    pub(super) fn list(
        &mut self,
        lines: &[&str],
        start: usize,
        boundaries: &Boundaries,
        first: Marker<'_>,
        depth: usize,
    ) -> Result<(Block, usize)> {
        self.check_depth(depth + 1)?;
        let offset = start;
        let lines = lines.get(start..).unwrap_or_default();
        let fancy = self.enabled(Extension::FancyLists);
        let tasks = self.enabled(Extension::TaskLists);
        let definitions = first.ordering.is_none() && definition(first.text).is_some();
        let mut position = 0;
        let mut items = Vec::new();
        let mut terms = Vec::new();
        let mut start = 1;
        let mut loose = false;
        while let Some(item) = lines.get(position).and_then(|line| marker(line, fancy)) {
            if !first.same_list(item) || (definitions && definition(item.text).is_none()) {
                break;
            }
            position += 1;
            let mut body = item.text;
            if item.ordering.is_some()
                && let Some((value, text)) = body
                    .strip_prefix("[@")
                    .and_then(|tail| tail.split_once(']'))
                && let Ok(number) = value.parse()
            {
                if items.is_empty() {
                    start = number;
                }
                body = text.trim_start();
            }
            if definitions && let Some((term, text)) = definition(body) {
                terms.push(self.inlines(term.trim(), depth + 1)?);
                body = text.trim_start();
            }
            let mut checkbox = None;
            if tasks
                && !definitions
                && let Some((mark, text)) = body.split_at_checked(3)
                && matches!(mark, "[ ]" | "[X]" | "[-]")
            {
                checkbox = Some(if mark == "[X]" { "☒" } else { "☐" });
                body = text.trim_start();
            }
            let mut child = vec![body];
            let mut blank = 0;
            while let Some(&line) = lines.get(position) {
                let bytes = line.as_bytes();
                let indent = bytes
                    .iter()
                    .position(|&b| b != b' ' && b != b'\t')
                    .unwrap_or(bytes.len());
                if indent == bytes.len()
                    || weavon_core::shared::str_from(line, indent)
                        .trim()
                        .is_empty()
                {
                    blank += 1;
                    position += 1;
                    if blank == 2 {
                        break;
                    }
                    continue;
                }
                if indent <= item.indent {
                    break;
                }
                if blank > 0 {
                    child.push("");
                    blank = 0;
                }
                child.push(weavon_core::shared::str_from(line, item.indent + 1));
                // A block belongs to the item when its first line does. Its other
                // lines keep their indentation.
                if let Some(end) = boundaries.block_end(offset + position) {
                    child.extend(&lines[position + 1..=end - offset]);
                    position = end - offset;
                }
                position += 1;
            }
            let outer = self.in_plain_item;
            self.in_plain_item |= !definitions;
            let mut tightness = ItemTightness::default();
            let blocks = self.item_blocks(&child, depth + 1, &mut tightness);
            self.in_plain_item = outer;
            let mut blocks = blocks?;
            if let Some(checkbox) = checkbox {
                if let Some(Block::Para(text) | Block::Plain(text)) = blocks.first_mut() {
                    text.splice(
                        0..0,
                        [
                            Inline::Str(weavon_core::shared::text_from(checkbox)),
                            Inline::Space,
                        ],
                    );
                } else {
                    blocks.insert(
                        0,
                        Block::Para(vec![Inline::Str(weavon_core::shared::text_from(checkbox))]),
                    );
                }
            }
            let next_item = lines
                .get(position)
                .and_then(|line| marker(line, fancy))
                .is_some_and(|next| {
                    first.same_list(next) && (!definitions || definition(next.text).is_some())
                });
            if definitions {
                let internal_blank = child.iter().skip(1).any(|line| line.is_empty());
                let keep_last = blank > 0 && (next_item || internal_blank);
                if !keep_last
                    && let Some(last @ Block::Para(_)) = blocks.last_mut()
                    && let Block::Para(text) = last
                {
                    *last = Block::Plain(std::mem::take(text));
                }
                if !keep_last && !internal_blank {
                    for block in &mut blocks {
                        if let Block::Para(text) = block {
                            *block = Block::Plain(std::mem::take(text));
                        }
                    }
                }
            } else {
                loose |= tightness.loosens_list(child.len(), blank == 1, blank < 2 && next_item);
            }
            items.push(blocks);
            if blank == 2 {
                break;
            }
        }
        if !loose && !definitions {
            for item in &mut items {
                for block in item {
                    if let Block::Para(text) = block {
                        *block = Block::Plain(std::mem::take(text));
                    }
                }
            }
        }
        Ok((
            if definitions {
                Block::DefinitionList(
                    terms
                        .into_iter()
                        .zip(items.into_iter().map(|item| vec![item]))
                        .collect(),
                )
            } else if let Some((style, delim)) = first.ordering {
                Block::ordered_list(
                    ListAttributes {
                        start,
                        style,
                        delim,
                    },
                    items,
                )
            } else {
                Block::BulletList(items)
            },
            position,
        ))
    }
}

impl Parser<'_> {
    /// Reads the blocks of a list item and records whether any paragraph at
    /// this level makes the list loose. The text on the line of the marker
    /// always starts a paragraph.
    fn item_blocks(
        &mut self,
        lines: &[&str],
        depth: usize,
        tightness: &mut ItemTightness,
    ) -> Result<Vec<Block>> {
        self.check_depth(depth)?;
        let boundaries = Boundaries::new(lines);
        let mut blocks = Vec::new();
        let mut end = 0;
        if lines.first().is_some_and(|line| !line.trim().is_empty()) {
            end = self.paragraph_end(lines, &boundaries, 0);
            let text = self.inlines(&lines.get(..end).unwrap_or_default().join("\n"), depth + 1)?;
            if !text.is_empty() {
                blocks.push(Block::Para(text));
                tightness.push_blocks(0, end, &blocks);
            }
        }
        if end < lines.len() {
            blocks.extend(self.item_blocks_from(lines, end, &boundaries, depth, tightness)?);
        }
        Ok(blocks)
    }
}

/// Tracks whether a paragraph at the current level of a list item makes its
/// list loose.
///
/// A paragraph loosens the list when another emitted block follows it after a
/// gap (blank line, comment, or silent block), when a non-list block follows it
/// directly, or when it is the item's last emitted block and either trailing
/// lines in the item or a single blank line separate it from a next item of the
/// same list.
#[derive(Default)]
pub(super) struct ItemTightness {
    loose: bool,
    trailing_para_end: Option<usize>,
}

impl ItemTightness {
    pub(super) fn push_blocks(&mut self, start: usize, end: usize, blocks: &[Block]) {
        let Some(first) = blocks.first() else {
            return;
        };
        if let Some(para_end) = self.trailing_para_end
            && (start > para_end || !is_list_block(first))
        {
            self.loose = true;
        }
        self.trailing_para_end = matches!(blocks.last(), Some(Block::Para(_))).then_some(end);
    }

    fn loosens_list(&self, line_count: usize, trailing_blank: bool, next_item: bool) -> bool {
        self.loose
            || self
                .trailing_para_end
                .is_some_and(|end| next_item && (end < line_count || trailing_blank))
    }
}

fn is_list_block(block: &Block) -> bool {
    matches!(
        block,
        Block::BulletList(_) | Block::OrderedList(_) | Block::DefinitionList(_)
    )
}

fn definition(text: &str) -> Option<(&str, &str)> {
    text.split_once(" :: ")
        .or_else(|| text.strip_suffix(" ::").map(|term| (term, "")))
}
