//! The quotes and the references of a document.

use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Block, Citation, Inline, Pandoc, QuoteType};
use weavon_core::shared::stringify;
use weavon_scene::tokens::node_tokens;
use weavon_scene::tree;

use super::{Place, Quote};

/// A quote with no reference counts from this number of words. A shorter one
/// is often a term and not a quote.
const LONG_QUOTE: usize = 5;
/// The most characters between a quote and its reference.
const NEAR: usize = 40;

/// The quotes and the references of a document, in order.
///
/// A quote is a text in double quotation marks or a block quote. The sources
/// of a text in quotation marks are the citations that follow it, or else the
/// last citation before it in the paragraph. The sources of a block quote are
/// the citations inside it, or else the last citation of the paragraph before
/// it. The page comes from the text after the citation key, for
/// example `p. 12`. A citation with no quote is a [`Quote`] with an empty
/// text. A text in quotation marks with no citation is in the result when it
/// has five or more words, and each source can have it.
pub fn quotes_of(doc: &Pandoc) -> Vec<Quote> {
    let mut out = Vec::new();
    let nodes = tree::nodes(doc);
    let mut skip = 0;
    let mut last: Vec<Citation> = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        if let tree::NodeRef::Block(Block::BlockQuote(_)) = node.node
            && index >= skip
        {
            skip = node.end as usize;
            let mut line = Line::default();
            for inner in nodes.at(index + 1..skip) {
                line.text.push('\n');
                match inner.inlines() {
                    Some(inlines) => line.inlines(inlines),
                    None if inner.is_leaf() => {
                        let tokens = node_tokens(inner).unwrap_or_default();
                        line.text.push_str(tokens.text());
                    }
                    None => {}
                }
            }
            let mut cited: Vec<Citation> = Vec::new();
            for cite in line.cites {
                cited.extend(cite.citations);
            }
            if cited.is_empty() {
                cited.clone_from(&last);
            }
            out.push(quote(line.text.trim().to_owned(), &cited));
            continue;
        }
        if index < skip {
            continue;
        }
        let Some(inlines) = node.inlines() else {
            continue;
        };
        let mut line = Line::default();
        line.inlines(inlines);
        last = line
            .cites
            .last()
            .map_or_else(Vec::new, |cite| cite.citations.clone());
        line.quotes(&mut out);
    }
    out
}

struct Cite {
    at: usize,
    citations: Vec<Citation>,
}

/// The text of a leaf, with the places of its citations.
#[derive(Default)]
struct Line {
    text: String,
    cites: Vec<Cite>,
}

impl Line {
    fn inlines(&mut self, inlines: &[Inline]) {
        for inline in inlines {
            match inline {
                Inline::Quoted(QuoteType::DoubleQuote, x) => {
                    self.text.push('\u{201C}');
                    self.inlines(x);
                    self.text.push('\u{201D}');
                }
                Inline::Cite(b) => self.cites.push(Cite {
                    at: self.text.len(),
                    citations: b.0.clone(),
                }),
                Inline::Emph(x)
                | Inline::Underline(x)
                | Inline::Strong(x)
                | Inline::Strikeout(x)
                | Inline::Superscript(x)
                | Inline::Subscript(x)
                | Inline::SmallCaps(x)
                | Inline::Quoted(_, x) => self.inlines(x),
                Inline::Link(b) => self.inlines(&b.1),
                Inline::Span(b) => self.inlines(&b.1),
                Inline::Note(_) => {}
                other => self.text.push_str(&stringify(std::slice::from_ref(other))),
            }
        }
    }

    fn quotes(&self, out: &mut Vec<Quote>) {
        let mut used = vec![false; self.cites.len()];
        let spans = quote_spans(&self.text);
        for (number, &(start, end)) in spans.iter().enumerate() {
            let text = self.text.at(start..end);
            let limit = spans.get(number + 1).map_or(self.text.len(), |next| next.0);
            let near = |cite: &Cite| {
                cite.at >= end
                    && cite.at <= limit
                    && self.text.at(end..cite.at).chars().count() <= NEAR
            };
            let after = self.cites.iter().position(near);
            let before = || self.cites.iter().rposition(|cite| cite.at <= start);
            let mut cited = Vec::new();
            if let Some(found) = after.or_else(before) {
                // `[@a] [@b]` after a quote names two sources.
                let place = self.cites.at(found).at;
                for (cite, used) in self.cites.iter().zip(&mut used).skip(found) {
                    let between = self.text.at(place..cite.at.max(place));
                    if !between.trim().is_empty() {
                        break;
                    }
                    *used = true;
                    cited.extend(cite.citations.iter().cloned());
                }
            }
            if !cited.is_empty() || text.split_whitespace().count() >= LONG_QUOTE {
                out.push(quote(text.to_owned(), &cited));
            }
        }
        for (cite, _) in self.cites.iter().zip(&used).filter(|(_, used)| !**used) {
            for citation in &cite.citations {
                let citations = std::slice::from_ref(citation);
                out.push(quote(String::new(), citations));
            }
        }
    }
}

/// The text inside each pair of double quotation marks.
fn quote_spans(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut open: Option<(usize, char)> = None;
    for (at, c) in text.char_indices() {
        let next = at + c.len_utf8();
        match (open, c) {
            (None, '\u{201C}') => open = Some((next, '\u{201D}')),
            (None, '\u{201E}') => open = Some((next, '\u{201C}')),
            (None, '\u{AB}') => open = Some((next, '\u{BB}')),
            (None, '"') => open = Some((next, '"')),
            (Some((start, close)), c) if c == close => {
                out.push((start, at));
                open = None;
            }
            _ => {}
        }
    }
    out
}

fn quote(text: String, citations: &[Citation]) -> Quote {
    let place = citations
        .iter()
        .find_map(|citation| parse_place(&stringify(&citation.suffix)));
    Quote {
        text,
        sources: citations.iter().map(|c| c.id.to_string()).collect(),
        place: place.unwrap_or_default(),
    }
}

pub(super) fn parse_place(text: &str) -> Option<Place> {
    let text = text.trim_start_matches([',', ' ', '\u{A0}', '#', '(', '[']);
    if let Some(locator) = parse_locator(text) {
        return Some(locator);
    }
    let lower = text.to_lowercase();
    let names = ["pages", "page", "pp.", "pp", "p.", "p", "seite", "s."];
    let rest = names.iter().find_map(|name| lower.strip_prefix(name))?;
    let rest = rest.trim_start_matches(['\u{A0}', ' ']);
    let (first, rest) = number(rest)?;
    let after = rest.trim_start_matches(['-', '\u{2013}', ' ']);
    let last = match number(after) {
        Some((last, _)) if after.len() < rest.len() && last >= first => last,
        _ => first,
    };
    Some(Place {
        pages: Some(first..=last),
        ..Place::default()
    })
}

/// `p4`, `b7` or `p4/b7`.
fn parse_locator(text: &str) -> Option<Place> {
    let mut place = Place::default();
    let end = text.find([' ', ',', ')', ']']).unwrap_or(text.len());
    for part in text.at(..end).split('/') {
        let kind = part.chars().next()?;
        let (value, rest) = number(part.get(1..)?)?;
        match kind {
            'p' if rest.is_empty() => place.pages = Some(value..=value),
            'b' if rest.is_empty() => place.block = Some(value),
            _ => return None,
        }
    }
    Some(place)
}

fn number(text: &str) -> Option<(u32, &str)> {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let value = text.at(..end).parse().ok().filter(|&value| value > 0)?;
    Some((value, text.at(end..)))
}
