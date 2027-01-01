//! Reads a sequence of HTML tokens and native nodes as a tree of parts.
//!
//! The parse reads each token once. An element that closes at the end of
//! its sequence or before the close tag of an outer element closes there
//! when HTML lets its close tag out, for example `<td>` or `<p>`. Another
//! element that does not close goes back: its open tag stays raw and its
//! children go to its parent, so a malformed element cannot take the
//! siblings after it.

use weavon_tagsoup::TokenKind;

use super::{Element, Sequence, TagClass, classify, tag_name};
use crate::{PdfResult, cold_tables, pdf_err};

/// A token of a raw node of a sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Tok {
    pub(super) item: u32,
    pub(super) index: u32,
}

pub(super) enum Part {
    Elem(Box<Elem>),
    Text(Tok),
    /// A style tag that the layout reads from a raw inline.
    Style(Tok),
    /// A tag that stays raw: an unsupported or a stray tag.
    Pass(Tok),
    /// A native node of the sequence, by its index.
    Native(u32),
}

pub(super) struct Elem {
    pub(super) element: Element,
    pub(super) open: Tok,
    pub(super) close: Option<Tok>,
    pub(super) parts: Vec<Part>,
}

struct Frame {
    element: Element,
    open: Tok,
    parts: Vec<Part>,
}

struct Parser<'s> {
    sequence: &'s mut Sequence,
    root: Vec<Part>,
    stack: Vec<Frame>,
    room: usize,
}

/// Reads `sequence` as a tree. `room` is the deepest element nesting that
/// the depth limit leaves.
#[inline(never)]
pub(super) fn parse(sequence: &mut Sequence, room: usize) -> PdfResult<Vec<Part>> {
    let mut parser = Parser {
        sequence,
        root: Vec::new(),
        stack: Vec::new(),
        room,
    };
    for item in 0..parser.sequence.sources.len() {
        let item = u32::try_from(item).unwrap_or(u32::MAX);
        let count = parser
            .sequence
            .raws
            .get(item as usize)
            .and_then(Option::as_ref)
            .map(|raw| raw.tokens.len());
        match count {
            None => parser.push(Part::Native(item)),
            Some(count) => parser.tokens(item, count)?,
        }
    }
    while let Some(frame) = parser.stack.pop() {
        parser.end(frame, None);
    }
    Ok(parser.root)
}

impl Parser<'_> {
    #[inline(never)]
    fn tokens(&mut self, item: u32, count: usize) -> PdfResult<()> {
        let mut inert: Option<String> = None;
        for index in 0..count {
            let tok = Tok {
                item,
                index: u32::try_from(index).unwrap_or(u32::MAX),
            };
            let Some(token) = self.sequence.token(tok) else {
                continue;
            };
            let name = tag_name(token);
            let is_open = matches!(token.kind, TokenKind::Open(..));
            let is_text = matches!(token.kind, TokenKind::Text(_));
            let is_blank = super::is_blank_token(token);
            if let Some(skipped) = &inert {
                if !is_open && name.as_deref() == Some(skipped.as_str()) {
                    inert = None;
                }
                continue;
            }
            match (name, is_open) {
                (Some(name), true) => {
                    if let Some(skip) = self.open(&name, tok)? {
                        inert = Some(skip);
                    }
                }
                (Some(name), false) => self.close(&name, tok),
                (None, _) if is_text => {
                    if !is_blank {
                        self.use_token(tok);
                    }
                    self.push(Part::Text(tok));
                }
                (None, _) => {}
            }
        }
        Ok(())
    }

    /// Reads an open tag. Returns the name of an element whose content the
    /// parse skips.
    #[inline(never)]
    fn open(&mut self, name: &str, tok: Tok) -> PdfResult<Option<String>> {
        let element = match classify(name) {
            TagClass::Element(element) => element,
            TagClass::Style => {
                self.use_token(tok);
                self.push(Part::Style(tok));
                return Ok(None);
            }
            TagClass::Sheet => return Ok(Some(name.to_owned())),
            TagClass::Inert => {
                self.push(Part::Pass(tok));
                return Ok(Some(name.to_owned()));
            }
            TagClass::Other => {
                self.push(Part::Pass(tok));
                return Ok(None);
            }
        };
        if element == Element::A && self.stack.iter().any(|f| f.element == Element::A) {
            self.push(Part::Pass(tok));
            return Ok(None);
        }
        self.close_implied_by(element);
        self.use_token(tok);
        if element.is_void() {
            self.push(Part::Elem(Box::new(Elem {
                element,
                open: tok,
                close: None,
                parts: Vec::new(),
            })));
            return Ok(None);
        }
        if self.stack.len() >= self.room {
            return Err(pdf_err(cold_tables::text(cold_tables::HTML_NESTING)));
        }
        self.stack.push(Frame {
            element,
            open: tok,
            parts: Vec::new(),
        });
        Ok(None)
    }

    /// Closes the open elements that a new `element` ends, as HTML does
    /// for a missing close tag.
    fn close_implied_by(&mut self, element: Element) {
        use Element as E;
        let ends: &[Element] = match element {
            E::Td | E::Th => &[E::Td, E::Th],
            E::Tr => &[E::Td, E::Th, E::Tr],
            E::THead | E::TBody | E::TFoot => &[E::Td, E::Th, E::Tr, E::THead, E::TBody, E::TFoot],
            E::Div | E::P | E::Figure | E::FigCaption | E::Table => &[E::P],
            _ => &[],
        };
        while let Some(top) = self.stack.last()
            && ends.contains(&top.element)
        {
            if let Some(frame) = self.stack.pop() {
                self.end(frame, None);
            }
        }
    }

    #[inline(never)]
    fn close(&mut self, name: &str, tok: Tok) {
        let element = match classify(name) {
            TagClass::Element(element) if element.is_void() => return,
            TagClass::Element(element) => element,
            TagClass::Style => {
                self.use_token(tok);
                self.push(Part::Style(tok));
                return;
            }
            TagClass::Sheet => return,
            TagClass::Inert | TagClass::Other => {
                self.push(Part::Pass(tok));
                return;
            }
        };
        let Some(at) = self.stack.iter().rposition(|f| f.element == element) else {
            self.push(Part::Pass(tok));
            return;
        };
        while self.stack.len() > at + 1 {
            if let Some(frame) = self.stack.pop() {
                self.end(frame, None);
            }
        }
        if let Some(frame) = self.stack.pop() {
            self.use_token(tok);
            self.end(frame, Some(tok));
        }
    }

    /// Ends a frame: with its close tag, by an implied close, or by going
    /// back to raw HTML.
    fn end(&mut self, frame: Frame, close: Option<Tok>) {
        if close.is_some() || frame.element.closes_implicitly() {
            self.push(Part::Elem(Box::new(Elem {
                element: frame.element,
                open: frame.open,
                close,
                parts: frame.parts,
            })));
            return;
        }
        if let Some(raw) = self
            .sequence
            .raws
            .get_mut(frame.open.item as usize)
            .and_then(Option::as_mut)
        {
            raw.used = raw.used.saturating_sub(1);
        }
        self.push(Part::Pass(frame.open));
        for part in frame.parts {
            self.push(part);
        }
    }

    fn push(&mut self, part: Part) {
        match self.stack.last_mut() {
            Some(frame) => frame.parts.push(part),
            None => self.root.push(part),
        }
    }

    fn use_token(&mut self, tok: Tok) {
        if let Some(raw) = self
            .sequence
            .raws
            .get_mut(tok.item as usize)
            .and_then(Option::as_mut)
        {
            raw.used = raw.used.saturating_add(1);
        }
    }
}
