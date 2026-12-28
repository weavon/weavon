//! The WebVTT and SubRip writers.

use weavon_ast::{Attr, Block, Inline, Pandoc, QuoteType, Row, Table, Text};
use weavon_core::shared::{Quotes, blocks_to_inlines, escape_html_into, stringify, text_owned};
use weavon_core::shared::{show_string, stringify_meta};
use weavon_core::{Context, LogMessage, Result};

use super::{Syntax, push_timestamp, settings, timestamp};

/// A cue without its own times ends at the first space after this number of
/// characters. Two subtitle lines have about this length.
const CUE_CHARS: usize = 70;
const CHARS_PER_SECOND: u64 = 15;
const MIN_MILLIS: u64 = 1000;
const MAX_MILLIS: u64 = 7000;

/// The words that start another block of a WebVTT file. Some programs drop a
/// cue when its identifier starts with one of them.
const NOT_CUES: [&str; 4] = ["NOTE", "STYLE", "REGION", "WEBVTT"];

pub(crate) fn write(syntax: Syntax, doc: &Pandoc, context: &mut Context) -> Result<Text> {
    crate::document_budget(doc, context)?;
    let mut writer = Writer {
        syntax,
        out: String::new(),
        count: 0,
        latest_end: 0,
        context,
    };
    if syntax == Syntax::WebVtt {
        writer.out.push_str("WEBVTT");
        let title = doc.meta.0.get("title").map(stringify_meta);
        let title = title.map(|title| one_line(&title)).unwrap_or_default();
        if !title.is_empty() {
            weavon_data::push2(&mut writer.out, " - ", &title);
        }
        writer.check_size()?;
    }
    writer.blocks(&doc.blocks)?;
    Ok(text_owned(writer.out))
}

struct Writer<'a> {
    syntax: Syntax,
    out: String,
    count: u64,
    latest_end: u64,
    context: &'a mut Context,
}

impl Writer<'_> {
    fn blocks(&mut self, blocks: &[Block]) -> Result<()> {
        for block in blocks {
            self.context.check_deadline()?;
            match block {
                Block::Div(b) => match times(&b.0) {
                    Some((start, end)) => {
                        let depth = self.context.limits.max_nesting_depth;
                        let inlines = blocks_to_inlines(&b.1, depth).unwrap_or_default();
                        let text = self.payload(&inlines);
                        self.cue(start, end, &b.0, &text)?;
                    }
                    None => self.blocks(&b.1)?,
                },
                Block::Plain(inlines) | Block::Para(inlines) => self.text(inlines)?,
                Block::Header(b) => self.text(&b.2)?,
                Block::LineBlock(lines) => {
                    for line in lines {
                        self.text(line)?;
                    }
                }
                Block::CodeBlock(b) => {
                    for line in b.1.lines() {
                        self.text(&[Inline::Str(line.into())])?;
                    }
                }
                Block::BlockQuote(blocks) => self.blocks(blocks)?,
                Block::BulletList(items) => self.items(items)?,
                Block::OrderedList(b) => self.items(&b.1)?,
                Block::DefinitionList(items) => {
                    for (term, definitions) in items {
                        self.text(term)?;
                        self.items(definitions)?;
                    }
                }
                Block::Figure(b) => {
                    self.blocks(&b.2)?;
                    self.blocks(&b.1.long)?;
                }
                Block::Table(table) => self.table(table)?,
                Block::RawBlock(b) => {
                    let text = raw("RawBlock", b.0.as_str(), &b.1);
                    self.context.report(LogMessage::BlockNotRendered(text));
                }
                Block::HorizontalRule => {}
            }
        }
        Ok(())
    }

    fn items(&mut self, items: &[Vec<Block>]) -> Result<()> {
        items.iter().try_for_each(|item| self.blocks(item))
    }

    fn table(&mut self, table: &Table) -> Result<()> {
        self.blocks(&table.caption.long)?;
        let bodies = table.bodies.iter();
        let rows = (table.head.rows.iter())
            .chain(bodies.flat_map(|body| body.head.iter().chain(&body.body)))
            .chain(&table.foot.rows);
        for Row { cells, .. } in rows {
            let mut line = Vec::new();
            for cell in cells {
                let depth = self.context.limits.max_nesting_depth;
                let text = blocks_to_inlines(&cell.content, depth).unwrap_or_default();
                if !line.is_empty() && !text.is_empty() {
                    line.push(Inline::Space);
                }
                line.extend(text);
            }
            self.text(&line)?;
        }
        Ok(())
    }

    fn text(&mut self, inlines: &[Inline]) -> Result<()> {
        let mut rest = inlines;
        while !rest.is_empty() {
            let mut chars = 0;
            let is_break = |inline: &Inline| {
                chars += stringify(std::slice::from_ref(inline)).chars().count();
                chars > CUE_CHARS && matches!(inline, Inline::Space | Inline::SoftBreak)
            };
            let length = rest.iter().position(is_break).unwrap_or(rest.len());
            let (part, after) = rest.split_at_checked(length).unwrap_or((rest, &[]));
            rest = after.get(1..).unwrap_or_default();
            let text = self.payload(part);
            if text.trim().is_empty() {
                continue;
            }
            let millis = (chars as u64).saturating_mul(1000) / CHARS_PER_SECOND;
            let start = self.latest_end;
            let end = start.saturating_add(millis.clamp(MIN_MILLIS, MAX_MILLIS));
            self.cue(start, end, &Attr::default(), &text)?;
        }
        Ok(())
    }

    fn cue(&mut self, start: u64, end: u64, attr: &Attr, text: &str) -> Result<()> {
        self.count += 1;
        self.latest_end = self.latest_end.max(end);
        let is_webvtt = self.syntax == Syntax::WebVtt;
        if !self.out.is_empty() {
            self.out.push_str("\n\n");
        }
        if is_webvtt {
            let id = one_line(attr.get("cue-id").unwrap_or_default());
            if !id.is_empty() {
                if NOT_CUES.iter().any(|name| id.starts_with(name)) {
                    self.out.push('_');
                }
                weavon_data::push2(&mut self.out, &id, "\n");
            }
        } else {
            weavon_data::push_u64(&mut self.out, self.count);
            self.out.push('\n');
        }
        let decimal = if is_webvtt { '.' } else { ',' };
        push_timestamp(&mut self.out, start, decimal);
        self.out.push_str(" --> ");
        push_timestamp(&mut self.out, end, decimal);
        if is_webvtt {
            let settings = settings(attr.get("settings").unwrap_or_default());
            if !settings.is_empty() {
                weavon_data::push2(&mut self.out, " ", &settings);
            }
        }
        // A blank line ends a cue, so the text cannot have one.
        let lines = text.split(['\n', '\r']).map(str::trim);
        for line in lines.filter(|line| !line.is_empty()) {
            weavon_data::push2(&mut self.out, "\n", line);
        }
        self.check_size()
    }

    fn check_size(&self) -> Result<()> {
        if self.out.len() as u64 > self.context.limits.max_output_size {
            return Err(crate::output_limit());
        }
        Ok(())
    }

    fn payload(&mut self, inlines: &[Inline]) -> String {
        let mut out = String::new();
        self.inlines(inlines, &mut out);
        without_arrows(&out)
    }

    fn inlines(&mut self, inlines: &[Inline], out: &mut String) {
        for inline in inlines {
            match inline {
                Inline::Str(text) | Inline::Math(_, text) => self.escape(text, out),
                Inline::Code(b) => self.escape(&b.1, out),
                Inline::Space | Inline::SoftBreak => out.push(' '),
                Inline::LineBreak => out.push('\n'),
                Inline::Strong(xs) => self.element("b", "b", xs, out),
                Inline::Emph(xs) => self.element("i", "i", xs, out),
                Inline::Underline(xs) => self.element("u", "u", xs, out),
                Inline::Strikeout(xs) if self.syntax == Syntax::SubRip => {
                    self.element("s", "s", xs, out);
                }
                Inline::Strikeout(xs)
                | Inline::Superscript(xs)
                | Inline::Subscript(xs)
                | Inline::SmallCaps(xs) => self.inlines(xs, out),
                Inline::Quoted(kind, xs) => {
                    let (open, close) = match kind {
                        QuoteType::SingleQuote => ('\u{2018}', '\u{2019}'),
                        QuoteType::DoubleQuote => ('\u{201C}', '\u{201D}'),
                    };
                    out.push(open);
                    self.inlines(xs, out);
                    out.push(close);
                }
                Inline::Cite(b) => self.inlines(&b.1, out),
                Inline::Link(b) | Inline::Image(b) => self.inlines(&b.1, out),
                Inline::Span(b) => self.span(&b.0, &b.1, out),
                Inline::Note(_) => {
                    let message = LogMessage::IgnoredElement("Note".into());
                    self.context.report(message);
                }
                Inline::RawInline(b) => {
                    let text = raw("RawInline", b.0.as_str(), &b.1);
                    self.context.report(LogMessage::InlineNotRendered(text));
                }
            }
        }
    }

    fn element(&mut self, start: &str, end: &str, inlines: &[Inline], out: &mut String) {
        weavon_data::push3(out, "<", start, ">");
        self.inlines(inlines, out);
        weavon_data::push3(out, "</", end, ">");
    }

    fn span(&mut self, attr: &Attr, inlines: &[Inline], out: &mut String) {
        let speaker = one_line(attr.get("speaker").unwrap_or_default());
        if self.syntax == Syntax::SubRip {
            if !speaker.is_empty() {
                weavon_data::push2(out, &speaker, ": ");
            }
            return self.inlines(inlines, out);
        }
        let lang = one_line(attr.get("lang").unwrap_or_default());
        let mut classes = attr.classes.as_slice();
        let (name, annotation) = if !speaker.is_empty() {
            ("v", speaker)
        } else if !lang.is_empty() {
            ("lang", lang)
        } else {
            match classes.split_first() {
                Some((class, rest)) if class == "ruby" || class == "rt" => {
                    classes = rest;
                    (class.as_str(), String::new())
                }
                _ => ("c", String::new()),
            }
        };
        let mut start = name.to_owned();
        for class in classes {
            if !class.is_empty() && !class.contains(['.', '<', '>', '&', ' ', '\t', '\n', '\r']) {
                weavon_data::push2(&mut start, ".", class);
            }
        }
        if start == "c" {
            return self.inlines(inlines, out);
        }
        if !annotation.is_empty() {
            start.push(' ');
            escape_html_into(&annotation, Quotes::None, &mut start);
        }
        self.element(&start, name, inlines, out);
    }

    fn escape(&self, text: &str, out: &mut String) {
        if self.syntax == Syntax::WebVtt {
            escape_html_into(text, Quotes::None, out);
        } else {
            out.push_str(text);
        }
    }
}

fn times(attr: &Attr) -> Option<(u64, u64)> {
    let time = |key| attr.get(key).and_then(timestamp);
    attr.has_class("cue")
        .then(|| Some((time("start")?, time("end")?)))?
}

fn one_line(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    without_arrows(&words.join(" "))
}

/// Writes each arrow with one dash. A line with `-->` can start a new cue in
/// each syntax, also when the dashes end the text or the tag before a `>`.
fn without_arrows(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for part in text.split_inclusive('>') {
        match part.strip_suffix("-->") {
            Some(before) => {
                weavon_data::push2(&mut out, before.trim_end_matches('-'), "->");
            }
            None => out.push_str(part),
        }
    }
    out
}

fn raw(constructor: &str, format: &str, text: &str) -> Text {
    let (format, text) = (show_string(format), show_string(text));
    text_owned(weavon_data::concat5(
        constructor,
        " (Format ",
        &format,
        ") ",
        &text,
    ))
}
