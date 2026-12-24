//! Shared inline nodes and citations of the document tree.

use super::*;

/// Shared inline element payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SInlineKind {
    Str(Text),
    Emph(Vec<SInline>),
    Underline(Vec<SInline>),
    Strong(Vec<SInline>),
    Strikeout(Vec<SInline>),
    Superscript(Vec<SInline>),
    Subscript(Vec<SInline>),
    SmallCaps(Vec<SInline>),
    Quoted(QuoteType, Vec<SInline>),
    Cite(Vec<SCitation>, Vec<SInline>),
    Code(Attr, Text),
    Space,
    SoftBreak,
    LineBreak,
    Math(MathType, Text),
    RawInline(Format, Text),
    Link(Attr, Vec<SInline>, Target),
    Image(Attr, Vec<SInline>, Target),
    Note(Vec<SBlock>),
    Span(Attr, Vec<SInline>),
}

/// Reference-counted copy-on-write `Inline`.
pub(crate) type SInline = Shared<SInlineKind>;

impl Measure for SInlineKind {
    fn measure(&self) -> (Stats, usize) {
        let base_heap = RC_OVERHEAD.saturating_add(size_of::<SharedInner<Self>>());
        match self {
            SInlineKind::Str(text) | SInlineKind::Math(_, text) => (
                Stats {
                    child_height: 0,
                    expanded_nodes: 2,
                    expanded_bytes: text.len(),
                },
                base_heap.saturating_add(text_heap_bytes(text)),
            ),
            SInlineKind::Code(attr, text) => {
                let (an, ab) = attr_counts(attr);
                (
                    Stats {
                        child_height: 0,
                        expanded_nodes: 2usize.saturating_add(an),
                        expanded_bytes: ab.saturating_add(text.len()),
                    },
                    base_heap
                        .saturating_add(attr_heap_bytes(attr))
                        .saturating_add(text_heap_bytes(text)),
                )
            }
            SInlineKind::RawInline(fmt, text) => (
                Stats {
                    child_height: 0,
                    expanded_nodes: 3,
                    expanded_bytes: fmt.0.len().saturating_add(text.len()),
                },
                base_heap
                    .saturating_add(text_heap_bytes(&fmt.0))
                    .saturating_add(text_heap_bytes(text)),
            ),
            SInlineKind::Space | SInlineKind::SoftBreak | SInlineKind::LineBreak => (
                Stats {
                    child_height: 0,
                    expanded_nodes: 1,
                    expanded_bytes: 0,
                },
                base_heap,
            ),
            SInlineKind::Emph(items)
            | SInlineKind::Underline(items)
            | SInlineKind::Strong(items)
            | SInlineKind::Strikeout(items)
            | SInlineKind::Superscript(items)
            | SInlineKind::Subscript(items)
            | SInlineKind::SmallCaps(items)
            | SInlineKind::Quoted(_, items) => {
                let ls = inlines_stats(items);
                (
                    Stats {
                        child_height: ls.list_height,
                        expanded_nodes: 1usize.saturating_add(ls.expanded_nodes),
                        expanded_bytes: ls.expanded_bytes,
                    },
                    base_heap.saturating_add(items.capacity().saturating_mul(size_of::<SInline>())),
                )
            }
            SInlineKind::Link(attr, items, target) | SInlineKind::Image(attr, items, target) => {
                let (an, ab) = attr_counts(attr);
                let ls = inlines_stats(items);
                let tb = target.url.len().saturating_add(target.title.len());
                (
                    Stats {
                        child_height: ls.list_height,
                        expanded_nodes: 3usize.saturating_add(an).saturating_add(ls.expanded_nodes),
                        expanded_bytes: ab.saturating_add(tb).saturating_add(ls.expanded_bytes),
                    },
                    base_heap
                        .saturating_add(attr_heap_bytes(attr))
                        .saturating_add(tb)
                        .saturating_add(items.capacity().saturating_mul(size_of::<SInline>())),
                )
            }
            SInlineKind::Span(attr, items) => {
                let (an, ab) = attr_counts(attr);
                let ls = inlines_stats(items);
                (
                    Stats {
                        child_height: ls.list_height,
                        expanded_nodes: 1usize.saturating_add(an).saturating_add(ls.expanded_nodes),
                        expanded_bytes: ab.saturating_add(ls.expanded_bytes),
                    },
                    base_heap
                        .saturating_add(attr_heap_bytes(attr))
                        .saturating_add(items.capacity().saturating_mul(size_of::<SInline>())),
                )
            }
            SInlineKind::Cite(citations, items) => {
                let mut height = 0u32;
                let mut nodes = 1usize;
                let mut bytes = 0usize;
                for cit in citations {
                    let s = cit.stats();
                    height = height.max(s.child_height);
                    nodes = nodes.saturating_add(s.expanded_nodes);
                    bytes = bytes.saturating_add(s.expanded_bytes);
                }
                let ls = inlines_stats(items);
                (
                    Stats {
                        child_height: height.max(ls.list_height),
                        expanded_nodes: nodes.saturating_add(ls.expanded_nodes),
                        expanded_bytes: bytes.saturating_add(ls.expanded_bytes),
                    },
                    base_heap
                        .saturating_add(citations.capacity().saturating_mul(size_of::<SCitation>()))
                        .saturating_add(items.capacity().saturating_mul(size_of::<SInline>())),
                )
            }
            SInlineKind::Note(blocks) => {
                let ls = blocks_stats(blocks);
                (
                    Stats {
                        child_height: ls.list_height,
                        expanded_nodes: 1usize.saturating_add(ls.expanded_nodes),
                        expanded_bytes: ls.expanded_bytes,
                    },
                    base_heap.saturating_add(blocks.capacity().saturating_mul(size_of::<SBlock>())),
                )
            }
        }
    }
}

impl SInline {
    pub(crate) fn tag(&self) -> &'static str {
        match self.data() {
            SInlineKind::Str(_) => "Str",
            SInlineKind::Emph(_) => "Emph",
            SInlineKind::Underline(_) => "Underline",
            SInlineKind::Strong(_) => "Strong",
            SInlineKind::Strikeout(_) => "Strikeout",
            SInlineKind::Superscript(_) => "Superscript",
            SInlineKind::Subscript(_) => "Subscript",
            SInlineKind::SmallCaps(_) => "SmallCaps",
            SInlineKind::Quoted(..) => "Quoted",
            SInlineKind::Cite(..) => "Cite",
            SInlineKind::Code(..) => "Code",
            SInlineKind::Space => "Space",
            SInlineKind::SoftBreak => "SoftBreak",
            SInlineKind::LineBreak => "LineBreak",
            SInlineKind::Math(..) => "Math",
            SInlineKind::RawInline(..) => "RawInline",
            SInlineKind::Link(..) => "Link",
            SInlineKind::Image(..) => "Image",
            SInlineKind::Note(_) => "Note",
            SInlineKind::Span(..) => "Span",
        }
    }

    pub(crate) fn from_ast(lua: &Lua, inline: &Inline) -> Peek<Self> {
        let kind = match inline {
            Inline::Str(t) => SInlineKind::Str(t.clone()),
            Inline::Emph(c) => SInlineKind::Emph(inlines_from_ast(lua, c)?),
            Inline::Underline(c) => SInlineKind::Underline(inlines_from_ast(lua, c)?),
            Inline::Strong(c) => SInlineKind::Strong(inlines_from_ast(lua, c)?),
            Inline::Strikeout(c) => SInlineKind::Strikeout(inlines_from_ast(lua, c)?),
            Inline::Superscript(c) => SInlineKind::Superscript(inlines_from_ast(lua, c)?),
            Inline::Subscript(c) => SInlineKind::Subscript(inlines_from_ast(lua, c)?),
            Inline::SmallCaps(c) => SInlineKind::SmallCaps(inlines_from_ast(lua, c)?),
            Inline::Quoted(q, c) => SInlineKind::Quoted(*q, inlines_from_ast(lua, c)?),
            Inline::Cite(b) => {
                let mut cits = Vec::with_capacity(b.0.len());
                for c in &b.0 {
                    cits.push(SCitation::from_ast(lua, c)?);
                }
                SInlineKind::Cite(cits, inlines_from_ast(lua, &b.1)?)
            }
            Inline::Code(b) => SInlineKind::Code(b.0.clone(), b.1.clone()),
            Inline::Space => SInlineKind::Space,
            Inline::SoftBreak => SInlineKind::SoftBreak,
            Inline::LineBreak => SInlineKind::LineBreak,
            Inline::Math(m, t) => SInlineKind::Math(*m, t.clone()),
            Inline::RawInline(b) => SInlineKind::RawInline(b.0.clone(), b.1.clone()),
            Inline::Link(b) => {
                SInlineKind::Link(b.0.clone(), inlines_from_ast(lua, &b.1)?, b.2.clone())
            }
            Inline::Image(b) => {
                SInlineKind::Image(b.0.clone(), inlines_from_ast(lua, &b.1)?, b.2.clone())
            }
            Inline::Note(b) => SInlineKind::Note(blocks_from_ast(lua, b)?),
            Inline::Span(b) => SInlineKind::Span(b.0.clone(), inlines_from_ast(lua, &b.1)?),
        };
        Self::new_lua(lua, kind)
    }

    pub(crate) fn to_ast(&self) -> Inline {
        match self.data() {
            SInlineKind::Str(t) => Inline::Str(t.clone()),
            SInlineKind::Emph(c) => Inline::Emph(inlines_to_ast(c)),
            SInlineKind::Underline(c) => Inline::Underline(inlines_to_ast(c)),
            SInlineKind::Strong(c) => Inline::Strong(inlines_to_ast(c)),
            SInlineKind::Strikeout(c) => Inline::Strikeout(inlines_to_ast(c)),
            SInlineKind::Superscript(c) => Inline::Superscript(inlines_to_ast(c)),
            SInlineKind::Subscript(c) => Inline::Subscript(inlines_to_ast(c)),
            SInlineKind::SmallCaps(c) => Inline::SmallCaps(inlines_to_ast(c)),
            SInlineKind::Quoted(q, c) => Inline::Quoted(*q, inlines_to_ast(c)),
            SInlineKind::Cite(cits, c) => Inline::cite(
                cits.iter().map(SCitation::to_ast).collect(),
                inlines_to_ast(c),
            ),
            SInlineKind::Code(a, t) => Inline::code(a.clone(), t.clone()),
            SInlineKind::Space => Inline::Space,
            SInlineKind::SoftBreak => Inline::SoftBreak,
            SInlineKind::LineBreak => Inline::LineBreak,
            SInlineKind::Math(m, t) => Inline::Math(*m, t.clone()),
            SInlineKind::RawInline(f, t) => Inline::raw_inline(f.clone(), t.clone()),
            SInlineKind::Link(a, c, t) => Inline::link(a.clone(), inlines_to_ast(c), t.clone()),
            SInlineKind::Image(a, c, t) => Inline::image(a.clone(), inlines_to_ast(c), t.clone()),
            SInlineKind::Note(b) => Inline::Note(blocks_to_ast(b)),
            SInlineKind::Span(a, c) => Inline::span(a.clone(), inlines_to_ast(c)),
        }
    }
}

pub(crate) fn inlines_from_ast(lua: &Lua, items: &[Inline]) -> Peek<Vec<SInline>> {
    crate::bridge::ensure_stack(0)?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        out.push(SInline::from_ast(lua, item)?);
    }
    Ok(out)
}

pub(crate) fn inlines_to_ast(items: &[SInline]) -> Vec<Inline> {
    items.iter().map(SInline::to_ast).collect()
}

/// Shared citation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SCitationData {
    pub(crate) id: Text,
    pub(crate) prefix: Vec<SInline>,
    pub(crate) suffix: Vec<SInline>,
    pub(crate) mode: CitationMode,
    pub(crate) note_num: i64,
    pub(crate) hash: i64,
}

/// Reference-counted copy-on-write citation.
pub(crate) type SCitation = Shared<SCitationData>;

impl Measure for SCitationData {
    fn measure(&self) -> (Stats, usize) {
        let pre = inlines_stats(&self.prefix);
        let suf = inlines_stats(&self.suffix);
        let stats = Stats {
            child_height: pre.list_height.max(suf.list_height),
            expanded_nodes: 1usize
                .saturating_add(pre.expanded_nodes)
                .saturating_add(suf.expanded_nodes),
            expanded_bytes: self
                .id
                .len()
                .saturating_add(pre.expanded_bytes)
                .saturating_add(suf.expanded_bytes),
        };
        let heap = size_of::<SharedInner<Self>>()
            .saturating_add(self.id.len())
            .saturating_add(self.prefix.capacity().saturating_mul(size_of::<SInline>()))
            .saturating_add(self.suffix.capacity().saturating_mul(size_of::<SInline>()));
        (stats, heap)
    }
}

impl SCitation {
    pub(crate) fn from_ast(lua: &Lua, cit: &Citation) -> Peek<Self> {
        Self::new_lua(
            lua,
            SCitationData {
                id: cit.id.clone(),
                prefix: inlines_from_ast(lua, &cit.prefix)?,
                suffix: inlines_from_ast(lua, &cit.suffix)?,
                mode: cit.mode,
                note_num: cit.note_num,
                hash: cit.hash,
            },
        )
    }

    pub(crate) fn to_ast(&self) -> Citation {
        Citation {
            id: self.data().id.clone(),
            prefix: inlines_to_ast(&self.data().prefix),
            suffix: inlines_to_ast(&self.data().suffix),
            mode: self.data().mode,
            note_num: self.data().note_num,
            hash: self.data().hash,
        }
    }
}
