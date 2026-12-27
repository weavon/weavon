use weavon_ast::{Attr, Inline, Target};
use weavon_plugin_kit::doc::{push_long_text, push_words, trim_end};
use weavon_plugin_kit::text::skip_chars;
use weavon_plugin_kit::work::{append, check_fuel, push, push_text};
use weavon_plugin_sdk::{Failure, fueled};

use crate::Kept;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Script {
    #[default]
    Baseline,
    Superscript,
    Subscript,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Style {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) underline: bool,
    pub(crate) strike: bool,
    pub(crate) script: Script,
}

impl Style {
    fn wrap(self, inner: Vec<Inline>) -> Vec<Inline> {
        let script = match self.script {
            Script::Baseline => None,
            Script::Superscript => Some(Inline::Superscript as fn(Vec<Inline>) -> Inline),
            Script::Subscript => Some(Inline::Subscript as fn(Vec<Inline>) -> Inline),
        };
        let wrappers = [
            script,
            self.underline.then_some(Inline::Underline as _),
            self.italic.then_some(Inline::Emph as _),
            self.bold.then_some(Inline::Strong as _),
            self.strike.then_some(Inline::Strikeout as _),
        ];
        wrappers
            .into_iter()
            .flatten()
            .fold(inner, |inlines, wrap| vec![wrap(inlines)])
    }
}

#[derive(Debug, Default)]
struct Field {
    url: Option<String>,
    inlines: Vec<Inline>,
}

#[derive(Debug, Default)]
pub(crate) struct Line {
    inlines: Vec<Inline>,
    fields: Vec<Field>,
    text: String,
    style: Style,
}

impl Line {
    fn out(&mut self) -> &mut Vec<Inline> {
        match self.fields.last_mut() {
            Some(field) => &mut field.inlines,
            None => &mut self.inlines,
        }
    }

    fn flush(&mut self) -> Result<(), Failure> {
        if self.text.is_empty() {
            return Ok(());
        }
        let text = std::mem::take(&mut self.text);
        let style = self.style;
        if style == Style::default() {
            return push_long_text(self.out(), &text);
        }
        let mut inner = Vec::new();
        push_long_text(&mut inner, &text)?;
        push_wrapped(self.out(), inner, text.starts_with([' ', '\t']), |inner| {
            style.wrap(inner)
        });
        Ok(())
    }

    pub(crate) fn text(&mut self, style: Style) -> Result<&mut String, Failure> {
        if self.style != style {
            self.flush()?;
            self.style = style;
        }
        Ok(&mut self.text)
    }

    pub(crate) fn push(&mut self, text: &str, style: Style) -> Result<(), Failure> {
        push_text(self.text(style)?, text)
    }

    pub(crate) fn push_ruby(&mut self, reading: &str, style: Style) -> Result<(), Failure> {
        if reading.is_empty() {
            return Ok(());
        }
        let mut parts = ["(", reading, ")"].into_iter();
        parts.try_for_each(|part| self.push(part, style))
    }

    pub(crate) fn inline(&mut self, inline: Inline) -> Result<(), Failure> {
        let inline = Kept::new(inline);
        self.flush()?;
        let out = self.out();
        if *inline == Inline::LineBreak {
            trim_end(out);
        }
        push(out, Kept::into_inner(inline))
    }

    pub(crate) fn open_field(&mut self, url: Option<String>) -> Result<(), Failure> {
        self.flush()?;
        self.fields.push(Field {
            url,
            inlines: Vec::new(),
        });
        Ok(())
    }

    pub(crate) fn close_field(&mut self) -> Result<(), Failure> {
        self.flush()?;
        let Some(Field { url, inlines }) = self.fields.pop() else {
            return Ok(());
        };
        match url {
            None => append(self.out(), inlines)?,
            Some(url) => push_wrapped(self.out(), inlines, false, |inner| {
                let target = Target {
                    url: url.into(),
                    title: "".into(),
                };
                vec![Inline::link(Attr::default(), inner, target)]
            }),
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<Vec<Inline>, Failure> {
        let mut line = Kept::new(self);
        while !line.fields.is_empty() {
            line.close_field()?;
        }
        line.flush()?;
        let mut inlines = Kept::new(Kept::into_inner(line).inlines);
        trim_end(&mut inlines);
        let is_blank = fueled(inlines.iter()).all(is_blank);
        check_fuel(0)?;
        if is_blank {
            inlines.clear();
        }
        Ok(Kept::into_inner(inlines))
    }
}

fn is_blank(inline: &Inline) -> bool {
    match inline {
        Inline::Str(text) => skip_chars(text, char::is_whitespace).is_empty(),
        Inline::Space | Inline::LineBreak => true,
        _ => false,
    }
}

fn push_wrapped(
    out: &mut Vec<Inline>,
    mut inner: Vec<Inline>,
    leading_space: bool,
    wrap: impl FnOnce(Vec<Inline>) -> Vec<Inline>,
) {
    let trailing_space = matches!(inner.last(), Some(Inline::Space));
    trim_end(&mut inner);
    if leading_space {
        push_words(out, " ");
    }
    if !inner.is_empty() {
        // A failure stops the run, so no caller has to know it.
        let _ = append(out, wrap(inner));
    }
    if trailing_space {
        push_words(out, " ");
    }
}
