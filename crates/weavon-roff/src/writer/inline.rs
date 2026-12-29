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
            let Some(ch) = tail.chars().next() else {
                continue;
            };
            if let Some(escaped) = self.escaped(ch) {
                out.push_str(clean);
                out.push_str(escaped);
            } else if self.options.prefer_ascii && !ch.is_ascii() {
                out.push_str(clean);
                super::glyphs::escape_glyph(ch, out);
            } else {
                continue;
            }
            copied = pos + ch.len_utf8();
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
                below!(self, start, self.bare_block(first))?;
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

    #[inline(never)]
    fn mark(&mut self, text: &str) {
        self.sentence_end = ends_sentence(text);
        self.put(text);
    }

    #[inline(never)]
    fn wrapped(&mut self, open: &str, value: &[Inline], close: &str) -> Result<()> {
        self.mark(open);
        self.inlines(value)?;
        self.mark(close);
        Ok(())
    }

    #[inline(never)]
    fn styled(&mut self, style: Font, value: &[Inline]) -> Result<()> {
        self.switch(style);
        self.inlines(value)?;
        self.switch(style);
        Ok(())
    }

    #[inline(never)]
    pub(super) fn switch(&mut self, style: Font) {
        self.font.0 ^= style.0;
        let name = "\\f[R]\0\\f[B]\0\\f[I]\0\\f[BI]\0\\f[CR]\0\\f[CB]\0\\f[CI]\0\\f[CBI]"
            .split('\0')
            .nth(usize::from(self.font.0 | self.heading_font.0))
            .unwrap_or("\\f[R]");
        self.mark(name);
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
        below!(
            self,
            start,
            match &equation {
                Equation::Inlines(text) => self.unwrapped(text, Breaks::Lines),
                Equation::Roff(text) => {
                    self.put(text);
                    Ok(())
                }
            }
        )?;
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
            let (start, target, end) = self.open_uri(url);
            if !matches!(label.as_slice(), [Inline::Str(text)] if text == target) {
                below!(self, start, self.inlines(label))?;
            }
            self.close_uri(start, end);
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

    #[inline(never)]
    fn open_uri<'u>(&mut self, url: &'u str) -> (weavon_layout::Mark, &'u str, &'static str) {
        let start = self.out.mark();
        let (request, target, end) = match url.strip_prefix("mailto:") {
            Some(address) => ("\\c\n.MT", address, ".ME"),
            None => ("\\c\n.UR", url, ".UE"),
        };
        let gap = if target.is_empty() { "" } else { " " };
        self.put(&weavon_data::concat3(request, gap, target));
        (start, target, end)
    }

    #[inline(never)]
    fn close_uri(&mut self, start: weavon_layout::Mark, end: &str) {
        self.line(start, end);
        self.space();
        self.put("\\c");
        self.cr();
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
        if super::uri::is_uri(url) {
            let (start, _, end) = self.open_uri(url);
            below!(
                self,
                start,
                if label.is_empty() {
                    self.put("image");
                    Ok(())
                } else {
                    self.inlines(label)
                }
            )?;
            self.close_uri(start, end);
        } else if label.is_empty() {
            self.put("image");
        } else {
            self.inlines(label)?;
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
                    weavon_data::parse_f64(&digits).unwrap_or(0.0) * 72.0
                        / self.options.dpi.max(1) as f64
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
    super::depth::check_inline_nesting(inlines, limit)?;
    let mut out = inlines.to_vec();
    weavon_ast::walk::walk_inlines_mut(&mut out, |inline| match inline {
        Inline::Link(b) | Inline::Image(b) => {
            *inline = Inline::span(Attr::default(), std::mem::take(&mut b.1));
        }
        Inline::Math(kind @ MathType::DisplayMath, _) => *kind = MathType::InlineMath,
        Inline::LineBreak => *inline = Inline::Space,
        _ => {}
    });
    Ok(out)
}

pub(super) fn extract_ms_term_notes(
    inlines: &[Inline],
    limit: usize,
) -> Result<(Vec<Inline>, Vec<Vec<Block>>)> {
    super::depth::check_inline_nesting(inlines, limit)?;
    let mut out = inlines.to_vec();
    let mut notes = Vec::new();
    weavon_ast::walk::walk_inlines_mut(&mut out, |inline| {
        if let Inline::Note(blocks) = inline {
            notes.push(std::mem::take(blocks));
            *inline = Inline::raw_inline(
                weavon_ast::Format::new("ms"),
                weavon_data::wrap_u64("\\*[pandoc*fn", notes.len() as u64, "]").into(),
            );
        }
    });
    Ok((out, notes))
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
