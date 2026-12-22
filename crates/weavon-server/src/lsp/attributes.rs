//! The attribute lists of a Markdown, CommonMark or Djot text.

use std::collections::BTreeMap;
use std::ops::Range;
use weavon::FormatId;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::ucd::is_mark;

/// The rules of a reader for `{#id .class key=value}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Syntax {
    /// The last identifier applies.
    Markdown,
    /// The first identifier applies.
    Commonmark,
    /// The last identifier applies.
    Djot,
}

/// One attribute list. In CommonMark and Djot, lists with no text between
/// them are one list.
pub(super) struct AttributeList {
    /// The byte range with the braces.
    pub(super) full: Range<usize>,
    /// The byte range of the identifier that applies. The range of an empty
    /// value, for example `id=""`, is empty.
    pub(super) id: Option<Range<usize>>,
}

/// Returns the attribute lists of a text in text order. No list has a blank
/// line or a part of `opaque`, which has sorted byte ranges.
pub(super) fn attribute_lists(
    text: &str,
    format: Option<FormatId>,
    opaque: &[Range<usize>],
) -> Vec<AttributeList> {
    let mut reader = Reader {
        text,
        syntax: match format {
            Some(FormatId::CommonmarkX) => Syntax::Commonmark,
            Some(FormatId::Djot) => Syntax::Djot,
            _ => Syntax::Markdown,
        },
        endings: BTreeMap::new(),
        word: 0..0,
        lists: Vec::new(),
    };
    let mut at = 0;
    for range in opaque {
        reader.blocks(at, range.start);
        at = at.max(range.end);
    }
    reader.blocks(at, text.len());
    reader.lists
}

/// The last part of an attribute list, from one of its attributes.
#[derive(Clone)]
struct Ending {
    /// The byte offset after the closing brace.
    end: usize,
    /// `true` when the line has no more text after the list.
    ends_line: bool,
    id: Option<Range<usize>>,
}

struct Reader<'t> {
    text: &'t str,
    syntax: Syntax,
    /// The ending for the offset of each attribute and brace that `list` read.
    endings: BTreeMap<usize, Option<Ending>>,
    /// The byte range of the last value without quotation marks.
    word: Range<usize>,
    lists: Vec<AttributeList>,
}

impl Reader<'_> {
    /// Reads the lists between two offsets.
    fn blocks(&mut self, mut at: usize, end: usize) {
        let mut line_end = at;
        while line_end < end {
            let line = self.text.at(line_end..end);
            let line = line.split_inclusive('\n').next().unwrap_or_default();
            line_end += line.len();
            if line_end < end && !line.trim_start_matches(is_margin).is_empty() {
                continue;
            }
            while let Some(open) = self.text.at(at..line_end).find('{') {
                let open = at + open;
                at = open + 1;
                let before = self.text.at(..open);
                let escapes = before.len() - before.trim_end_matches('\\').len();
                if escapes % 2 == 0
                    && let Some(list) = self.list(open, line_end)
                {
                    at = list.full.end;
                    self.push(list);
                }
            }
            at = line_end;
        }
    }

    fn push(&mut self, list: AttributeList) {
        if self.syntax != Syntax::Markdown
            && let Some(last) = self.lists.last_mut()
            && last.full.end == list.full.start
        {
            last.full.end = list.full.end;
            last.id = match self.syntax {
                Syntax::Commonmark => last.id.take().or(list.id),
                _ => list.id.or(last.id.take()),
            };
        } else {
            self.lists.push(list);
        }
    }

    /// Reads the list that starts at `open` and ends before `limit`.
    fn list(&mut self, open: usize, limit: usize) -> Option<AttributeList> {
        let mut items = Vec::new();
        let ending = self.ending(open + 1, limit, &mut items);
        let known = items.into_iter().map(|item| (item, ending.clone()));
        self.endings.extend(known);
        let Ending { end, ends_line, id } = ending?;
        let before = self.text.at(..open);
        let after_inline = before.ends_with([']', ')', '>']);
        let after_block = before.trim_end_matches([' ', '\t']);
        let after_block = after_block.ends_with(['`', '~', ':', '$']);
        let full = open..end;
        (self.syntax != Syntax::Markdown || ends_line || after_inline || after_block)
            .then_some(AttributeList { full, id })
    }

    /// Reads the attributes from `start` to the closing brace, and adds the
    /// offset of each new one and of the brace to `items`.
    fn ending(&mut self, start: usize, limit: usize, items: &mut Vec<usize>) -> Option<Ending> {
        let (mut at, mut id) = (start, None);
        loop {
            let rest = self.text.at(at..limit);
            let mut item = rest.trim_start();
            let space = rest.at(..rest.len() - item.len());
            if space.contains('\n') {
                item = item.trim_start_matches(is_margin);
            }
            let from = limit - item.len();
            let closed = item.starts_with('}');
            let bare = if closed {
                at == start
            } else {
                space.is_empty() && at > start
            };
            if bare && self.syntax == Syntax::Commonmark {
                return None;
            }
            if let Some(known) = self.endings.get(&from) {
                let known = known.clone()?;
                let id = known.id.filter(|id| id.start > from).or(id);
                return Some(Ending { id, ..known });
            }
            items.push(from);
            if closed {
                let end = from + 1;
                let after = self.text.at(end..).trim_start_matches([' ', '\t']);
                let ends_line = after.is_empty() || after.starts_with(['\n', '\r']);
                return Some(Ending { end, ends_line, id });
            }
            let (end, new_id) = self.attribute(from, limit)?;
            if self.syntax != Syntax::Commonmark || id.is_none() {
                id = new_id.or(id);
            }
            at = end;
        }
    }

    /// Returns the end of the attribute at `from`, and the byte range of its
    /// identifier.
    fn attribute(&mut self, from: usize, limit: usize) -> Option<(usize, Option<Range<usize>>)> {
        let text = self.text.at(from..limit);
        let first = text.chars().next()?;
        let tail = text.at(first.len_utf8()..);
        match first {
            '%' if self.syntax == Syntax::Djot => {
                let end = tail.find(['%', '}'])?;
                let mark = usize::from(tail.at(end..).starts_with('%'));
                return Some((from + 1 + end + mark, None));
            }
            '#' | '.' => {
                let len = self.name_len(tail, first == '#');
                let end = from + 1 + len;
                return (len > 0).then_some((end, (first == '#').then_some(from + 1..end)));
            }
            '-' if self.syntax == Syntax::Markdown
                && tail.starts_with(|c: char| c == '}' || c.is_whitespace()) =>
            {
                return Some((from + 1, None));
            }
            _ => {}
        }
        let key = text.at(..self.key_len(text)?);
        let start = from + key.len() + 1;
        let value = text.at(key.len()..).strip_prefix('=')?;
        let quote = value.chars().next().filter(|&c| self.is_quote(c));
        let (value, end) = if let Some(quote) = quote {
            let len = self.quoted_len(value.at(1..), quote)?;
            (start + 1..start + 1 + len, start + 1 + len + 1)
        } else {
            if !self.word.contains(&start) {
                self.word = start..start + self.word_len(value);
            }
            let end = self.word.end;
            if end == start && self.syntax != Syntax::Markdown {
                return None;
            }
            (start..end, end)
        };
        Some((end, (key == "id").then_some(value)))
    }

    /// Returns the length of the name after `#` or `.`.
    fn name_len(&self, text: &str, id: bool) -> usize {
        let ends = |c: char| match self.syntax {
            Syntax::Markdown => !(is_name(c) || c == '.' || !c.is_ascii()),
            Syntax::Commonmark => {
                let other = matches!(c, '-' | '_') || id && matches!(c, ':' | '.');
                !(c.is_alphanumeric() || is_mark(c) || other)
            }
            Syntax::Djot => c.is_whitespace() || matches!(c, '}' | '{' | '=' | '"'),
        };
        text.find(ends).unwrap_or(text.len())
    }

    fn key_len(&self, text: &str) -> Option<usize> {
        let ends = |c: char| match self.syntax {
            Syntax::Markdown => !(is_name(c) || c == '.' || !c.is_ascii()),
            Syntax::Commonmark => !(c.is_ascii() && (is_name(c) || c == '.')),
            Syntax::Djot => !is_name(c),
        };
        let first = |c: char| c.is_ascii_alphabetic() || c == '_' || c == ':';
        let len = text.find(ends)?;
        (len > 0 && (self.syntax != Syntax::Commonmark || text.starts_with(first))).then_some(len)
    }

    fn is_quote(&self, c: char) -> bool {
        c == '"' || c == '\'' && self.syntax == Syntax::Markdown
    }

    /// Returns the length of a value before its closing quotation mark.
    fn quoted_len(&self, text: &str, quote: char) -> Option<usize> {
        let mut escaped = false;
        text.find(|c| {
            let end = c == quote && !escaped;
            escaped = c == '\\' && !escaped && self.syntax != Syntax::Commonmark;
            end
        })
    }

    /// Returns the length of a value without quotation marks.
    fn word_len(&self, text: &str) -> usize {
        let mut escaped = false;
        let ends = |c: char| match self.syntax {
            Syntax::Markdown => {
                let end = c.is_whitespace() || c == '}' && !escaped;
                escaped = c == '\\' && !escaped;
                end
            }
            Syntax::Commonmark => {
                c.is_ascii_whitespace() || matches!(c, '<' | '>' | '=' | '`' | '\'' | '"' | '}')
            }
            Syntax::Djot => !(c.is_ascii() && is_name(c)),
        };
        text.find(ends).unwrap_or(text.len())
    }
}

/// Tells if a character can come before the text of a line in a block quote.
fn is_margin(c: char) -> bool {
    c == '>' || c.is_whitespace()
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | ':')
}
