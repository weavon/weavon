use crate::CrateResult as Result;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Inline, MathType, QuoteType, Target, Text};
use weavon_core::shared::{Dimension, Unit, stringify};
use weavon_core::{LogMessage, WrapOption};
use weavon_layout::Mark;

use super::{Format, Renderer};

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
        if text.bytes().all(plain) && !text.starts_with('.') {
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
        if escaped.starts_with('.') {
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

    fn flush_notes(&mut self) -> Result<()> {
        if self.waiting_notes.is_empty() {
            return Ok(());
        }
        let mut notes = std::mem::take(&mut self.waiting_notes);
        while let Some(note) = notes.pop() {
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
                    self.put(if man { ".PD 0\n.P\n.PD" } else { ".br" });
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
        if self.format == Format::Man && super::uri::is_uri(url) {
            let start = self.open_link(url);
            let target = url.strip_prefix("mailto:").unwrap_or(url);
            if !matches!(label.as_slice(), [Inline::Str(text)] if text == target) {
                self.sentence_end = false;
                self.below(start, |out| out.inlines(label))?;
            }
            self.sentence_end = false;
            self.close_link(url, start);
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

    /// Starts a link request of the man format. The label goes below the
    /// returned mark.
    fn open_link(&mut self, url: &str) -> Mark {
        let start = self.out.mark();
        let (request, target) = match url.strip_prefix("mailto:") {
            Some(address) => ("\\c\n.MT", address),
            None => ("\\c\n.UR", url),
        };
        let gap = if target.is_empty() { "" } else { " " };
        self.put(&weavon_data::concat3(request, gap, target));
        start
    }

    fn close_link(&mut self, url: &str, start: Mark) {
        let mail = url.starts_with("mailto:");
        self.line(start, if mail { ".ME" } else { ".UE" });
        self.space();
        self.put("\\c");
        self.cr();
    }

    fn image(&mut self, image: &(Attr, Vec<Inline>, Target)) -> Result<()> {
        let (_, label, Target { url, .. }) = image;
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
        let write_label = |out: &mut Self| {
            if label.is_empty() {
                out.put("image");
                return Ok(());
            }
            out.inlines(label)
        };
        if super::uri::is_uri(url) {
            let start = self.open_link(url);
            self.below(start, write_label)?;
            self.close_link(url, start);
        } else {
            write_label(self)?;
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
