use super::unexpected::{LESS_INDENTED, starts_item};
use super::{
    END, Fault, NodeId, Parser, Result, Stop, Style, byte_at, ends_token, indentation,
    is_flow_indicator, skip_blanks,
};

struct QuoteState {
    indent: usize,
    start: usize,
    kind: &'static str,
    violation: Option<Fault>,
}

const BAD_ESCAPE: &str = "invalid escape sequence, write \\\\ for a backslash or use single quotes";

impl Parser<'_, '_> {
    pub(super) fn scan_plain(&self, flow: bool) -> (usize, Stop) {
        let bytes = self.rest().as_bytes();
        let mut end = 0;
        let mut stop = Stop::Eol;
        for (i, &b) in bytes.iter().enumerate() {
            crate::steps::add(1);
            stop = match b {
                b'\n' => break,
                b' ' | b'\t' => continue,
                b'#' if end < i => Stop::Comment,
                b':' => {
                    let next = bytes.get(i + 1).copied().unwrap_or(END);
                    if ends_token(next) || (flow && is_flow_indicator(next)) {
                        Stop::Colon
                    } else {
                        Stop::Eol
                    }
                }
                _ if flow && is_flow_indicator(b) => Stop::Flow,
                _ => Stop::Eol,
            };
            if stop != Stop::Eol {
                break;
            }
            end = i + 1;
        }
        (self.pos + end, stop)
    }

    pub(super) fn block_plain(&mut self, parent: isize) -> Result<NodeId> {
        let start = self.pos;
        let (end, mut stop) = self.scan_plain(false);
        let mut text = self.slice(start, end).to_string();
        self.pos = end;
        while stop == Stop::Eol {
            self.skip_spaces();
            if self.peek() != b'\n' {
                break;
            }
            let line_end = self.pos;
            self.pos += 1;
            let mut empty_lines = 0;
            loop {
                let line_start = self.pos;
                self.skip_spaces();
                if self.peek() != b'\n' {
                    self.pos = line_start;
                    break;
                }
                self.pos += 1;
                empty_lines += 1;
            }
            let n = indentation(self.rest());
            self.pos += n;
            let comment = self.peek() == b'#';
            if self.eof() || n as isize <= parent || comment {
                if comment && n as isize > parent {
                    stop = Stop::Comment;
                }
                self.pos = line_end;
                break;
            }
            self.skip_spaces();
            let line_start = self.pos;
            let (end, next_stop) = self.scan_plain(false);
            self.pos = end;
            if next_stop == Stop::Colon {
                self.skip_spaces();
                return Err(self.unexpected_colon());
            }
            fold(&mut text, empty_lines);
            text.push_str(self.slice(line_start, end));
            stop = next_stop;
        }
        if self.finish_line().is_err() {
            return Err(self.unexpected_here());
        }
        if stop == Stop::Comment {
            let line_start = self.pos;
            self.skip_blank_lines();
            let n = indentation(self.rest());
            if !self.eof() && n as isize > parent {
                self.pos += n;
                return Err(self.unexpected_line(Some(&text)));
            }
            self.pos = line_start;
        }
        Ok(self.scalar(start, text, Style::Plain))
    }

    pub(super) fn block_scalar(&mut self, parent: isize) -> Result<NodeId> {
        let start = self.pos;
        let style = if self.peek() == b'|' {
            Style::Literal
        } else {
            Style::Folded
        };
        let mut chomp = None;
        let mut digit = None;
        loop {
            self.bump();
            match self.peek() {
                b'-' if chomp.is_none() => chomp = Some(Chomp::Strip),
                b'+' if chomp.is_none() => chomp = Some(Chomp::Keep),
                b @ b'1'..=b'9' if digit.is_none() => digit = Some(b - b'0'),
                b'0'..=b'9' => {
                    return Err(self.error_here(
                        "the indentation indicator of a block scalar must be from 1 to 9",
                    ));
                }
                _ => break,
            }
        }
        if !ends_token(self.peek()) {
            return Err(self.error(start, "invalid block scalar header"));
        }
        self.skip_spaces();
        if !self.at_comment_or_eol() {
            return Err(self.error_here("the content of a block scalar starts on the next line"));
        }
        let _ = self.finish_line();
        let indent = match digit {
            Some(digit) => (parent.max(0) + isize::from(digit)) as usize,
            None => self.detect_indent(parent)?,
        };
        let mut lines: Vec<&str> = Vec::new();
        while !self.eof() {
            let line = self.line();
            let n = indentation(line);
            if n != line.len() && n < indent {
                break;
            }
            lines.push(line.get(indent..).unwrap_or(""));
            self.pos = (self.pos + line.len() + 1).min(self.text.len());
        }
        let has_text = lines.iter().any(|l| indentation(l) < l.len());
        self.after_block_scalar(start, indent, has_text)?;
        let text = block_text(&lines, style, chomp.unwrap_or(Chomp::Clip));
        Ok(self.scalar(start, text, style))
    }

    /// Checks the first line below a block scalar and its comment lines. Pandoc
    /// refuses it when it is indented more than the line of the header, except
    /// for an item or a key of a collection that the header line opens at its
    /// column, and except for a line at the content indentation below a scalar
    /// with text.
    fn after_block_scalar(&self, header: usize, indent: usize, has_text: bool) -> Result<()> {
        let line_start = self.slice(0, header).rfind('\n').map_or(0, |i| i + 1);
        let header_line = self.slice(line_start, header);
        let mut at = self.pos;
        let mut after_comment = false;
        let mut first_tab = None;
        for line in self.rest().split('\n') {
            let n = indentation(line);
            let text = line.get(n..).unwrap_or("");
            let start = at + n;
            at += line.len() + 1;
            if text.starts_with('#') {
                after_comment = true;
            } else if text.starts_with('\t') {
                let content = skip_blanks(text);
                match content.chars().next() {
                    None | Some('#') => {
                        if !after_comment {
                            first_tab.get_or_insert(start);
                        }
                    }
                    Some(c) if after_comment && first_tab.is_none() => {
                        let pos = start + text.len() - content.len();
                        return Err(self.error(pos, format!("unexpected {c:?}")));
                    }
                    Some(_) => return Err(self.tab_error(first_tab.unwrap_or(start))),
                }
            } else if !text.is_empty() {
                if let Some(pos) = first_tab {
                    return Err(self.tab_error(pos));
                }
                if n <= indentation(header_line)
                    || (has_text && n >= indent)
                    || opens_collection(header_line, n, starts_item(text))
                {
                    return Ok(());
                }
                return Err(self.error(start, LESS_INDENTED));
            }
        }
        Ok(())
    }

    /// Finds the indentation of a block scalar from its first line with text.
    /// Without such a line, the longest line of spaces gives it.
    fn detect_indent(&self, parent: isize) -> Result<usize> {
        let minimum = (parent + 1).max(0) as usize;
        let mut longest_blank = 0;
        let mut longest_at = self.pos;
        let mut at = self.pos;
        for line in self.rest().split('\n') {
            let n = indentation(line);
            if n < line.len() {
                if n as isize > parent {
                    if longest_blank > n.max(minimum) {
                        return Err(self.error(
                            longest_at,
                            "a leading empty line of a block scalar has more spaces than the first non-empty line",
                        ));
                    }
                    longest_blank = n;
                }
                break;
            }
            if n > longest_blank {
                longest_blank = n;
                longest_at = at + n;
            }
            at += line.len() + 1;
        }
        Ok(longest_blank.max(minimum))
    }

    pub(super) fn source_has_break(&self, start: usize) -> bool {
        self.slice(start, self.pos).contains('\n')
    }

    pub(super) fn quoted(&mut self, indent: usize) -> Result<NodeId> {
        let start = self.pos;
        let quote = self.peek();
        let double = quote == b'"';
        let mut state = QuoteState {
            indent,
            start,
            kind: if double { "double" } else { "single" },
            violation: None,
        };
        self.bump();
        let mut out = String::new();
        let mut kept_length = 0;
        loop {
            let run = self
                .rest()
                .bytes()
                .position(|b| b == quote || b == b'\n' || (double && b == b'\\'));
            let Some(run) = run else {
                self.pos = self.text.len();
                return Err(self.unterminated_quote(&state));
            };
            crate::steps::add(run);
            out.push_str(self.slice(self.pos, self.pos + run));
            self.pos += run;
            let at = self.pos;
            let stop = self.peek();
            self.bump();
            match stop {
                b'\n' => self.fold_quoted_continuation(&mut out, kept_length, &mut state),
                b'\\' => match self.peek_char() {
                    None => return Err(self.unterminated_quote(&state)),
                    Some('\n') => {
                        // An escaped line break keeps the empty lines after it.
                        self.pos += 1;
                        let empty_lines = self.quoted_empty_lines(&mut state);
                        push_breaks(&mut out, empty_lines);
                    }
                    Some(c) => {
                        self.pos += c.len_utf8();
                        out.push(self.escape(c, at)?);
                    }
                },
                _ if !double && self.peek() == quote => {
                    self.bump();
                    out.push('\'');
                }
                _ => break,
            }
            kept_length = out.len();
        }
        if let Some(error) = self.quote_error(state) {
            return Err(error);
        }
        let style = if double {
            Style::DoubleQuoted
        } else {
            Style::SingleQuoted
        };
        Ok(self.scalar(start, out, style))
    }

    fn unterminated_quote(&self, state: &QuoteState) -> Fault {
        self.error(
            state.start,
            format!("unterminated {}-quoted scalar", state.kind),
        )
    }

    fn escape(&mut self, c: char, at: usize) -> Result<char> {
        let digits = match c {
            '0' => return Ok('\0'),
            'a' => return Ok('\u{7}'),
            'b' => return Ok('\u{8}'),
            't' | '\t' => return Ok('\t'),
            'n' => return Ok('\n'),
            'v' => return Ok('\u{b}'),
            'f' => return Ok('\u{c}'),
            'r' => return Ok('\r'),
            'e' => return Ok('\u{1b}'),
            ' ' | '"' | '/' | '\\' => return Ok(c),
            'N' => return Ok('\u{85}'),
            '_' => return Ok('\u{a0}'),
            'L' => return Ok('\u{2028}'),
            'P' => return Ok('\u{2029}'),
            'x' => 2,
            'u' => 4,
            'U' => 8,
            _ => return Err(self.error(at, BAD_ESCAPE)),
        };
        let hex = self.slice(self.pos, self.pos + digits);
        let value = if hex.len() == digits && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            u32::from_str_radix(hex, 16).ok()
        } else {
            None
        };
        if let Some(code) = value {
            if let Some(ch) = char::from_u32(code) {
                self.pos += digits;
                return Ok(ch);
            }
            if c == 'u'
                && (0xD800..=0xDBFF).contains(&code)
                && self.slice(self.pos + 4, self.pos + 6) == "\\u"
            {
                let low_hex = self.slice(self.pos + 6, self.pos + 10);
                if low_hex.len() == 4
                    && low_hex.bytes().all(|b| b.is_ascii_hexdigit())
                    && let Ok(low) = u32::from_str_radix(low_hex, 16)
                    && (0xDC00..=0xDFFF).contains(&low)
                {
                    let combined = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                    if let Some(ch) = char::from_u32(combined) {
                        self.pos += 10;
                        return Ok(ch);
                    }
                }
            }
        }
        let message = if self.peek().is_ascii_hexdigit() {
            "invalid escape sequence"
        } else {
            BAD_ESCAPE
        };
        Err(self.error(at, message))
    }

    fn fold_quoted_continuation(
        &mut self,
        out: &mut String,
        kept_length: usize,
        state: &mut QuoteState,
    ) {
        while out.len() > kept_length && out.ends_with([' ', '\t']) {
            out.pop();
        }
        fold(out, self.quoted_empty_lines(state));
    }

    fn quoted_empty_lines(&mut self, state: &mut QuoteState) -> usize {
        let mut empty_lines = 0;
        loop {
            self.quote_line(state);
            self.skip_spaces();
            if self.peek() != b'\n' {
                return empty_lines;
            }
            self.pos += 1;
            empty_lines += 1;
        }
    }

    /// Checks the indentation of a continuation line of a quoted scalar. The
    /// position is at the start of the line. A line with text needs more
    /// spaces than the indentation of the parent node, and a tab cannot stand
    /// in their place.
    ///
    /// Pandoc reports a bad line only when the scalar ends.
    fn quote_line(&self, state: &mut QuoteState) {
        let n = indentation(self.rest());
        if n >= state.indent || state.violation.is_some() {
            return;
        }
        let at = self.pos + n;
        state.violation = match byte_at(self.text, at) {
            END | b'\n' => return,
            b'\t' => Some(self.tab_error(at)),
            _ => Some(self.error(
                at,
                format!(
                    "invalid indentation of a line in a {}-quoted scalar",
                    state.kind
                ),
            )),
        };
    }

    /// When a line of the scalar has too little indentation and text that cannot
    /// follow a scalar comes after the scalar, Pandoc takes the quote as the
    /// start of a different scalar.
    fn quote_error(&self, mut state: QuoteState) -> Option<Fault> {
        let violation = state.violation.take()?;
        let rest = self.rest();
        let after = skip_blanks(rest);
        let ends = match byte_at(after, 0) {
            END | b'\n' | b':' | b',' | b']' | b'}' => true,
            b'#' => after.len() < rest.len(),
            _ => false,
        };
        Some(if ends {
            violation
        } else {
            self.unterminated_quote(&state)
        })
    }
}

fn opens_collection(line: &str, col: usize, list: bool) -> bool {
    let mut at = indentation(line);
    loop {
        let rest = line.get(at..).unwrap_or("");
        let indicator = byte_at(rest, 0);
        let after = rest.get(1..).unwrap_or("");
        if !(matches!(indicator, b'-' | b'?' | b':') && after.starts_with([' ', '\t'])) {
            return at == col
                && !list
                && rest.split_whitespace().any(|t| !t.starts_with(['&', '!']));
        }
        if at == col {
            return list == (indicator == b'-');
        }
        at = line.len() - skip_blanks(after).len();
    }
}

#[derive(Clone, Copy)]
enum Chomp {
    Clip,
    Strip,
    Keep,
}

fn push_breaks(out: &mut String, n: usize) {
    for _ in 0..n {
        out.push('\n');
    }
}

/// A line break becomes a space, or the empty lines after it when there are
/// some.
pub(super) fn fold(out: &mut String, empty_lines: usize) {
    if empty_lines == 0 {
        out.push(' ');
    }
    push_breaks(out, empty_lines);
}

fn block_text(lines: &[&str], style: Style, chomp: Chomp) -> String {
    let more_indented = |line: &str| line.starts_with([' ', '\t']);
    let mut text = String::new();
    let mut previous: Option<&str> = None;
    let mut empty_lines = 0;
    for line in lines {
        if line.is_empty() {
            empty_lines += 1;
            continue;
        }
        match previous {
            Some(previous)
                if style == Style::Folded && !more_indented(previous) && !more_indented(line) =>
            {
                fold(&mut text, empty_lines);
            }
            _ => push_breaks(&mut text, empty_lines + usize::from(previous.is_some())),
        }
        text.push_str(line);
        previous = Some(line);
        empty_lines = 0;
    }
    let last_break = usize::from(previous.is_some());
    let breaks = match chomp {
        Chomp::Strip => 0,
        Chomp::Clip => last_break,
        Chomp::Keep => empty_lines + last_break,
    };
    push_breaks(&mut text, breaks);
    text
}
