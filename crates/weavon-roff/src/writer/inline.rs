use crate::CrateResult as Result;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Block, Inline, MathType, QuoteType, Target, Text};
use weavon_core::shared::{Dimension, Unit, stringify};
use weavon_core::{LogMessage, WrapOption};

use super::{Format, Renderer};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum InlineContext {
    Normal,
    SingleLine,
    Toc,
}

/// A style inside the same style turns it off.
#[derive(Clone, Copy)]
pub(super) struct Font(u8);

impl Font {
    pub(super) const ROMAN: Self = Self(0);
    pub(super) const BOLD: Self = Self(1);
    const ITALIC: Self = Self(2);
    const CODE: Self = Self(4);
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Breaks {
    Sentences,
    Lines,
    /// The outer list has none. A list in it keeps its hard breaks.
    None,
}

impl Renderer<'_> {
    fn string(&mut self, text: &str) {
        if text.bytes().all(plain) && !text.starts_with('.') && !text.starts_with("T}") {
            self.out.text_sized(text, text.len());
            self.in_line = true;
            return;
        }
        let mut escaped = std::mem::take(&mut self.scratch);
        escaped.clear();
        self.escape_into(text, &mut escaped);
        self.guarded(&escaped);
        self.scratch = escaped;
    }

    /// Writes escaped text in which no line starts a request.
    fn guarded(&mut self, escaped: &str) {
        if escaped.starts_with('.') || escaped.starts_with("T}") {
            self.at_line_start("\\&");
        }
        if escaped.contains("\n.") {
            self.put(&escaped.replace("\n.", "\n\\&."));
        } else {
            self.put(escaped);
        }
    }

    pub(super) fn escape(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        self.escape_into(text, &mut out);
        out
    }

    pub(super) fn escape_into(&self, text: &str, out: &mut String) {
        let mut copied = 0;
        for (pos, byte) in text.bytes().enumerate() {
            if plain(byte) || (0x80..0xc0).contains(&byte) {
                continue;
            }
            let (clean, tail) = (text.at(copied..pos), text.at(pos..));
            if let Some(ch) = tail.chars().next()
                && let Some(escaped) = self.escaped(ch)
            {
                out.push_str(clean);
                out.push_str(escaped);
                copied = pos + ch.len_utf8();
            }
        }
        out.push_str(text.at(copied..));
    }

    fn escaped(&self, ch: char) -> Option<&'static str> {
        Some(match ch {
            '\\' => "\\(rs",
            '\'' => "\\(aq",
            '"' => "\\(dq",
            '‘' => "\\(oq",
            '’' => "\\(cq",
            '“' => "\\(lq",
            '”' => "\\(rq",
            '–' => "\\(en",
            '—' => "\\(em",
            '…' => "\\&...",
            '`' => "\\(ga",
            '~' => "\\(ti",
            '^' => "\\(ha",
            '\u{a0}' => "\\ ",
            '-' if self.format == Format::Man => "\\-",
            'ä' if self.options.prefer_ascii => "\\(:a",
            'é' if self.options.prefer_ascii => "\\('e",
            'ı' if self.options.prefer_ascii => "\\(.i",
            'å' if self.options.prefer_ascii => "\\(oa",
            'ö' if self.options.prefer_ascii => "\\(:o",
            'ü' if self.options.prefer_ascii => "\\(:u",
            'ß' if self.options.prefer_ascii => "\\(ss",
            'α' if self.options.prefer_ascii => "\\(*a",
            '@' => "\\(at",
            _ => return None,
        })
    }

    pub(super) fn text(&mut self, text: &[Inline], breaks: Breaks) -> Result<()> {
        let outer = std::mem::replace(&mut self.breaks, breaks);
        self.sentence_end = false;
        self.inline_list(text, breaks == Breaks::None)?;
        self.flush_notes()?;
        self.breaks = outer;
        Ok(())
    }

    pub(super) fn flush_notes(&mut self) -> Result<()> {
        if self.waiting_notes.is_empty() {
            return Ok(());
        }
        let notes = std::mem::take(&mut self.waiting_notes);
        for note in notes {
            self.cr();
            let start = self.out.mark();
            self.put(".FS");
            if let Some((first, rest)) = note.split_first() {
                self.below(start, |out| out.bare_block(first))?;
                self.blocks(rest, start)?;
            }
            self.line(start, ".FE");
            self.cr();
        }
        self.sentence_end = false;
        Ok(())
    }

    fn inlines(&mut self, text: &[Inline]) -> Result<()> {
        self.inline_list(text, false)
    }

    fn inline_list(&mut self, text: &[Inline], flat: bool) -> Result<()> {
        self.enter()?;
        let man = self.format == Format::Man;
        for inline in text {
            match inline {
                Inline::Str(text) if text.is_empty() => {}
                Inline::Str(text) => {
                    self.sentence_end = ends_sentence(text);
                    if self.small_caps {
                        let text = self.small_caps_text(text);
                        self.guarded(&text);
                    } else {
                        self.string(text);
                    }
                }
                Inline::LineBreak if !flat => {
                    self.sentence_end = false;
                    self.cr();
                    self.put(".br");
                    self.cr();
                }
                Inline::Space | Inline::SoftBreak | Inline::LineBreak => {
                    if !self.waiting_notes.is_empty() {
                        self.flush_notes()?;
                    } else if self.breaks == Breaks::Sentences && self.sentence_end
                        || !(man || flat)
                            && self.options.wrap_text == WrapOption::WrapPreserve
                            && matches!(inline, Inline::SoftBreak)
                    {
                        self.cr();
                    } else {
                        if man {
                            self.at_line_start("\\");
                        }
                        self.space();
                    }
                    self.sentence_end = false;
                }
                Inline::Emph(value) | Inline::Underline(value) => {
                    self.styled(Font::ITALIC, value)?;
                }
                Inline::Strong(value) => self.styled(Font::BOLD, value)?,
                Inline::Code(b) => {
                    let (attr, value) = &**b;
                    let code = (!man).then(|| self.highlighted(attr, value)).flatten();
                    self.switch(Font::CODE);
                    match code {
                        Some(code) => self.guarded(&code),
                        None => self.string(value),
                    }
                    self.switch(Font::CODE);
                }
                Inline::SmallCaps(value) => {
                    let outer = self.small_caps;
                    self.small_caps = !man && !outer;
                    self.inlines(value)?;
                    self.small_caps = outer;
                }
                Inline::Span(b) => self.inlines(&b.1)?,
                Inline::Cite(b) => self.inlines(&b.1)?,
                Inline::Quoted(QuoteType::SingleQuote, value) => {
                    self.wrapped("`", value, "'")?;
                }
                Inline::Quoted(QuoteType::DoubleQuote, value) => {
                    self.wrapped("\\(lq", value, "\\(rq")?;
                }
                Inline::Strikeout(value) => {
                    if man {
                        self.wrapped("[STRIKEOUT:", value, "]")?;
                    } else {
                        self.wrapped("\\m[strikecolor]", value, "\\m[]")?;
                    }
                }
                Inline::Superscript(value) if man => self.wrapped("^", value, "^")?,
                Inline::Superscript(value) => self.wrapped("\\*{", value, "\\*}")?,
                Inline::Subscript(value) if man => self.wrapped("~", value, "~")?,
                Inline::Subscript(value) => self.wrapped("\\*<", value, "\\*>")?,
                Inline::Math(kind, tex) => self.math(*kind, tex)?,
                Inline::RawInline(b) => {
                    if b.0 == self.format.name() {
                        self.mark(&b.1);
                    }
                }
                Inline::Link(b) => self.link(b)?,
                Inline::Image(b) => self.image(b)?,
                Inline::Note(blocks) => {
                    if self.inline_context == InlineContext::Toc {
                        continue;
                    }
                    self.check_nesting(blocks)?;
                    let notes = if man {
                        &mut self.notes
                    } else {
                        &mut self.waiting_notes
                    };
                    notes.push(blocks.clone());
                    let number = weavon_data::wrap_u64("[", self.notes.len() as u64, "]");
                    self.mark(if man { &number } else { "\\**" });
                }
            }
        }
        self.level -= 1;
        Ok(())
    }

    fn mark(&mut self, text: &str) {
        self.sentence_end = ends_sentence(text);
        self.put(text);
    }

    fn wrapped(&mut self, open: &str, value: &[Inline], close: &str) -> Result<()> {
        self.mark(open);
        self.inlines(value)?;
        self.mark(close);
        Ok(())
    }

    fn styled(&mut self, style: Font, value: &[Inline]) -> Result<()> {
        self.switch(style);
        self.inlines(value)?;
        self.switch(style);
        Ok(())
    }

    pub(super) fn switch(&mut self, style: Font) {
        self.font.0 ^= style.0;
        let names = [
            "\\f[R]", "\\f[B]", "\\f[I]", "\\f[BI]", "\\f[CR]", "\\f[CB]", "\\f[CI]", "\\f[CBI]",
        ];
        self.mark(names[usize::from(self.font.0 | self.heading_font.0)]);
    }

    fn math(&mut self, kind: MathType, tex: &Text) -> Result<()> {
        let kind = if self.inline_context == InlineContext::Normal {
            kind
        } else {
            MathType::InlineMath
        };
        let display = kind == MathType::DisplayMath;
        let man = self.format == Format::Man;
        let converted = if man {
            weavon_math::to_inlines(kind, tex, self.limit).map(Equation::Inlines)
        } else {
            weavon_math::to_eqn(kind, tex, self.limit).map(|eq| {
                self.inline_math |= !display;
                Equation::Roff(if display {
                    eq
                } else {
                    weavon_data::concat3("@", &eq, "@")
                })
            })
        };
        let failed = converted.is_err();
        let equation = converted.unwrap_or_else(|err| {
            self.ctx.report(LogMessage::CouldNotConvertTexMath(
                tex.clone(),
                err.detail(tex).into(),
            ));
            let delimiter = if display { "$$" } else { "$" };
            Equation::Roff(self.escape(&weavon_data::concat3(delimiter, tex, delimiter)))
        });
        let (open, close) = match (man, failed) {
            (true, _) => (".RS", ".RE"),
            (false, true) => (".RS 3", ".RE"),
            (false, false) => (".EQ", ".EN"),
        };
        if display {
            self.cr();
        }
        let start = self.out.mark();
        if display {
            self.put(open);
        }
        self.below(start, |out| match &equation {
            Equation::Inlines(text) => out.unwrapped(text, Breaks::Lines),
            Equation::Roff(text) => {
                out.put(text);
                Ok(())
            }
        })?;
        self.sentence_end &= man && !display && !failed;
        if display {
            self.line(start, close);
            if !man && !failed {
                self.cr();
            }
        }
        Ok(())
    }

    fn link(&mut self, link: &(Attr, Vec<Inline>, Target)) -> Result<()> {
        let (_, label, Target { url, .. }) = link;
        if self.inline_context != InlineContext::Normal {
            return self.inline_list(label, self.format == Format::Ms);
        }
        if self.format == Format::Man && super::uri::is_uri(url) {
            self.sentence_end = false;
            self.uri_request(url, |out, target| {
                if matches!(label.as_slice(), [Inline::Str(text)] if text == target) {
                    return Ok(());
                }
                out.inlines(label)
            })?;
            self.sentence_end = false;
            return Ok(());
        }
        if !self.pdf {
            self.inline_list(label, self.format == Format::Ms)?;
            return self.flush_notes();
        }
        let (kind, target) = url
            .strip_prefix('#')
            .map_or(("W", url.as_str()), |id| ("L", id));
        self.put(&weavon_data::concat5(
            "\\c\n.pdfhref ",
            kind,
            " -D \"",
            &target.replace('@', "%40"),
            "\" -A \"\\c\" \\\n -- \"",
        ));
        self.unwrapped(label, Breaks::None)?;
        self.sentence_end = false;
        self.put("\"");
        self.cr();
        self.put("\\&");
        Ok(())
    }

    fn uri_request(
        &mut self,
        url: &str,
        label: impl FnOnce(&mut Self, &str) -> Result<()>,
    ) -> Result<()> {
        let start = self.out.mark();
        let (request, target, end) = match url.strip_prefix("mailto:") {
            Some(address) => ("\\c\n.MT", address, ".ME"),
            None => ("\\c\n.UR", url, ".UE"),
        };
        let gap = if target.is_empty() { "" } else { " " };
        self.put(&weavon_data::concat3(request, gap, target));
        self.below(start, |out| label(out, target))?;
        self.line(start, end);
        self.space();
        self.put("\\c");
        self.cr();
        Ok(())
    }

    fn image(&mut self, image: &(Attr, Vec<Inline>, Target)) -> Result<()> {
        let (_, label, Target { url, .. }) = image;
        if self.inline_context != InlineContext::Normal {
            return self.inline_list(label, self.format == Format::Ms);
        }
        self.sentence_end = false;
        if self.format == Format::Ms {
            self.cr();
            self.put(&weavon_data::concat4(
                "[IMAGE: ",
                &self.escape(&stringify(label)),
                "] \\\" ",
                &self.picture(image),
            ));
            self.cr();
            return Ok(());
        }
        self.put("[IMAGE: ");
        let write_label = |out: &mut Self, _: &str| {
            if label.is_empty() {
                out.put("image");
                return Ok(());
            }
            out.inlines(label)
        };
        if super::uri::is_uri(url) {
            self.uri_request(url, write_label)?;
        } else {
            write_label(self, url)?;
        }
        self.sentence_end = false;
        self.put("]");
        Ok(())
    }

    pub(super) fn picture(&self, image: &(Attr, Vec<Inline>, Target)) -> String {
        let mut out = weavon_data::concat3("\"", &image.2.url, "\"");
        for name in ["width", "height"] {
            let Some(size) = image.0.get(name).and_then(Dimension::parse) else {
                break;
            };
            let points = match size {
                Dimension::Pixel(digits) => {
                    digits.parse().unwrap_or(0.0) * 72.0 / self.options.dpi.max(1) as f64
                }
                Dimension::Length(value, unit) => {
                    value
                        * match unit {
                            Unit::Centimeter => 72.0 / 2.54,
                            Unit::Millimeter => 72.0 / 25.4,
                            Unit::Inch => 72.0,
                            Unit::Point => 1.0,
                            Unit::Pica => 12.0,
                            Unit::Em => 12.375,
                            Unit::Percent => 0.0,
                        }
                }
            };
            let points = weavon_data::i64_str(points as i64);
            weavon_data::push3(&mut out, " \"", &points, "p\"");
        }
        out
    }

    fn small_caps_text(&self, text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while !rest.is_empty() {
            let lower = rest.starts_with(char::is_lowercase);
            let end = rest
                .find(|ch: char| ch.is_lowercase() != lower)
                .unwrap_or(rest.len());
            let (run, tail) = rest.split_at(end);
            if lower {
                out.push_str("\\s-2");
                out.push_str(&self.escape(&run.to_uppercase()));
                out.push_str("\\s0");
            } else {
                out.push_str(&self.escape(run));
            }
            rest = tail;
        }
        out
    }
}

enum Equation {
    Inlines(Vec<Inline>),
    Roff(String),
}

pub(super) fn strip_man_macros(inlines: &[Inline], limit: usize) -> Result<Vec<Inline>> {
    map_inlines(
        inlines,
        limit.saturating_add(1),
        &mut |inline| match inline {
            Inline::Link(b) | Inline::Image(b) => Inline::span(Attr::default(), b.1),
            Inline::Math(MathType::DisplayMath, tex) => Inline::Math(MathType::InlineMath, tex),
            Inline::LineBreak => Inline::Space,
            other => other,
        },
    )
}

pub(super) fn extract_ms_term_notes(
    inlines: &[Inline],
    limit: usize,
) -> Result<(Vec<Inline>, Vec<Vec<Block>>)> {
    let mut notes = Vec::new();
    let cleaned = map_inlines(
        inlines,
        limit.saturating_add(1),
        &mut |inline| match inline {
            Inline::Note(blocks) => {
                notes.push(blocks);
                Inline::raw_inline(
                    weavon_ast::Format::new("ms"),
                    weavon_data::wrap_u64("\\*[pandoc*fn", notes.len() as u64, "]").into(),
                )
            }
            other => other,
        },
    )?;
    Ok((cleaned, notes))
}

fn map_inlines(
    inlines: &[Inline],
    remaining: usize,
    transform: &mut impl FnMut(Inline) -> Inline,
) -> Result<Vec<Inline>> {
    let Some(next) = remaining.checked_sub(1) else {
        return Err(super::too_deep());
    };
    let mut out = Vec::with_capacity(inlines.len());
    for inline in inlines {
        let mapped = match inline {
            Inline::Emph(v) => Inline::Emph(map_inlines(v, next, transform)?),
            Inline::Underline(v) => Inline::Underline(map_inlines(v, next, transform)?),
            Inline::Strong(v) => Inline::Strong(map_inlines(v, next, transform)?),
            Inline::Strikeout(v) => Inline::Strikeout(map_inlines(v, next, transform)?),
            Inline::Superscript(v) => Inline::Superscript(map_inlines(v, next, transform)?),
            Inline::Subscript(v) => Inline::Subscript(map_inlines(v, next, transform)?),
            Inline::SmallCaps(v) => Inline::SmallCaps(map_inlines(v, next, transform)?),
            Inline::Quoted(q, v) => Inline::Quoted(*q, map_inlines(v, next, transform)?),
            Inline::Span(b) => Inline::span(b.0.clone(), map_inlines(&b.1, next, transform)?),
            Inline::Cite(b) => Inline::cite(b.0.clone(), map_inlines(&b.1, next, transform)?),
            Inline::Link(b) => Inline::link(
                b.0.clone(),
                map_inlines(&b.1, next, transform)?,
                b.2.clone(),
            ),
            Inline::Image(b) => Inline::image(
                b.0.clone(),
                map_inlines(&b.1, next, transform)?,
                b.2.clone(),
            ),
            Inline::Note(blocks) => Inline::Note(map_blocks(blocks, next, transform)?),
            other => other.clone(),
        };
        out.push(transform(mapped));
    }
    Ok(out)
}

fn map_blocks(
    blocks: &[Block],
    remaining: usize,
    transform: &mut impl FnMut(Inline) -> Inline,
) -> Result<Vec<Block>> {
    let Some(next) = remaining.checked_sub(1) else {
        return Err(super::too_deep());
    };
    let mut out = Vec::with_capacity(blocks.len());
    for block in blocks {
        out.push(match block {
            Block::Plain(v) => Block::Plain(map_inlines(v, next, transform)?),
            Block::Para(v) => Block::Para(map_inlines(v, next, transform)?),
            Block::LineBlock(lines) => Block::LineBlock(
                lines
                    .iter()
                    .map(|l| map_inlines(l, next, transform))
                    .collect::<Result<Vec<_>>>()?,
            ),
            Block::BlockQuote(bs) => Block::BlockQuote(map_blocks(bs, next, transform)?),
            Block::Div(b) => Block::div(b.0.clone(), map_blocks(&b.1, next, transform)?),
            Block::Header(b) => {
                Block::header(b.0, b.1.clone(), map_inlines(&b.2, next, transform)?)
            }
            Block::BulletList(items) => Block::BulletList(
                items
                    .iter()
                    .map(|it| map_blocks(it, next, transform))
                    .collect::<Result<Vec<_>>>()?,
            ),
            Block::OrderedList(b) => Block::ordered_list(
                b.0,
                b.1.iter()
                    .map(|it| map_blocks(it, next, transform))
                    .collect::<Result<Vec<_>>>()?,
            ),
            Block::DefinitionList(items) => Block::DefinitionList(
                items
                    .iter()
                    .map(|(t, defs)| {
                        Ok((
                            map_inlines(t, next, transform)?,
                            defs.iter()
                                .map(|d| map_blocks(d, next, transform))
                                .collect::<Result<Vec<_>>>()?,
                        ))
                    })
                    .collect::<Result<Vec<_>>>()?,
            ),
            Block::Figure(b) => {
                let mut caption = b.1.clone();
                if let Some(short) = &mut caption.short {
                    *short = map_inlines(short, next, transform)?;
                }
                caption.long = map_blocks(&caption.long, next, transform)?;
                Block::figure(b.0.clone(), caption, map_blocks(&b.2, next, transform)?)
            }
            Block::Table(table) => {
                let mut cloned = (**table).clone();
                if let Some(short) = &mut cloned.caption.short {
                    *short = map_inlines(short, next, transform)?;
                }
                cloned.caption.long = map_blocks(&cloned.caption.long, next, transform)?;
                for row in &mut cloned.head.rows {
                    for cell in &mut row.cells {
                        cell.content = map_blocks(&cell.content, next, transform)?;
                    }
                }
                for body in &mut cloned.bodies {
                    for row in body.head.iter_mut().chain(&mut body.body) {
                        for cell in &mut row.cells {
                            cell.content = map_blocks(&cell.content, next, transform)?;
                        }
                    }
                }
                for row in &mut cloned.foot.rows {
                    for cell in &mut row.cells {
                        cell.content = map_blocks(&cell.content, next, transform)?;
                    }
                }
                Block::Table(Box::new(cloned))
            }
            other => other.clone(),
        });
    }
    Ok(out)
}

/// Returns `true` for printable ASCII that no format escapes.
fn plain(byte: u8) -> bool {
    matches!(byte, b' '..=b'~')
        && !matches!(
            byte,
            b'\\' | b'\'' | b'"' | b'`' | b'~' | b'^' | b'-' | b'@'
        )
}

fn ends_sentence(text: &str) -> bool {
    let text = text.strip_suffix([')', ']']).unwrap_or(text);
    if !text.ends_with(['.', '?', '!', '…']) {
        return false;
    }
    let mut chars = text.chars();
    let initial = chars.next().is_some_and(char::is_uppercase) && chars.as_str() == ".";
    !initial
}
