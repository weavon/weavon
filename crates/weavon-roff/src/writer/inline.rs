use crate::CrateResult as Result;
use std::borrow::Cow;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Inline, MathType, QuoteType, Target, Text};
use weavon_core::shared::{Dimension, Unit, stringify};
use weavon_core::{LogMessage, WrapOption};
use weavon_layout::{Doc, after_break, cr, literal, nowrap, space};

use super::{Format, Renderer, enclosed};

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
    pub(super) fn string(&self, text: &str) -> Doc {
        guarded(&self.escape(text))
    }

    pub(super) fn escape<'t>(&self, text: &'t str) -> Cow<'t, str> {
        let Some(start) = text.find(|ch| self.escaped(ch).is_some()) else {
            return Cow::Borrowed(text);
        };
        let mut out = String::with_capacity(text.len());
        out.push_str(text.at(..start));
        for ch in text.at(start..).chars() {
            match self.escaped(ch) {
                Some(escaped) => out.push_str(escaped),
                None => out.push(ch),
            }
        }
        Cow::Owned(out)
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

    pub(super) fn text(&mut self, text: &[Inline], breaks: Breaks) -> Result<Doc> {
        let outer = std::mem::replace(&mut self.breaks, breaks);
        self.sentence_end = false;
        let mut out = self.inline_list(text, breaks == Breaks::None)?;
        self.flush_notes(&mut out)?;
        self.breaks = outer;
        Ok(out)
    }

    fn flush_notes(&mut self, out: &mut Doc) -> Result<()> {
        if self.waiting_notes.is_empty() {
            return Ok(());
        }
        let mut notes = std::mem::take(&mut self.waiting_notes);
        while let Some(note) = notes.pop() {
            let mut body = Doc::default();
            if let Some((first, rest)) = note.split_first() {
                body = self.bare_block(first)?.above(self.block_doc(rest)?);
            }
            *out += cr() + enclosed(literal(".FS"), body, ".FE") + cr();
        }
        self.sentence_end = false;
        Ok(())
    }

    fn inlines(&mut self, text: &[Inline]) -> Result<Doc> {
        self.inline_list(text, false)
    }

    fn inline_list(&mut self, text: &[Inline], flat: bool) -> Result<Doc> {
        self.enter()?;
        let man = self.format == Format::Man;
        let mut out = Doc::default();
        for inline in text {
            match inline {
                Inline::Str(text) if text.is_empty() => {}
                Inline::Str(text) => {
                    self.sentence_end = ends_sentence(text);
                    out += if self.small_caps {
                        guarded(&self.small_caps_text(text))
                    } else {
                        self.string(text)
                    };
                }
                Inline::LineBreak if !flat => {
                    self.sentence_end = false;
                    out += cr() + literal(if man { ".PD 0\n.P\n.PD" } else { ".br" }) + cr();
                }
                Inline::Space | Inline::SoftBreak | Inline::LineBreak => {
                    if !self.waiting_notes.is_empty() {
                        self.flush_notes(&mut out)?;
                    } else if self.breaks == Breaks::Sentences && self.sentence_end
                        || !(man || flat)
                            && self.options.wrap_text == WrapOption::WrapPreserve
                            && matches!(inline, Inline::SoftBreak)
                    {
                        out += cr();
                    } else {
                        if man {
                            out += after_break("\\");
                        }
                        out += space();
                    }
                    self.sentence_end = false;
                }
                Inline::Emph(value) | Inline::Underline(value) => {
                    out += self.styled(Font::ITALIC, value)?;
                }
                Inline::Strong(value) => out += self.styled(Font::BOLD, value)?,
                Inline::Code(b) => {
                    let (attr, value) = &**b;
                    let code = (!man).then(|| self.highlighted(attr, value)).flatten();
                    let code = code.map_or_else(|| self.escape(value), Cow::Owned);
                    let code = guarded(&code);
                    out += self.switch(Font::CODE) + code + self.switch(Font::CODE);
                }
                Inline::SmallCaps(value) => {
                    let outer = self.small_caps;
                    self.small_caps = !man && !outer;
                    out += self.inlines(value)?;
                    self.small_caps = outer;
                }
                Inline::Span(b) => out += self.inlines(&b.1)?,
                Inline::Cite(b) => out += self.inlines(&b.1)?,
                Inline::Quoted(QuoteType::SingleQuote, value) => {
                    out += self.wrapped("`", value, "'")?;
                }
                Inline::Quoted(QuoteType::DoubleQuote, value) => {
                    out += self.wrapped("\\(lq", value, "\\(rq")?;
                }
                Inline::Strikeout(value) => {
                    out += if man {
                        self.wrapped("[STRIKEOUT:", value, "]")?
                    } else {
                        self.wrapped("\\m[strikecolor]", value, "\\m[]")?
                    };
                }
                Inline::Superscript(value) if man => out += self.wrapped("^", value, "^")?,
                Inline::Superscript(value) => out += self.wrapped("\\*{", value, "\\*}")?,
                Inline::Subscript(value) if man => out += self.wrapped("~", value, "~")?,
                Inline::Subscript(value) => out += self.wrapped("\\*<", value, "\\*>")?,
                Inline::Math(kind, tex) => out += self.math(*kind, tex)?,
                Inline::RawInline(b) => {
                    if b.0 == self.format.name() {
                        out += self.mark(&b.1);
                    }
                }
                Inline::Link(b) => out += self.link(b)?,
                Inline::Image(b) => out += self.image(b)?,
                Inline::Note(blocks) => {
                    self.check_nesting(blocks)?;
                    let notes = if man {
                        &mut self.notes
                    } else {
                        &mut self.waiting_notes
                    };
                    notes.push(blocks.clone());
                    let number = weavon_data::wrap_u64("[", self.notes.len() as u64, "]");
                    out += self.mark(if man { &number } else { "\\**" });
                }
            }
        }
        self.level -= 1;
        Ok(out)
    }

    fn mark(&mut self, text: &str) -> Doc {
        self.sentence_end = ends_sentence(text);
        literal(text)
    }

    fn wrapped(&mut self, open: &str, value: &[Inline], close: &str) -> Result<Doc> {
        Ok(self.mark(open) + self.inlines(value)? + self.mark(close))
    }

    fn styled(&mut self, style: Font, value: &[Inline]) -> Result<Doc> {
        Ok(self.switch(style) + self.inlines(value)? + self.switch(style))
    }

    pub(super) fn switch(&mut self, style: Font) -> Doc {
        self.font.0 ^= style.0;
        let names = ["R", "B", "I", "BI", "CR", "CB", "CI", "CBI"];
        let name = names[usize::from(self.font.0 | self.heading_font.0)];
        self.mark(&weavon_data::concat3("\\f[", name, "]"))
    }

    fn math(&mut self, kind: MathType, tex: &Text) -> Result<Doc> {
        let display = kind == MathType::DisplayMath;
        let man = self.format == Format::Man;
        let converted = if man {
            weavon_math::to_inlines(kind, tex, self.limit)
                .map(|eq| self.text(&eq, Breaks::Lines).map(nowrap))
        } else {
            weavon_math::to_eqn(kind, tex, self.limit).map(|eq| {
                self.inline_math |= !display;
                Ok(literal(if display {
                    eq
                } else {
                    weavon_data::concat3("@", &eq, "@")
                }))
            })
        };
        let failed = converted.is_err();
        self.sentence_end &= man && !display && !failed;
        let eq = match converted {
            Ok(eq) => eq?,
            Err(err) => {
                self.ctx.report(LogMessage::CouldNotConvertTexMath(
                    tex.clone(),
                    err.detail(tex).into(),
                ));
                let delimiter = if display { "$$" } else { "$" };
                literal(self.escape(&weavon_data::concat3(delimiter, tex, delimiter)))
            }
        };
        Ok(if !display {
            eq
        } else if man {
            cr() + enclosed(literal(".RS"), eq, ".RE")
        } else if failed {
            cr() + enclosed(literal(".RS 3"), eq, ".RE")
        } else {
            cr() + enclosed(literal(".EQ"), eq, ".EN") + cr()
        })
    }

    fn link(&mut self, link: &(Attr, Vec<Inline>, Target)) -> Result<Doc> {
        let (_, label, Target { url, .. }) = link;
        if self.format == Format::Man && super::uri::is_uri(url) {
            let target = url.strip_prefix("mailto:").unwrap_or(url);
            let label = if matches!(label.as_slice(), [Inline::Str(text)] if text == target) {
                Doc::default()
            } else {
                self.sentence_end = false;
                self.inlines(label)?
            };
            self.sentence_end = false;
            return Ok(man_link(url, label));
        }
        if !self.pdf {
            let mut label = self.inline_list(label, self.format == Format::Ms)?;
            self.flush_notes(&mut label)?;
            return Ok(label);
        }
        let (kind, target) = url
            .strip_prefix('#')
            .map_or(("W", url.as_str()), |id| ("L", id));
        let request = weavon_data::concat5(
            "\\c\n.pdfhref ",
            kind,
            " -D \"",
            &target.replace('@', "%40"),
            "\" -A \"\\c\" \\\n -- \"",
        );
        let label = nowrap(self.text(label, Breaks::None)?);
        self.sentence_end = false;
        Ok(literal(request) + label + literal("\"") + cr() + literal("\\&"))
    }

    fn image(&mut self, image: &(Attr, Vec<Inline>, Target)) -> Result<Doc> {
        let (_, label, Target { url, .. }) = image;
        self.sentence_end = false;
        if self.format == Format::Ms {
            return Ok(cr()
                + literal(weavon_data::concat4(
                    "[IMAGE: ",
                    &self.escape(&stringify(label)),
                    "] \\\" ",
                    &self.picture(image),
                ))
                + cr());
        }
        let mut label = if label.is_empty() {
            literal("image")
        } else {
            self.inlines(label)?
        };
        self.sentence_end = false;
        if super::uri::is_uri(url) {
            label = man_link(url, label);
        }
        Ok(literal("[IMAGE: ") + label + literal("]"))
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

/// Makes a document from escaped text in which no line starts a request.
fn guarded(escaped: &str) -> Doc {
    let text = literal(escaped.replace("\n.", "\n\\&."));
    if escaped.starts_with('.') {
        after_break("\\&") + text
    } else {
        text
    }
}

fn ends_sentence(text: &str) -> bool {
    let text = text.strip_suffix([')', ']']).unwrap_or(text);
    let mut chars = text.chars();
    let initial = chars.next().is_some_and(char::is_uppercase) && chars.as_str() == ".";
    text.ends_with(['.', '?', '!', '…']) && !initial
}

fn man_link(url: &str, label: Doc) -> Doc {
    let (start, end, target) = match url.strip_prefix("mailto:") {
        Some(address) => ("\\c\n.MT", ".ME", address),
        None => ("\\c\n.UR", ".UE", url),
    };
    let gap = if target.is_empty() { "" } else { " " };
    let start = literal(weavon_data::concat3(start, gap, target));
    enclosed(start, label, end) + space() + literal("\\c") + cr()
}
