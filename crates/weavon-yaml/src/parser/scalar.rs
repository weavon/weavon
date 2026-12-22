use super::flow::{is_flow_indicator, opened_collections, starts_item};
use super::{Context, Parsed, Parser, Result, Scalar, Stop, Style, YamlError};

struct QuoteState {
    indent: usize,
    start: usize,
    kind: &'static str,
    violation: Option<YamlError>,
}

impl Parser<'_, '_> {
    // The arms of `block_content` that do not start a nested block node are
    // separate functions, so that the frame of `block_content`, which is on
    // the stack once for each nesting level, stays small.

    /// Reads a flow collection in block context. Before a separate `:`, it is
    /// the first key of a mapping.
    pub(super) fn flow_content(
        &mut self,
        start: usize,
        col: usize,
        parent: isize,
        context: Context,
        depth: usize,
    ) -> Result<Parsed> {
        self.flow.indent = usize::try_from(parent.saturating_add(1)).unwrap_or(0);
        let value = self.flow_collection(depth)?;
        if let Some(mapping) = self.mapping_from(start, col, context, depth)? {
            return Ok(mapping);
        }
        if self.finish_line().is_err() {
            return Err(self.unexpected_after(None));
        }
        Ok(Parsed::Node(value, start))
    }

    /// Reads the block mapping whose first key is the node from `start` to the
    /// position, when a `:` follows the node.
    pub(super) fn mapping_from(
        &mut self,
        start: usize,
        col: usize,
        context: Context,
        depth: usize,
    ) -> Result<Option<Parsed>> {
        let end = self.pos;
        self.skip_spaces();
        if self.peek() != Some(':') {
            self.pos = end;
            return Ok(None);
        }
        if !matches!(self.peek_second(), None | Some(' ' | '\t' | '\n')) {
            if context.own_line() {
                self.bump();
                return Err(self.unexpected_after_colon());
            }
            return Err(self.unexpected_after(None));
        }
        if self.slice(start, end).contains('\n') {
            return Err(self.error(self.pos, "unexpected ':', a key must be on a single line"));
        }
        if !context.own_line() {
            return Err(self.unexpected_colon());
        }
        self.pos = start;
        Ok(Some(Parsed::Node(self.block_mapping(col, depth)?, start)))
    }

    pub(super) fn quoted_content(
        &mut self,
        quote: char,
        start: usize,
        col: usize,
        parent: isize,
        context: Context,
        depth: usize,
    ) -> Result<Parsed> {
        let indent = usize::try_from(parent.saturating_add(1)).unwrap_or(0);
        let text = self.quoted(quote, indent)?;
        if let Some(mapping) = self.mapping_from(start, col, context, depth)? {
            return Ok(mapping);
        }
        if self.finish_line().is_err() {
            return Err(self.unexpected_after(None));
        }
        Ok(Parsed::Scalar(Scalar {
            text,
            style: if quote == '"' {
                Style::DoubleQuoted
            } else {
                Style::SingleQuoted
            },
            pos: start,
        }))
    }

    /// Finds where a plain scalar stops on the current line. Returns the end
    /// of its last character that is not a space, and the reason.
    pub(super) fn scan_plain(&self, flow: bool) -> (usize, Stop) {
        let base = self.pos;
        let mut end = base;
        let mut after_space = false;
        let mut chars = self.rest().char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            crate::steps::add(1);
            let at = base + i;
            let next = chars.peek().map(|(_, n)| *n);
            match c {
                '\n' => return (end, Stop::Eol),
                '#' if after_space => return (end, Stop::Comment),
                ':' if matches!(next, None | Some(' ' | '\t' | '\n'))
                    || (flow && next.is_some_and(is_flow_indicator)) =>
                {
                    return (end, Stop::Colon(at));
                }
                c if flow && is_flow_indicator(c) => return (end, Stop::Flow),
                ' ' | '\t' => {
                    after_space = true;
                    continue;
                }
                _ => {}
            }
            after_space = false;
            end = at + c.len_utf8();
        }
        (end, Stop::Eol)
    }

    pub(super) fn block_plain(&mut self, parent: isize) -> Result<Scalar> {
        let start = self.pos;
        let (end, mut stop) = self.scan_plain(false);
        let mut text = self.slice(start, end).to_string();
        self.pos = end;
        while stop == Stop::Eol {
            self.skip_spaces();
            if self.peek() != Some('\n') {
                break;
            }
            let line_end = self.pos;
            self.pos += 1;
            let mut empty_lines = 0;
            loop {
                let line_start = self.pos;
                self.skip_spaces();
                if self.peek() == Some('\n') {
                    self.pos += 1;
                    empty_lines += 1;
                } else {
                    self.pos = line_start;
                    break;
                }
            }
            let n = self.rest().bytes().take_while(|b| *b == b' ').count();
            self.pos += n;
            if self.eof() || n as isize <= parent {
                self.pos = line_end;
                break;
            }
            if self.peek() == Some('#') {
                self.pos = line_end;
                stop = Stop::Comment;
                break;
            }
            self.skip_spaces();
            let line_start = self.pos;
            let (end, next_stop) = self.scan_plain(false);
            if let Stop::Colon(colon) = next_stop {
                self.pos = colon;
                return Err(self.unexpected_colon());
            }
            if empty_lines == 0 {
                text.push(' ');
            } else {
                text.push_str(&"\n".repeat(empty_lines));
            }
            text.push_str(self.slice(line_start, end));
            self.pos = end;
            stop = next_stop;
        }
        if self.finish_line().is_err() {
            return Err(self.unexpected_here());
        }
        if stop == Stop::Comment {
            let line_start = self.pos;
            self.skip_blank_lines();
            let n = self.rest().bytes().take_while(|b| *b == b' ').count();
            if !self.eof() && n as isize > parent {
                self.pos += n;
                return Err(self.unexpected_line(Some(&text)));
            }
            self.pos = line_start;
        }
        Ok(Scalar {
            text,
            style: Style::Plain,
            pos: start,
        })
    }

    pub(super) fn block_scalar(&mut self, parent: isize) -> Result<Scalar> {
        let start = self.pos;
        let literal = self.bump() == Some('|');
        let mut chomp = None;
        let mut explicit = None;
        loop {
            match self.peek() {
                Some('-') if chomp.is_none() => chomp = Some(Chomp::Strip),
                Some('+') if chomp.is_none() => chomp = Some(Chomp::Keep),
                Some('0') if explicit.is_none() => return Err(self.indent_indicator_error()),
                Some(c @ '1'..='9') if explicit.is_none() => explicit = c.to_digit(10),
                Some('0'..='9') => return Err(self.indent_indicator_error()),
                _ => break,
            }
            self.bump();
        }
        let chomp = chomp.unwrap_or(Chomp::Clip);
        match self.peek() {
            None | Some('\n') => {}
            Some(' ' | '\t') => {
                self.skip_spaces();
                if !self.at_comment_or_eol() {
                    return Err(self.error(
                        self.pos,
                        "the content of a block scalar starts on the next line",
                    ));
                }
            }
            Some(_) => return Err(self.error(start, "invalid block scalar header")),
        }
        let _ = self.finish_line();
        let indent = match explicit {
            Some(digit) => (parent.max(0) + digit as isize) as usize,
            None => self.detect_indent(parent)?,
        };
        let mut lines: Vec<&str> = Vec::new();
        while !self.eof() {
            let rest = self.rest();
            let line = rest.split('\n').next().unwrap_or("");
            let n = line.bytes().take_while(|b| *b == b' ').count();
            let skip = (line.len() + 1).min(rest.len());
            if n == line.len() || n >= indent {
                lines.push(line.get(indent..).unwrap_or(""));
                self.pos += skip;
                continue;
            }
            break;
        }
        let has_text = lines.iter().any(|l| l.bytes().any(|b| b != b' '));
        self.after_block_scalar(start, indent, has_text)?;
        let (text, style) = if literal {
            (literal_text(&lines, chomp), Style::Literal)
        } else {
            (folded_text(&lines, chomp), Style::Folded)
        };
        Ok(Scalar {
            text,
            style,
            pos: start,
        })
    }

    /// Checks the first line below a block scalar and its comment lines. Pandoc
    /// refuses it when it is indented more than the line of the header, except
    /// for an item or a key of a collection that the header line opens at its
    /// column, and except for a line at the content indentation below a scalar
    /// with text.
    fn after_block_scalar(&self, header: usize, indent: usize, has_text: bool) -> Result<()> {
        let line_start = self.slice(0, header).rfind('\n').map_or(0, |i| i + 1);
        let header_line = self.slice(line_start, header);
        let low = header_line.bytes().take_while(|b| *b == b' ').count();
        let opened = opened_collections(header_line);
        let mut at = self.pos;
        let mut after_comment = false;
        let mut first_tab = None;
        for line in self.rest().split('\n') {
            let n = line.bytes().take_while(|b| *b == b' ').count();
            let tab_error = |pos| self.error(pos, "tabs cannot be used for indentation");
            match line.as_bytes().get(n) {
                None => {}
                Some(b'#') => after_comment = true,
                Some(b'\t') => {
                    let content = line[n..].trim_start_matches([' ', '\t']);
                    if !content.is_empty() && !content.starts_with('#') {
                        if after_comment
                            && first_tab.is_none()
                            && let Some(ch) = content.chars().next()
                        {
                            return Err(self.error(
                                at + line.len() - content.len(),
                                format!("unexpected {ch:?}"),
                            ));
                        }
                        return Err(tab_error(first_tab.unwrap_or(at + n)));
                    }
                    if !after_comment {
                        first_tab.get_or_insert(at + n);
                    }
                }
                Some(_) => {
                    if let Some(pos) = first_tab {
                        return Err(tab_error(pos));
                    }
                    if n <= low
                        || (has_text && n >= indent)
                        || opened.contains(&(n, starts_item(&line[n..])))
                    {
                        return Ok(());
                    }
                    return Err(self.error(
                        at + n,
                        "unexpected indentation, the line has less indentation than the block scalar above it",
                    ));
                }
            }
            at += line.len() + 1;
        }
        Ok(())
    }

    fn indent_indicator_error(&self) -> YamlError {
        self.error(
            self.pos,
            "the indentation indicator of a block scalar must be from 1 to 9",
        )
    }

    /// Finds the indentation of a block scalar from its first line with text.
    /// Without such a line, the longest line of spaces gives it.
    fn detect_indent(&self, parent: isize) -> Result<usize> {
        let minimum = (parent + 1).max(0) as usize;
        let mut longest_blank = 0;
        let mut longest_at = self.pos;
        let mut at = self.pos;
        for line in self.rest().split('\n') {
            let n = line.bytes().take_while(|b| *b == b' ').count();
            if n < line.len() {
                if n as isize > parent {
                    if longest_blank > n.max(minimum) {
                        return Err(self.error(
                            longest_at,
                            "a leading empty line of a block scalar has more spaces than the first non-empty line",
                        ));
                    }
                    return Ok(n.max(minimum));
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

    pub(super) fn quoted(&mut self, quote: char, indent: usize) -> Result<String> {
        let double = quote == '"';
        let state = QuoteState {
            indent,
            start: self.pos,
            kind: if double { "double" } else { "single" },
            violation: None,
        };
        if double {
            self.double_quoted(state)
        } else {
            self.single_quoted(state)
        }
    }

    fn double_quoted(&mut self, mut state: QuoteState) -> Result<String> {
        self.bump();
        let mut out = String::new();
        let mut floor = 0;
        loop {
            let at = self.pos;
            match self.bump() {
                None => return Err(self.error(state.start, "unterminated double-quoted scalar")),
                Some('"') => return self.end_quoted(out, state),
                Some('\n') => {
                    self.fold_quoted_continuation(&mut out, floor, &mut state);
                    floor = out.len();
                }
                Some('\\') => {
                    match self.bump() {
                        None => {
                            return Err(
                                self.error(state.start, "unterminated double-quoted scalar")
                            );
                        }
                        Some('\n') => loop {
                            // An escaped line break keeps the empty lines after it.
                            self.quote_line(&mut state);
                            self.skip_spaces();
                            if self.peek() != Some('\n') {
                                break;
                            }
                            self.pos += 1;
                            out.push('\n');
                        },
                        Some(c) => out.push(self.escape(c, at)?),
                    }
                    floor = out.len();
                }
                Some(c) => out.push(c),
            }
        }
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
            _ => {
                return Err(self.error(
                    at,
                    "invalid escape sequence, write \\\\ for a backslash or use single quotes",
                ));
            }
        };
        let hex = self.rest().get(..digits).unwrap_or("");
        let code = if hex.len() == digits && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
        } else {
            None
        };
        match code {
            Some(ch) => {
                self.pos += digits;
                Ok(ch)
            }
            None if self.rest().starts_with(|c: char| c.is_ascii_hexdigit()) => {
                Err(self.error(at, "invalid escape sequence"))
            }
            None => Err(self.error(
                at,
                "invalid escape sequence, write \\\\ for a backslash or use single quotes",
            )),
        }
    }

    fn single_quoted(&mut self, mut state: QuoteState) -> Result<String> {
        self.bump();
        let mut out = String::new();
        let mut floor = 0;
        loop {
            match self.bump() {
                None => return Err(self.error(state.start, "unterminated single-quoted scalar")),
                Some('\'') if self.peek() == Some('\'') => {
                    self.bump();
                    out.push('\'');
                    floor = out.len();
                }
                Some('\'') => return self.end_quoted(out, state),
                Some('\n') => {
                    self.fold_quoted_continuation(&mut out, floor, &mut state);
                    floor = out.len();
                }
                Some(c) => out.push(c),
            }
        }
    }

    fn fold_quoted_continuation(&mut self, out: &mut String, floor: usize, state: &mut QuoteState) {
        while out.len() > floor && out.ends_with([' ', '\t']) {
            out.pop();
        }
        let mut empty_lines = 0;
        loop {
            self.quote_line(state);
            self.skip_spaces();
            if self.peek() == Some('\n') {
                self.pos += 1;
                empty_lines += 1;
            } else {
                break;
            }
        }
        if empty_lines == 0 {
            out.push(' ');
        } else {
            out.push_str(&"\n".repeat(empty_lines));
        }
    }

    /// Checks the indentation of a continuation line of a quoted scalar. The
    /// position is at the start of the line. A line with text needs more
    /// spaces than the indentation of the parent node, and a tab cannot stand
    /// in their place.
    ///
    /// Pandoc reports a bad line only when the scalar ends.
    fn quote_line(&self, state: &mut QuoteState) {
        let n = self.rest().bytes().take_while(|b| *b == b' ').count();
        if n >= state.indent || state.violation.is_some() {
            return;
        }
        let after = self.rest().get(n..).unwrap_or("");
        let line = after.split('\n').next().unwrap_or("");
        let message = if after.starts_with('\t') {
            "tabs cannot be used for indentation".to_string()
        } else if line.is_empty() {
            return;
        } else {
            format!(
                "invalid indentation of a line in a {}-quoted scalar",
                state.kind
            )
        };
        state.violation = Some(self.error(self.pos + n, message));
    }

    /// Ends a quoted scalar. When a line in it has too little indentation and
    /// text that cannot follow a scalar comes after it, Pandoc takes the quote
    /// as the start of a different scalar.
    fn end_quoted(&self, text: String, state: QuoteState) -> Result<String> {
        let Some(violation) = state.violation else {
            return Ok(text);
        };
        let rest = self.rest();
        let after = rest.trim_start_matches([' ', '\t']);
        let ends = match after.chars().next() {
            None | Some('\n' | ':' | ',' | ']' | '}') => true,
            Some('#') => after.len() < rest.len(),
            Some(_) => false,
        };
        Err(if ends {
            violation
        } else {
            self.error(
                state.start,
                format!("unterminated {}-quoted scalar", state.kind),
            )
        })
    }
}

#[derive(Clone, Copy)]
enum Chomp {
    Clip,
    Strip,
    Keep,
}

/// Adds the final line breaks of a block scalar. `trailing` is the number of
/// empty lines after the last line with text.
fn chomp_text(mut body: String, has_text: bool, trailing: usize, chomp: Chomp) -> String {
    match chomp {
        Chomp::Strip => {}
        Chomp::Clip if has_text => body.push('\n'),
        Chomp::Clip => {}
        Chomp::Keep if has_text => body.push_str(&"\n".repeat(trailing + 1)),
        Chomp::Keep => body.push_str(&"\n".repeat(trailing)),
    }
    body
}

fn literal_text(lines: &[&str], chomp: Chomp) -> String {
    let Some(last) = lines.iter().rposition(|line| !line.is_empty()) else {
        return chomp_text(String::new(), false, lines.len(), chomp);
    };
    let body = lines.get(..=last).unwrap_or(&[]).join("\n");
    chomp_text(body, true, lines.len() - last - 1, chomp)
}

fn folded_text(lines: &[&str], chomp: Chomp) -> String {
    let Some(last) = lines.iter().rposition(|line| !line.is_empty()) else {
        return chomp_text(String::new(), false, lines.len(), chomp);
    };
    let more_indented = |line: &str| line.starts_with([' ', '\t']);
    let mut body = String::new();
    let mut previous: Option<&str> = None;
    let mut empty_lines = 0;
    for line in lines.get(..=last).unwrap_or(&[]) {
        if line.is_empty() {
            empty_lines += 1;
            continue;
        }
        match previous {
            None => body.push_str(&"\n".repeat(empty_lines)),
            Some(prev) if !more_indented(prev) && !more_indented(line) => {
                if empty_lines == 0 {
                    body.push(' ');
                } else {
                    body.push_str(&"\n".repeat(empty_lines));
                }
            }
            Some(_) => body.push_str(&"\n".repeat(empty_lines + 1)),
        }
        body.push_str(line);
        previous = Some(line);
        empty_lines = 0;
    }
    chomp_text(body, true, lines.len() - last - 1, chomp)
}
