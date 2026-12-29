use std::borrow::Cow;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::IntoText as _;

use weavon_ast::ucd::{GeneralCategory, general_category_15_1};
use weavon_ast::{Attr, Block, Inline, MathType, QuoteType, Target};
use weavon_core::FormatId;
use weavon_core::WrapOption;
use weavon_layout::sink::TapeEvent;
use weavon_layout::{
    Doc, Sink, Tape, Trailing, chomp_trailing, cr, empty, hcat, literal, space, split_edges,
    strip_suffix, tape_to_doc,
};

use super::marks::{self, Around, Body, Edge, Edges, Form, Kind};
use super::{Dialect, Renderer, append_doc};

/// How the writer selects the mark of a format.
#[derive(Clone, Copy)]
enum Marks {
    /// Pandoc's pairing: the unconstrained mark when the item is joined.
    Pandoc(bool),
    /// The rule of [`marks::form`], with the edges next to the item.
    Native(Around),
}

struct SpanMark<'a> {
    kind: Kind,
    role: &'a str,
    chomp: bool,
}

impl Renderer<'_> {
    pub(super) fn inlines_into(
        &self,
        inlines: &[Inline],
        in_link: bool,
        in_table: bool,
        out: &mut Sink,
    ) {
        self.inlines_in(inlines, in_link, in_table, Around::default(), out);
    }

    fn inlines_in(
        &self,
        inlines: &[Inline],
        in_link: bool,
        in_table: bool,
        outer: Around,
        out: &mut Sink,
    ) {
        if self.options.native_features {
            let edges = Edges { in_link, in_table }.around(inlines, outer);
            for (inline, around) in inlines.iter().zip(edges) {
                self.inline_into(inline, in_link, in_table, Marks::Native(around), out);
            }
        } else {
            for (inline, adjacent) in paired_inlines(inlines) {
                self.inline_into(inline, in_link, in_table, Marks::Pandoc(adjacent), out);
            }
        }
    }

    /// Selects the form of a format with the body edges `body`.
    fn form(&self, marks: Marks, kind: Kind, body: Body) -> Form {
        match marks {
            Marks::Pandoc(false) => Form::Constrained,
            Marks::Pandoc(true) => Form::Unconstrained,
            Marks::Native(around) => marks::form(kind, around, body),
        }
    }

    /// Asciidoctor reads a paragraph whose first line starts with a space as
    /// a literal block, so native mode writes a hard break at the start of a
    /// paragraph as `{empty} +`. Pandoc writes ` +`.
    pub(super) fn lead_into(&self, inlines: &[Inline], in_table: bool, out: &mut Sink) {
        if !self.options.native_features {
            self.inlines_into(inlines, false, in_table, out);
            return;
        }
        out.begin();
        self.inlines_into(inlines, false, in_table, out);
        let tape = out.end();
        if tape_starts_with(&tape, " +") {
            out.text("{empty}");
        }
        out.append(&tape);
        out.recycle(tape);
    }

    #[inline(never)]
    fn marked_into(
        &self,
        spec: SpanMark<'_>,
        body: &[Inline],
        marks: Marks,
        edges: Edges,
        out: &mut Sink,
    ) {
        let native = self.options.native_features;
        let form = self.form(marks, spec.kind, edges.of(body, spec.chomp));
        let inside = inside(marks, spec.kind.order, spec.kind.mark, form);
        if !spec.chomp && !matches!(form, Form::Fenced { .. }) {
            let mark = mark_str(spec.kind.mark, form);
            let (before, after) = form.guards();
            out.text_parts(&[before, spec.role, mark]);
            self.inlines_in(body, edges.in_link, edges.in_table, inside, out);
            out.text_parts(&[mark, after]);
            return;
        }
        out.begin();
        self.inlines_in(body, edges.in_link, edges.in_table, inside, out);
        let tape = out.end();
        let doc = mark_up(
            form,
            spec.role,
            spec.kind.mark,
            tape_to_doc(&tape),
            spec.chomp.then_some(native),
        );
        out.recycle(tape);
        append_doc(out, &doc);
    }

    fn roled_into(&self, role: &str, body: &[Inline], marks: Marks, edges: Edges, out: &mut Sink) {
        let native = self.options.native_features;
        let kind = Kind {
            order: marks::MARK,
            mark: '#',
            role: true,
        };
        let marks = if native { marks } else { Marks::Pandoc(false) };
        self.marked_into(
            SpanMark {
                kind,
                role,
                chomp: true,
            },
            body,
            marks,
            edges,
            out,
        );
    }

    #[inline(never)]
    fn inline_into(
        &self,
        inline: &Inline,
        in_link: bool,
        in_table: bool,
        marks: Marks,
        out: &mut Sink,
    ) {
        let native = self.options.native_features;
        let edges = Edges { in_link, in_table };
        match inline {
            Inline::Str(value) => {
                let escaped = escape(value, in_link, in_table);
                for (index, word) in escaped.split(' ').enumerate() {
                    if index > 0 {
                        out.space();
                    }
                    // Asciidoctor reads a line with `::`, `:::`, `::::` or `;;`
                    // and a blank after it as a description list item.
                    if native && (word.ends_with("::") || word.ends_with(";;")) {
                        out.text_parts(&[word, "{empty}"]);
                    } else {
                        out.text(word);
                    }
                }
            }
            Inline::Space => out.space(),
            Inline::SoftBreak if self.options.wrap_text == WrapOption::WrapPreserve => out.cr(),
            Inline::SoftBreak => out.space(),
            Inline::LineBreak => {
                out.text(" +");
                out.cr();
            }
            Inline::Strong(body) => {
                self.marked_into(
                    SpanMark {
                        kind: STRONG,
                        role: "",
                        chomp: true,
                    },
                    &self.flatten(body, Nested::Strong),
                    marks,
                    edges,
                    out,
                );
            }
            Inline::Emph(body) => self.emph_into(body, marks, in_link, in_table, out),
            Inline::Strikeout(body) => {
                self.roled_into("[line-through]", body, marks, edges, out);
            }
            Inline::Underline(body) => {
                self.roled_into("[.underline]", body, marks, edges, out);
            }
            Inline::Superscript(body) | Inline::Subscript(body) => {
                let mark = if matches!(inline, Inline::Superscript(_)) {
                    "^"
                } else {
                    "~"
                };
                self.script_into(mark, body, marks, edges, out);
            }
            Inline::SmallCaps(body) => {
                self.roled_into("[smallcaps]", body, marks, edges, out);
            }
            Inline::Cite(b) => {
                self.through_into(&b.1, in_link, in_table, marks, out);
            }
            Inline::Quoted(kind, body) => {
                let (open, close) = match (self.dialect == Dialect::Legacy, kind) {
                    (true, QuoteType::DoubleQuote) => ("``", "''"),
                    (true, QuoteType::SingleQuote) => ("`", "'"),
                    (false, QuoteType::DoubleQuote) => ("\"`", "`\""),
                    (false, QuoteType::SingleQuote) => ("'`", "`'"),
                };
                let inside = inside(marks, marks::QUOTE, '"', Form::Constrained);
                if native {
                    out.begin();
                    self.inlines_in(body, in_link, in_table, inside, out);
                    let tape = out.end();
                    let doc = quote_before_breaks(open, tape_to_doc(&tape), close);
                    out.recycle(tape);
                    append_doc(out, &doc);
                } else {
                    out.text(open);
                    self.inlines_in(body, in_link, in_table, inside, out);
                    out.text(close);
                }
            }
            Inline::Code(b) => {
                let (_, code) = &**b;
                let value = if self.dialect == Dialect::Legacy {
                    code.replace('`', "\\'")
                } else {
                    escape(code, false, in_table)
                };
                let kind = Kind {
                    order: marks::CODE,
                    mark: '`',
                    role: false,
                };
                let text = |ch: Option<char>| ch.map(Edge::Text);
                let body = Body {
                    first: text(value.chars().next()),
                    last: text(value.chars().next_back()),
                    moved: false,
                };
                let marks = if native { marks } else { Marks::Pandoc(false) };
                let form = self.form(marks, kind, body);
                let mark = match form {
                    Form::Constrained | Form::Fenced { .. } => "`",
                    Form::Unconstrained | Form::Separated => "``",
                };
                let (open, close) = form.guards();
                out.text_parts(&[open, mark, &value, mark, close]);
            }
            Inline::Math(MathType::InlineMath, value) if self.dialect == Dialect::Legacy => {
                out.text_parts(&["latexmath:[$", value, "$]"]);
            }
            Inline::Math(MathType::InlineMath, value) => {
                out.text_parts(&["latexmath:[", value, "]"]);
            }
            Inline::Math(MathType::DisplayMath, value) => {
                if self.in_list {
                    out.cr();
                    out.text("+");
                    out.cr();
                } else {
                    out.blankline();
                }
                if self.dialect == Dialect::Legacy {
                    out.text_parts(&["[latexmath]\n++++\n\\[", value, "\\]\n++++"]);
                } else {
                    out.text_parts(&["[latexmath]\n++++\n", value, "\n++++"]);
                }
                out.cr();
            }
            Inline::RawInline(b) if b.0.0.eq_ignore_ascii_case(FormatId::Asciidoc.as_str()) => {
                out.text(&b.1);
            }
            Inline::RawInline(..) => {}
            Inline::Link(b) => {
                let (_, body, target) = &**b;
                self.link_into(body, target, in_table, out);
            }
            Inline::Image(b) => {
                let (attr, body, target) = &**b;
                self.image_into(attr, body, target, false, edges, out);
            }
            Inline::Note(blocks) => match blocks.as_slice() {
                [Block::Para(body) | Block::Plain(body)] => {
                    out.text("footnote:[");
                    self.inlines_into(body, in_link, in_table, out);
                    out.text("]");
                }
                _ => out.text("[multiblock footnote omitted]"),
            },
            Inline::Span(b) => {
                let (attr, body) = &**b;
                self.span_into(attr, body, marks, edges, out);
            }
        }
    }

    #[inline(never)]
    fn script_into(&self, mark: &str, body: &[Inline], marks: Marks, edges: Edges, out: &mut Sink) {
        let inside = inside(marks, marks::SCRIPT, '^', Form::Constrained);
        out.begin();
        self.inlines_in(body, edges.in_link, edges.in_table, inside, out);
        let tape = out.end();
        let body_doc = tape_to_doc(&tape);
        out.recycle(tape);
        // Asciidoctor does not see `^a b^` as a superscript, but it
        // does see `^a<U+00A0>b^`. Pandoc keeps the plain spaces, so
        // the substitution is native-only.
        if let Marks::Native(around) = marks {
            let (body_doc, hard_break) = match split_hard_breaks(body_doc) {
                Ok((body_doc, hard_break)) if body_doc.is_empty() => {
                    append_doc(out, &hard_break);
                    return;
                }
                Ok(split) => split,
                Err(body_doc) => (body_doc, empty()),
            };
            let body = non_breaking(&body_doc.render(None));
            let guard = if marks::after_bracket(around) {
                "{empty}"
            } else {
                ""
            };
            out.text_parts(&[guard, mark, &body, mark]);
            append_doc(out, &hard_break);
        } else {
            let doc = delimit(mark, body_doc, mark, false);
            append_doc(out, &doc);
        }
    }

    #[inline(never)]
    fn span_into(&self, attr: &Attr, body: &[Inline], marks: Marks, edges: Edges, out: &mut Sink) {
        if attr.id.is_empty() && attr.classes.is_empty() {
            self.through_into(body, edges.in_link, edges.in_table, marks, out);
            return;
        }
        if body.is_empty() && !attr.id.is_empty() && self.options.native_features {
            out.text_parts(&["[[", &attr.id, "]]"]);
            return;
        }
        let mut role = String::new();
        if !(attr.id.is_empty() && attr.classes == ["mark"]) {
            role.push('[');
            let mut first = true;
            if !attr.id.is_empty() {
                role.push('#');
                role.push_str(&attr.id);
                first = false;
            }
            for class in &attr.classes {
                if !first {
                    role.push(' ');
                }
                role.push('.');
                role.push_str(class);
                first = false;
            }
            role.push(']');
        }
        let kind = Kind {
            order: marks::MARK,
            mark: '#',
            role: !role.is_empty(),
        };
        self.marked_into(
            SpanMark {
                kind,
                role: &role,
                chomp: false,
            },
            body,
            marks,
            edges,
            out,
        );
    }

    /// Writes emphasis around strong as strong around emphasis, because
    /// Asciidoctor cannot open a constrained `*` right after `_`. The new
    /// emphasis is written the same way, so the swap repeats at every level.
    #[inline(never)]
    fn emph_into(
        &self,
        body: &[Inline],
        marks: Marks,
        in_link: bool,
        in_table: bool,
        out: &mut Sink,
    ) {
        let native = Some(self.options.native_features);
        match &*self.flatten(body, Nested::Emph) {
            [Inline::Strong(inner)] => {
                let inner = self.flatten(inner, Nested::Strong);
                let edge = |at_end| match &*inner {
                    [Inline::Strong(_)] => Edge::format(marks::STRONG, '*', at_end),
                    _ => Edge::format(marks::EMPH, '_', at_end),
                };
                let body = Body {
                    first: Some(edge(false)),
                    last: Some(edge(true)),
                    moved: Edges { in_link, in_table }.of(&inner, true).moved,
                };
                let form = self.form(marks, STRONG, body);
                let inside = match marks {
                    Marks::Pandoc(_) => Marks::Pandoc(false),
                    Marks::Native(around) => Marks::Native(around.inside(marks::STRONG, '*', form)),
                };
                out.begin();
                self.emph_into(&inner, inside, in_link, in_table, out);
                let tape = out.end();
                let doc = mark_up(form, "", '*', tape_to_doc(&tape), native);
                out.recycle(tape);
                append_doc(out, &doc);
            }
            body => {
                let edges = Edges { in_link, in_table }.of(body, true);
                let form = self.form(marks, EMPH, edges);
                let inside = inside(marks, marks::EMPH, '_', form);
                out.begin();
                self.inlines_in(body, in_link, in_table, inside, out);
                let tape = out.end();
                let doc = mark_up(form, "", '_', tape_to_doc(&tape), native);
                out.recycle(tape);
                append_doc(out, &doc);
            }
        }
    }

    /// Writes the body of a format that adds no mark, with its edges.
    fn through_into(
        &self,
        body: &[Inline],
        in_link: bool,
        in_table: bool,
        marks: Marks,
        out: &mut Sink,
    ) {
        match marks {
            Marks::Native(around) => self.inlines_in(body, in_link, in_table, around, out),
            Marks::Pandoc(_) => self.inlines_into(body, in_link, in_table, out),
        }
    }

    /// Strong inside strong looks the same as one level in AsciiDoc, and
    /// the repeated marks misparse, so native mode drops the inner level.
    /// The same goes for emphasis. Pandoc writes the marks, `***y***`.
    fn flatten<'a>(&self, body: &'a [Inline], kind: Nested) -> Cow<'a, [Inline]> {
        if !self.options.native_features || !body.iter().any(|inline| kind.within(inline)) {
            return Cow::Borrowed(body);
        }
        let mut out = Vec::with_capacity(body.len());
        for inline in body {
            match inline {
                Inline::Strong(inner) | Inline::Emph(inner) if kind.is(inline) => {
                    out.extend_from_slice(&self.flatten(inner, kind));
                }
                Inline::Strong(inner) => {
                    out.push(Inline::Strong(self.flatten(inner, kind).into_owned()));
                }
                Inline::Emph(inner) => {
                    out.push(Inline::Emph(self.flatten(inner, kind).into_owned()))
                }
                other => out.push(other.clone()),
            }
        }
        Cow::Owned(out)
    }

    #[inline(never)]
    fn link_into(&self, body: &[Inline], target: &Target, in_table: bool, out: &mut Sink) {
        let url = &target.url;
        let autolink = body.len() == 1
            && matches!(&body[0], Inline::Str(label)
            if label == url.strip_prefix("mailto:").unwrap_or(url));
        let explicit = is_explicit_url(url);
        if autolink && !explicit {
            out.text(url.strip_prefix("mailto:").unwrap_or(url));
            return;
        }
        if explicit {
            out.text_parts(&["link:++", url, "++["]);
        } else if url.starts_with("http://")
            || url.starts_with("https://")
            || url.starts_with("ftp://")
            || url.starts_with("mailto:")
        {
            out.text_parts(&[url, "["]);
        } else {
            out.text_parts(&["link:", url, "["]);
        }
        if !autolink {
            self.inlines_into(body, true, in_table, out);
        }
        out.text("]");
    }

    #[inline(never)]
    pub(super) fn image_into(
        &self,
        attr: &Attr,
        body: &[Inline],
        target: &Target,
        figure: bool,
        edges: Edges,
        out: &mut Sink,
    ) {
        let prefix = if figure { "image::" } else { "image:" };
        out.text_parts(&[prefix, &target.url, "["]);
        if body.is_empty() || matches!(body, [Inline::Str(value)] if value.is_empty()) {
            self.inlines_into(&[url_alt(&target.url)], edges.in_link, edges.in_table, out);
        } else {
            self.inlines_into(body, edges.in_link, edges.in_table, out);
        }
        if !target.title.is_empty() {
            out.text_parts(&[",title=\"", &target.title.replace('"', "&quot;"), "\""]);
        }
        for &key in &["width", "height"] {
            if let Some(value) = attr
                .get(key)
                .and_then(|value| dimension(key, value, self.options.dpi))
            {
                out.text_parts(&[",", &value]);
            }
        }
        out.text("]");
    }
}

fn tape_starts_with(tape: &Tape, prefix: &str) -> bool {
    let mut checked = false;
    let mut matched = false;
    tape.for_each_event(|ev| {
        if !checked {
            checked = true;
            if let TapeEvent::Text(text, _) = ev {
                matched = text.starts_with(prefix);
            }
        }
    });
    matched
}

/// Pandoc writes the source of an image with no alt text, without the
/// extension of its last path segment, as the alt text.
fn url_alt(url: &str) -> Inline {
    let name = url.rfind('/').map_or(0, |slash| slash + 1);
    let end = url
        .rfind('.')
        .filter(|&dot| dot >= name)
        .unwrap_or(url.len());
    Inline::Str(url.at(..end).into_text())
}

pub(super) fn is_explicit_url(url: &str) -> bool {
    url.contains("--") || url.contains("__") || url.contains('[') || url.contains(']')
}

fn dimension(key: &str, value: &str, dpi: i64) -> Option<String> {
    if !value.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return None;
    }
    let boundary = value
        .find(|ch: char| !ch.is_ascii_digit() && ch != '.')
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(boundary);
    let number = weavon_data::parse_f64(number).filter(|value| value.is_finite())?;
    let pixels = weavon_ast::match_name! { unit.trim_start_matches(' '),
        "%" => {
            use std::fmt::Write as _;
            let mut out = weavon_data::concat3("scaled", key, "=");
            let _ = write!(out, "{number:.1}%");
            return Some(out);
        },
        "" | "px" => number,
        "in" | "inch" => number * dpi as f64,
        "cm" => number * 0.393_700_787 * dpi as f64,
        "mm" => number * 0.039_370_078_7 * dpi as f64,
        "pt" => number * (dpi as f64 / 72.0),
        "pc" => number * (dpi as f64 / 6.0),
        "em" => number * (16.5 / 96.0) * dpi as f64,
        _ => return None,
    };
    Some(weavon_data::concat3(
        key,
        "=",
        &weavon_data::i64_str(pixels as i64),
    ))
}

/// The formatting that [`Renderer::flatten`] removes from inside itself.
#[derive(Clone, Copy)]
enum Nested {
    Strong,
    Emph,
}

impl Nested {
    fn is(self, inline: &Inline) -> bool {
        matches!(
            (self, inline),
            (Nested::Strong, Inline::Strong(_)) | (Nested::Emph, Inline::Emph(_))
        )
    }

    /// Whether `inline` is this kind or holds it through strong and emphasis.
    fn within(self, inline: &Inline) -> bool {
        match inline {
            Inline::Strong(inner) | Inline::Emph(inner) => {
                self.is(inline) || inner.iter().any(|inline| self.within(inline))
            }
            _ => false,
        }
    }
}

/// The edges of the body of a format with mark `mark` in the form `form`.
fn inside(marks: Marks, order: u8, mark: char, form: Form) -> Around {
    match marks {
        Marks::Native(around) => around.inside(order, mark, form),
        Marks::Pandoc(_) => Around::default(),
    }
}

const STRONG: Kind = Kind {
    order: marks::STRONG,
    mark: '*',
    role: false,
};
const EMPH: Kind = Kind {
    order: marks::EMPH,
    mark: '_',
    role: false,
};

fn mark_str(mark: char, form: Form) -> &'static str {
    let single = matches!(form, Form::Constrained | Form::Fenced { .. });
    match (mark, single) {
        ('*', true) => "*",
        ('*', false) => "**",
        ('_', true) => "_",
        ('_', false) => "__",
        (_, true) => "#",
        (_, false) => "##",
    }
}

/// Writes `body` in the marks of `form`. With `delimited`, trailing spaces
/// move out as [`delimit`] does; the value is its `break_inside`.
#[inline(never)]
fn mark_up(form: Form, role: &str, mark: char, body: Doc, delimited: Option<bool>) -> Doc {
    let mark = mark_str(mark, form);
    let (before, after) = form.guards();
    let open = weavon_data::concat3(before, role, mark);
    let close = weavon_data::concat2(mark, after);
    // A constrained `#` inside the same mark cannot close at the start of a
    // line, so the break goes after it. A format that holds only the break
    // has nothing to show, and an empty constrained format prints its marks.
    let body = match form {
        Form::Fenced { .. } => match split_hard_breaks(body) {
            Ok((body, hard_break)) if body.is_empty() => return hard_break,
            Ok((body, hard_break)) => {
                return hcat([literal(open), body, literal(close), hard_break]);
            }
            Err(body) => body,
        },
        _ => body,
    };
    match delimited {
        Some(break_inside) => delimit(&open, body, &close, break_inside),
        None => hcat([literal(open), body, literal(close)]),
    }
}

fn delimit(open: &str, body: Doc, close: &str, break_inside: bool) -> Doc {
    if break_inside {
        let (body, trailing) = chomp_trailing(body);
        return match trailing {
            Trailing::Nothing => hcat([literal(open), body, literal(close)]),
            Trailing::Space => hcat([literal(open), body, literal(close), space()]),
            Trailing::Break => hcat([literal(open), body, cr(), literal(close)]),
        };
    }
    let (before, body, after) = split_edges(body);
    hcat([before, literal(open), body, literal(close), after])
}

/// Asciidoctor cannot close a quote at the start of a line, and a quote has
/// no unconstrained form, so the closing mark goes before the trailing hard
/// breaks of `body`.
fn quote_before_breaks(open: &str, body: Doc, close: &str) -> Doc {
    match split_hard_breaks(body) {
        Ok((body, hard_break)) if !body.is_empty() => {
            hcat([literal(open), body, literal(close), hard_break])
        }
        Ok((_, hard_break)) => hcat([literal(open), hard_break, literal(close)]),
        Err(body) => hcat([literal(open), body, literal(close)]),
    }
}

/// Splits the hard breaks off the end of `body`, so that a closing mark can
/// go before them. Returns the body and the breaks, or the body when it does
/// not end in a hard break.
fn split_hard_breaks(body: Doc) -> Result<(Doc, Doc), Doc> {
    let mut rest = body.clone();
    let mut breaks = Vec::new();
    loop {
        let (chomped, trailing) = chomp_trailing(rest.clone());
        if trailing != Trailing::Break {
            break;
        }
        match strip_suffix(chomped, " +") {
            (stripped, true) => {
                rest = stripped;
                breaks.push(hcat([literal(" +"), cr()]));
            }
            (_, false) => break,
        }
    }
    if breaks.is_empty() {
        Err(body)
    } else {
        Ok((rest, hcat(breaks)))
    }
}

/// Replaces spaces with U+00A0, except the space of a ` +` hard break,
/// which Asciidoctor needs to see the break.
fn non_breaking(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        match line.strip_suffix(" +") {
            Some(words) => {
                out.push_str(&words.replace(' ', "\u{a0}"));
                out.push_str(" +");
            }
            None => out.push_str(&line.replace(' ', "\u{a0}")),
        }
    }
    out
}

/// Pandoc's rule: neighbours pair up from left to right. A pair whose left
/// item does not end in a word separator uses unconstrained markup on both
/// items when the right item does not start with one either. Each item
/// belongs to at most one pair.
fn paired_inlines(inlines: &[Inline]) -> impl Iterator<Item = (&Inline, bool)> {
    let mut rest = inlines;
    let mut pending = None;
    std::iter::from_fn(move || {
        if let Some(item) = pending.take() {
            return Some(item);
        }
        let (first, tail) = rest.split_first()?;
        match tail.split_first() {
            Some((next, after)) if !separates_words(first, true) => {
                let joined = !separates_words(next, false);
                pending = Some((next, joined));
                rest = after;
                Some((first, joined))
            }
            _ => {
                rest = tail;
                Some((first, false))
            }
        }
    })
}

fn separates_words(inline: &Inline, at_end: bool) -> bool {
    match inline {
        Inline::Space | Inline::SoftBreak | Inline::LineBreak => true,
        Inline::Link(_) | Inline::Image(_) => at_end,
        Inline::Str(text) => {
            let mut chars = text.chars();
            let edge = if at_end {
                chars.next_back()
            } else {
                chars.next()
            };
            edge.is_some_and(|ch| {
                let category = general_category_15_1(ch);
                ('\t'..='\r').contains(&ch)
                    || category == GeneralCategory::Space
                    || category.is_punctuation()
            })
        }
        _ => false,
    }
}

#[inline(never)]
fn escape(value: &str, in_link: bool, in_table: bool) -> String {
    let mut output = String::new();
    let mut passthrough = false;
    for ch in value.chars() {
        let special = matches!(
            ch,
            '*' | '_' | '`' | '#' | '{' | '[' | ']' | '<' | '>' | '\\'
        ) || ch == '|' && !in_table;
        if special != passthrough {
            output.push_str("++");
            passthrough = special;
        }
        match ch {
            '+' => output.push_str("{plus}"),
            '|' if in_table => output.push_str("{vbar}"),
            ',' if in_link => output.push_str("&#44;"),
            _ => output.push(ch),
        }
    }
    if passthrough {
        output.push_str("++");
    }
    output
}
