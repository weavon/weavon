use std::cell::RefCell;
use weavon_ast::slicing::CellExt as _;

use crate::CrateResult as Result;
use crate::escapes::Escapes;
use weavon_ast::{
    Attr, Block, Inline, ListNumberStyle, MathType, Pandoc, QuoteType, Table, Target,
};
use weavon_core::shared::stringify;
use weavon_core::{Context, FormatId, WriterOptions};
use weavon_layout::{
    Doc, Parts as _, chomp, cr, empty, hcat, literal, literal_static, pattern, space, vcat,
};

use super::{Budget, check_output, fill, output_limit, output_limit_error};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialect {
    Base,
    Fluxbb,
    Hubzilla,
    Phpbb,
    Steam,
    Xenforo,
}

impl Dialect {
    pub(super) fn from_name(name: &str) -> Option<Self> {
        Some(match FormatId::from_name(name) {
            Some(FormatId::Bbcode) => Self::Base,
            Some(FormatId::BbcodeFluxbb) => Self::Fluxbb,
            Some(FormatId::BbcodeHubzilla) => Self::Hubzilla,
            Some(FormatId::BbcodePhpbb) => Self::Phpbb,
            Some(FormatId::BbcodeSteam) => Self::Steam,
            Some(FormatId::BbcodeXenforo) => Self::Xenforo,
            _ => return None,
        })
    }

    fn rule(self) -> &'static str {
        match self {
            Self::Hubzilla | Self::Steam | Self::Xenforo => "[hr]",
            _ => "* * *",
        }
    }

    fn heading(self, level: i64, content: Doc) -> Doc {
        match self {
            Self::Hubzilla => tag(&weavon_data::prefix_i64("h", level), content),
            Self::Steam => tag(&weavon_data::prefix_i64("h", level.clamp(1, 3)), content),
            Self::Xenforo => pair(
                &weavon_data::prefix_i64("heading=", level),
                "heading",
                content,
            ),
            _ => match level {
                1 => tag("u", tag("b", content)),
                2 => tag("b", content),
                3 => tag("u", content),
                _ => content,
            },
        }
    }

    fn inline_code(self, text: &str) -> Doc {
        let content = literal(text);
        match self {
            Self::Hubzilla => tag("code", content),
            Self::Steam => tag("noparse", content),
            Self::Xenforo => tag("icode", content),
            _ => content,
        }
    }

    fn list(self, ordered: Option<ListNumberStyle>) -> (&'static str, &'static str) {
        match (self, ordered) {
            (Self::Hubzilla, None) => ("ul", "ul"),
            (Self::Steam, Some(_)) => ("olist", "olist"),
            (Self::Fluxbb | Self::Xenforo, Some(_)) => ("list=1", "list"),
            (_, Some(ListNumberStyle::LowerRoman)) => ("list=i", "list"),
            (_, Some(ListNumberStyle::UpperRoman)) => ("list=I", "list"),
            (_, Some(ListNumberStyle::LowerAlpha)) => ("list=a", "list"),
            (_, Some(ListNumberStyle::UpperAlpha)) => ("list=A", "list"),
            (_, Some(_)) => ("list=1", "list"),
            _ => ("list", "list"),
        }
    }
}

pub(super) fn write(
    dialect: Dialect,
    doc: &Pandoc,
    options: &WriterOptions,
    context: &Context,
) -> Result<String> {
    let limit = context.limits.max_input_size;
    let text_limit = output_limit(context);
    let mut renderer = Renderer {
        dialect,
        notes: Vec::new(),
        limit,
        text_limit,
        over_limit: false,
        note_budget: Budget::new(limit),
    };
    let output = if options.template.is_none() {
        let mut body = super::fragment_stream(context, None);
        for block in &doc.blocks {
            body.push_below_blank(renderer.block(block));
        }
        for note in renderer.take_notes() {
            body.push(note);
        }
        renderer.checked(())?;
        super::finish_fragment(body)?
    } else {
        let mut body = renderer.blocks(&doc.blocks);
        for note in renderer.take_notes() {
            body.push(note);
        }
        let body = renderer.bound(body);
        renderer.checked(())?;
        let renderer = RefCell::new(renderer);
        let scope = super::template_scope(
            doc,
            options,
            context.limits.max_nesting_depth,
            &mut |blocks| {
                let mut renderer = renderer.write_ref();
                let doc = renderer.blocks(blocks);
                renderer.checked(doc)
            },
            &mut |inlines| {
                let mut renderer = renderer.write_ref();
                let doc = renderer.inlines(inlines);
                renderer.checked(doc)
            },
            Vec::new(),
        )?;
        super::render_template(options, context, body, scope, None)?
    };
    check_output(output.len(), text_limit)?;
    Ok(output)
}

fn tag(name: &str, content: Doc) -> Doc {
    pair(name, name, content)
}

fn pair(open: &str, close: &str, content: Doc) -> Doc {
    literal(weavon_data::concat3("[", open, "]"))
        + content
        + literal(weavon_data::concat3("[/", close, "]"))
}

fn content(item: &Inline) -> &[Inline] {
    match item {
        Inline::Emph(xs)
        | Inline::Underline(xs)
        | Inline::Strong(xs)
        | Inline::Strikeout(xs)
        | Inline::Superscript(xs)
        | Inline::Subscript(xs)
        | Inline::SmallCaps(xs)
        | Inline::Quoted(_, xs) => xs,
        Inline::Cite(b) => &b.1,
        Inline::Link(b) | Inline::Image(b) => &b.1,
        Inline::Span(b) => &b.1,
        _ => &[],
    }
}

fn has_line_break(items: &[Inline]) -> bool {
    items
        .iter()
        .any(|item| matches!(item, Inline::LineBreak) || has_line_break(content(item)))
}

fn min_stringify_len(items: &[Inline]) -> usize {
    let lens = items.iter().map(|item| match item {
        Inline::Str(text) | Inline::Math(_, text) => text.len(),
        Inline::Code(b) => b.1.len(),
        Inline::Space | Inline::SoftBreak | Inline::LineBreak => 1,
        _ => min_stringify_len(content(item)),
    });
    lens.sum()
}

fn is_simple_cell(blocks: &[Block]) -> bool {
    match blocks {
        [] => true,
        [Block::Plain(items) | Block::Para(items)] => !has_line_break(items),
        _ => false,
    }
}

struct Renderer {
    dialect: Dialect,
    notes: Vec<Doc>,
    limit: u64,
    text_limit: u64,
    over_limit: bool,
    note_budget: Budget,
}

impl Renderer {
    fn checked<T>(&self, value: T) -> weavon_core::Result<T> {
        if self.over_limit {
            return Err(output_limit_error());
        }
        Ok(value)
    }

    fn bound(&mut self, doc: Doc) -> Doc {
        self.over_limit |= doc.estimated_size() as u64 > self.limit;
        if self.over_limit { empty() } else { doc }
    }

    fn fits(&mut self, bytes: usize) -> bool {
        self.over_limit |= bytes as u64 > self.text_limit;
        !self.over_limit
    }

    fn min_layout_size_fits(&mut self, parts: &[Doc]) -> bool {
        self.over_limit |= std::mem::size_of_val(parts) as u64 > self.limit;
        !self.over_limit
    }

    fn unsmart(&mut self, text: &str) -> String {
        let limit = usize::try_from(self.text_limit).unwrap_or(usize::MAX);
        PLAIN.apply_within(text, limit).unwrap_or_else(|| {
            self.over_limit = true;
            String::new()
        })
    }

    fn take_notes(&mut self) -> Vec<Doc> {
        let notes = std::mem::take(&mut self.notes);
        let mut docs = Vec::new();
        if !notes.is_empty() {
            docs.push(pattern("\n\n{}", [literal_static(self.dialect.rule())]));
        }
        for (index, note) in notes.into_iter().enumerate() {
            docs.push(pattern("\n\n{} {}", [note_mark(index), note]));
        }
        docs
    }

    fn blocks(&mut self, blocks: &[Block]) -> Doc {
        let mut doc = Doc::default();
        for block in blocks {
            doc.push_below_blank(self.block(block));
            if self.over_limit {
                return empty();
            }
        }
        self.bound(doc)
    }

    fn block(&mut self, block: &Block) -> Doc {
        if self.over_limit {
            return empty();
        }
        let doc = match block {
            Block::Plain(items) | Block::Para(items) => return self.inlines(items),
            Block::Div(b) => return self.blocks(&b.1),
            Block::LineBlock(lines) => {
                let mut parts = Vec::with_capacity(lines.len());
                for line in lines {
                    parts.push(self.inlines(line));
                    if self.over_limit {
                        return empty();
                    }
                }
                while parts.last().is_some_and(Doc::is_empty) {
                    parts.pop();
                }
                if !self.fits(parts.len().saturating_sub(1)) || !self.min_layout_size_fits(&parts) {
                    return empty();
                }
                let mut joined = Vec::with_capacity(parts.len().saturating_mul(2));
                for (index, part) in parts.into_iter().enumerate() {
                    if index != 0 {
                        joined.push(literal_static("\n"));
                    }
                    joined.push(part);
                }
                hcat(joined)
            }
            Block::Header(b) => {
                let content = self.inlines(&b.2);
                if self.over_limit {
                    return empty();
                }
                self.dialect.heading(b.0, content)
            }
            Block::CodeBlock(b) => {
                let (attr, code) = &**b;
                let code = code.strip_suffix('\n').unwrap_or(code);
                let language = match attr.classes.first() {
                    Some(language) if self.dialect != Dialect::Fluxbb => Some(language),
                    _ => None,
                };
                let bytes = language.map_or(0, |language| language.len());
                if !self.fits(bytes.saturating_add(code.len())) {
                    return empty();
                }
                let open = language.map_or_else(
                    || "code".into(),
                    |language| weavon_data::concat2("code=", language),
                );
                pair(&open, "code", literal(weavon_data::concat2(code, "\n")))
            }
            Block::BlockQuote(blocks) => {
                let content = self.blocks(blocks);
                if self.over_limit {
                    return empty();
                }
                pattern("[quote]\n{}\n[/quote]", [content])
            }
            Block::BulletList(items) => self.list(None, items),
            Block::OrderedList(b) => self.list(Some(b.0.style), &b.1),
            Block::DefinitionList(items) => self.definitions(items),
            Block::HorizontalRule => literal_static(self.dialect.rule()),
            Block::Figure(b) => {
                let (_, caption, blocks) = &**b;
                vcat([self.blocks(blocks), self.blocks(&caption.long)])
            }
            Block::Table(table) => self.table(table),
            Block::RawBlock(b) if b.0 == FormatId::Bbcode && self.fits(b.1.len()) => {
                literal(b.1.as_str())
            }
            Block::RawBlock(..) => return empty(),
        };
        self.bound(doc)
    }

    fn definitions(&mut self, items: &[(Vec<Inline>, Vec<Vec<Block>>)]) -> Doc {
        let mut entries = Vec::new();
        for (term, definitions) in items {
            let term = self.inlines(term);
            if !self.min_layout_size_fits(&entries) {
                return empty();
            }
            if self.dialect == Dialect::Hubzilla {
                entries.push(pattern("[*= {}]\n", [term]));
                for definition in definitions {
                    entries.push(pattern("{}\n", [self.blocks(definition)]));
                    if !self.min_layout_size_fits(&entries) {
                        return empty();
                    }
                }
            } else {
                entries.push(pattern("{}\n{}", [term, self.list(None, definitions)]));
            }
        }
        if self.dialect == Dialect::Hubzilla {
            pattern("[dl terms=\"b\"]\n{}[/dl]", [hcat(entries)])
        } else {
            vcat(entries)
        }
    }

    fn list(&mut self, ordered: Option<ListNumberStyle>, items: &[Vec<Block>]) -> Doc {
        let (open, close) = self.dialect.list(ordered);
        let mut parts = vec![cr()];
        for item in items {
            let item = self.blocks(item);
            if !self.min_layout_size_fits(&parts) {
                return empty();
            }
            parts.push(pattern("[*]{}\n", [item]));
        }
        pair(open, close, hcat(parts))
    }

    fn table(&mut self, table: &Table) -> Doc {
        let caption = self.blocks(&table.caption.long);
        if self.over_limit {
            return empty();
        }
        if matches!(self.dialect, Dialect::Fluxbb | Dialect::Phpbb) {
            return vcat([caption, literal_static("(TABLE)")]);
        }
        let rows = super::rows(table);
        if !rows
            .iter()
            .all(|(_, row)| row.cells.iter().all(|cell| is_simple_cell(&cell.content)))
        {
            return caption;
        }
        let mut lines = Vec::new();
        for (head, row) in rows {
            if !self.min_layout_size_fits(&lines) {
                return empty();
            }
            let mut cells = Vec::new();
            for cell in &row.cells {
                let text = chomp(self.blocks(&cell.content));
                if self.over_limit {
                    return empty();
                }
                cells.push(tag(if head { "th" } else { "td" }, text));
            }
            lines.push(pattern("[tr]{}[/tr]\n", [hcat(cells)]));
        }
        vcat([caption, pattern("[table]\n{}[/table]", [hcat(lines)])])
    }

    fn inlines(&mut self, items: &[Inline]) -> Doc {
        let mut parts = Vec::with_capacity(items.len());
        for item in items {
            if self.over_limit {
                break;
            }
            parts.push(self.inline(item));
        }
        self.bound(hcat(parts))
    }

    fn inline(&mut self, item: &Inline) -> Doc {
        let own_text = match item {
            Inline::Code(b) => &b.1,
            Inline::Math(_, text) => text,
            Inline::RawInline(b) if b.0 == FormatId::Bbcode => &b.1,
            _ => "",
        };
        if !self.fits(own_text.len()) {
            return empty();
        }
        let (name, items) = match item {
            Inline::Str(text) => return literal(self.unsmart(text)),
            Inline::Space | Inline::SoftBreak => return space(),
            Inline::LineBreak => return cr(),
            Inline::Strong(items) => ("b", items),
            Inline::Emph(items) => ("i", items),
            Inline::Underline(items) => ("u", items),
            Inline::Strikeout(items) if self.dialect == Dialect::Steam => ("strike", items),
            Inline::Strikeout(items) => ("s", items),
            Inline::Superscript(items) | Inline::Subscript(items) | Inline::SmallCaps(items) => {
                return self.inlines(items);
            }
            Inline::Span(b) => return self.inlines(&b.1),
            Inline::Cite(b) => return self.inlines(&b.1),
            Inline::Quoted(kind, items) => {
                let marks = if *kind == QuoteType::SingleQuote {
                    "'{}'"
                } else {
                    "\"{}\""
                };
                let content = self.inlines(items);
                return if self.over_limit {
                    empty()
                } else {
                    pattern(marks, [content])
                };
            }
            Inline::Code(b) => return self.dialect.inline_code(&b.1),
            Inline::Math(MathType::DisplayMath, text) => {
                let open = if self.dialect == Dialect::Fluxbb {
                    "code"
                } else {
                    "code=latex"
                };
                return pair(open, "code", literal(fill("$${}$$\n", &[text])));
            }
            Inline::Math(MathType::InlineMath, text) => {
                return self.dialect.inline_code(&fill("${}$", &[text]));
            }
            Inline::Link(b) => return self.link(&b.1, &b.2),
            Inline::Image(b) => return self.image(&b.0, &b.1, &b.2),
            Inline::Note(blocks) => {
                let index = self.notes.len();
                self.notes.push(empty());
                let note = self.blocks(blocks);
                self.over_limit |= !self
                    .note_budget
                    .charge(note.estimated_size().saturating_add(5));
                if let Some(slot) = self.notes.get_mut(index) {
                    *slot = note;
                }
                return note_mark(index);
            }
            Inline::RawInline(b) if b.0 == FormatId::Bbcode => return literal(b.1.as_str()),
            Inline::RawInline(..) => return empty(),
        };
        let content = self.inlines(items);
        if self.over_limit {
            return empty();
        }
        tag(name, content)
    }

    fn link(&mut self, items: &[Inline], target: &Target) -> Doc {
        let content = self.inlines(items);
        if !self.fits(target.url.len()) {
            return empty();
        }
        let label = content.render(None);
        let (name, address) = match target.url.strip_prefix("mailto:") {
            Some(address) if !matches!(self.dialect, Dialect::Hubzilla | Dialect::Steam) => {
                ("email", address)
            }
            _ => ("url", target.url.as_str()),
        };
        if label == address || target.url.is_empty() {
            tag(name, content)
        } else {
            pair(&weavon_data::concat3(name, "=", address), name, content)
        }
    }

    fn image(&mut self, attr: &Attr, items: &[Inline], target: &Target) -> Doc {
        if self.dialect == Dialect::Steam {
            return empty();
        }
        if !self.fits(target.url.len()) {
            return empty();
        }
        let alt = if self.dialect == Dialect::Phpbb
            || !self.fits(min_stringify_len(items) / PLAIN_MAX_SHRINK)
        {
            String::new()
        } else {
            self.unsmart(&stringify(items))
        };
        let mut open = String::from("img");
        match self.dialect {
            Dialect::Phpbb => {}
            Dialect::Fluxbb if !alt.is_empty() => {
                open.push('=');
                open.push_str(&self.inlines(items).render(None).replace(['[', ']'], ""));
            }
            _ => {
                for (key, value) in [("alt", alt.as_str()), ("title", target.title.as_str())] {
                    if !value.is_empty() && self.fits(open.len().saturating_add(value.len())) {
                        open.push_str(&fill(" {}=\"{}\"", &[key, value]));
                    }
                }
                if self.dialect == Dialect::Xenforo
                    && let Some(width) = percent_width(attr)
                    && self.fits(open.len().saturating_add(width.len()))
                {
                    weavon_data::push2(&mut open, " width=", width);
                }
            }
        }
        if !self.fits(open.len().saturating_add(target.url.len())) {
            return empty();
        }
        pair(&open, "img", literal(target.url.as_str()))
    }
}

fn note_mark(index: usize) -> Doc {
    literal(weavon_data::wrap_u64("(", (index + 1) as u64, ")"))
}

/// Returns the last `width` of `attr` when it is a whole percent.
fn percent_width(attr: &Attr) -> Option<&str> {
    let (_, width) = attr
        .attributes
        .iter()
        .rev()
        .find(|(key, _)| key == "width")?;
    let digits = width.strip_suffix('%')?;
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .then_some(width.as_str())
}

const PLAIN_MAX_SHRINK: usize = "’".len() / "'".len();

static PLAIN: Escapes = Escapes::new("‘'\n’'\n“\"\n”\"\n…...\n–--\n—---");
