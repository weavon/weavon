use super::*;
use std::num::NonZeroUsize;

const FLUSH_BYTES: usize = 1 << 15;

/// The settings of a line filler.
#[derive(Clone, Copy)]
pub struct FillConfig {
    /// The settings of the inlines.
    pub inline: FastInlineConfig,
    /// The columns of a line, or `usize::MAX` when the lines do not wrap.
    pub limit: usize,
}

pub(super) struct Fill<'a> {
    buf: &'a mut String,
    cfg: FillConfig,
    line: Line,
    last_line_columns: usize,
}

#[derive(Clone, Copy, Default)]
struct Line {
    column_origin: usize,
    last_space: Option<NonZeroUsize>,
    zero_width_bytes_after_space: usize,
}

impl Line {
    fn columns(self, end: usize) -> usize {
        end - self.column_origin - self.zero_width_bytes_after_space
    }

    fn ends_with_space(self, end: usize) -> bool {
        self.last_space.is_some_and(|space| space.get() + 1 == end)
    }

    #[inline(always)]
    fn break_when_too_long(&mut self, buf: &mut String, limit: usize) {
        if let Some(space) = self.last_space
            && self.columns(buf.len()) > limit
        {
            let space = space.get();
            buf.replace_range(space..=space, "\n");
            self.column_origin = space + 1;
            self.last_space = None;
        }
    }

    #[inline(always)]
    fn text(&mut self, buf: &mut String, limit: usize, text: &str) {
        buf.push_str(text);
        self.break_when_too_long(buf, limit);
    }

    fn escaped_text(&mut self, buf: &mut String, cfg: FillConfig, text: &str) -> Option<()> {
        let bytes = text.as_bytes();
        let mut start = 0;
        let mut index = 0;
        while let Some(&byte) = bytes.get(index) {
            let escaped = match byte {
                b'&' => "&amp;",
                b'<' => "&lt;",
                b'>' => "&gt;",
                b' ' if cfg.inline.wraps => return None,
                b' '..=b'~' => {
                    index += 1;
                    continue;
                }
                _ if starts_with_one_column_punctuation(bytes.at(index..)) => {
                    self.zero_width_bytes_after_space += PUNCTUATION_BYTES - 1;
                    index += PUNCTUATION_BYTES;
                    continue;
                }
                _ => return None,
            };
            buf.push_str(text.at(start..index));
            buf.push_str(escaped);
            index += 1;
            start = index;
        }
        self.text(buf, cfg.limit, text.at(start..));
        Some(())
    }

    #[inline(always)]
    fn space(&mut self, buf: &mut String, wraps: bool) {
        if wraps {
            let end = buf.len();
            if end == self.column_origin || self.ends_with_space(end) {
                return;
            }
            self.column_origin += std::mem::take(&mut self.zero_width_bytes_after_space);
            self.last_space = NonZeroUsize::new(end);
        }
        buf.push(' ');
    }

    fn attribute(&mut self, buf: &mut String, cfg: FillConfig, name: &str, value: &str) {
        self.space(buf, cfg.inline.wraps);
        self.text(buf, cfg.limit, name);
        self.text(buf, cfg.limit, value);
        self.text(buf, cfg.limit, "\"");
    }
}

const PUNCTUATION_BYTES: usize = 3;

fn starts_with_one_column_punctuation(bytes: &[u8]) -> bool {
    matches!(bytes, [0xE2, 0x80, 0x90..=0xA7, ..])
}

fn append_inlines(
    buf: &mut String,
    cfg: FillConfig,
    mut line: Line,
    inlines: &[Inline],
    can_nest: bool,
) -> Option<Line> {
    let limit = cfg.limit;
    let wraps = cfg.inline.wraps;
    for inline in inlines {
        match inline {
            Inline::Str(text) if text.is_empty() => {}
            Inline::Str(text) if is_plain_text(text, wraps) => line.text(buf, limit, text),
            Inline::Str(text) => line.escaped_text(buf, cfg, text)?,
            Inline::Space => line.space(buf, wraps),
            Inline::SoftBreak if wraps => line.space(buf, wraps),
            Inline::Code(code) if can_nest && is_plain_code(code) => {
                line.text(buf, limit, "<code>");
                line.text(buf, limit, &code.1);
                line.text(buf, limit, "</code>");
            }
            Inline::Link(link) if can_nest && is_plain_link(link, cfg.inline) => {
                let (attr, content, target) = &**link;
                line.text(buf, limit, "<a");
                line.attribute(buf, cfg, "href=\"", &target.url);
                if let Some(class) = attr.classes.first().filter(|class| !class.is_empty()) {
                    line.attribute(buf, cfg, "class=\"", class);
                }
                if !target.title.is_empty() {
                    line.attribute(buf, cfg, "title=\"", &target.title);
                }
                line.text(buf, limit, ">");
                line = append_inlines(buf, cfg, line, content, false)?;
                line.text(buf, limit, "</a>");
            }
            _ => {
                let (open, close, content) = plain_element(inline).filter(|_| can_nest)?;
                line.text(buf, limit, open);
                line = append_inlines(buf, cfg, line, content, false)?;
                line.text(buf, limit, close);
            }
        }
    }
    Some(line)
}

impl Fill<'_> {
    #[inline(always)]
    pub(super) fn line(&mut self, line: &str) {
        self.buf.push_str(line);
        self.last_line_columns = line.len();
        self.newline();
    }

    fn newline(&mut self) {
        self.buf.push('\n');
        self.line = Line {
            column_origin: self.buf.len(),
            ..Line::default()
        };
    }

    #[inline(always)]
    pub(super) fn open(&mut self, tag: &str) {
        self.line.text(self.buf, self.cfg.limit, tag);
    }

    #[inline(always)]
    pub(super) fn open_with_attribute(&mut self, tag: &str, space: usize) {
        if self.cfg.inline.wraps {
            self.line.last_space = NonZeroUsize::new(self.buf.len() + space);
        }
        self.open(tag);
    }

    #[inline(always)]
    pub(super) fn plain_line(&mut self, open: &str, text: &str, close: &str) -> bool {
        let columns = open.len() + text.len() + close.len();
        let fits = columns <= self.cfg.limit && is_plain_text(text, self.cfg.inline.wraps);
        if fits {
            self.buf.push_str(open);
            self.buf.push_str(text);
            self.buf.push_str(close);
            self.last_line_columns = columns;
            self.newline();
        }
        fits
    }

    #[inline(always)]
    pub(super) fn close(&mut self, tag: &str) {
        self.line.text(self.buf, self.cfg.limit, tag);
        self.end_line();
    }

    pub(super) fn close_inlines(&mut self) {
        if self.line.ends_with_space(self.buf.len()) {
            self.buf.pop();
        }
        self.end_line();
    }

    #[inline(always)]
    fn end_line(&mut self) {
        self.last_line_columns = self.line.columns(self.buf.len());
        self.newline();
    }

    pub(super) fn inlines(&mut self, inlines: &[Inline]) -> bool {
        let line = match inlines {
            [] => None,
            _ => append_inlines(
                self.buf,
                self.cfg,
                self.line,
                inlines,
                self.cfg.inline.can_nest,
            ),
        };
        self.line = line.unwrap_or(self.line);
        line.is_some()
    }
}

/// The start tag and the end tag around items, without attributes. A tag is
/// empty when the caller writes it.
pub type Tags<'a> = (&'a str, &'a str);

/// The items that one call rendered.
pub struct Batch {
    /// The number of items. When it is 0, the output has no change.
    pub done: usize,
    /// `true` when the buffer was full, so that the next item can be simple too.
    pub full: bool,
}

pub(super) fn render_batch<T>(
    out: &mut Sink,
    buf: &mut String,
    (open, close): Tags<'_>,
    items: &[T],
    cfg: FillConfig,
    append: impl Fn(&mut Fill<'_>, &T) -> bool,
) -> Batch {
    buf.clear();
    let mut fill = Fill {
        buf,
        cfg,
        line: Line::default(),
        last_line_columns: 0,
    };
    if !open.is_empty() {
        fill.line(open);
    }
    let mut done = 0;
    let mut end = 0;
    let mut last_line_columns = 0;
    for item in items {
        if end > FLUSH_BYTES || !append(&mut fill, item) {
            break;
        }
        done += 1;
        end = fill.buf.len();
        last_line_columns = fill.last_line_columns;
    }
    let full = end > FLUSH_BYTES;
    if done == 0 {
        return Batch { done, full };
    }
    if done == items.len() && !close.is_empty() {
        buf.push_str(close);
        last_line_columns = close.len();
    } else {
        buf.truncate(end - 1);
    }
    if open.is_empty() {
        out.cr();
    }
    // The contract of `text_ascii_multiline` permits only ASCII, but the sink
    // reads the characters only when it lays the text out again. Then it finds
    // the same columns as `escaped_text`.
    out.text_ascii_multiline(buf, last_line_columns);
    Batch { done, full }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_punctuation_in_escaped_text_takes_one_column() {
        let accepted: Vec<char> = ('\u{80}'..=char::MAX)
            .filter(|c| starts_with_one_column_punctuation(c.to_string().as_bytes()))
            .collect();
        assert_eq!(accepted, ('\u{2010}'..='\u{2027}').collect::<Vec<_>>());
        for c in accepted {
            assert_eq!(c.len_utf8(), PUNCTUATION_BYTES);
            assert_eq!(weavon_layout::real_length(&c.to_string()), 1, "{c:?}");
        }
    }
}
