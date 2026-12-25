//! Slow pipe-table row splitter and multiline HTML processing-instruction join,
//! compiled at `opt-level = "z"` in `weavon-markdown`.

use super::closers::{
    InlineDollarCache, chunked_contains_byte, chunked_is_blank, chunked_rsplit_once_pi,
    closing_backslash_math, closing_backticks, closing_double_dollar, closing_inline_dollar,
    find_comment_end_checked, find_gt_checked, html_tag_end_checked,
};
use super::{CellParser, PipePiJoin, SmallBuf, is_blank, split_pipes_plain};
use weavon_core::{Extension, Extensions};

/// Splits a pipe table row using the full slow scanner when `split_pipes_plain`
/// could not handle it directly.
pub(crate) fn split_pipes_slow(
    line: &str,
    extensions: Extensions,
    parser: &mut dyn CellParser,
    out: &mut SmallBuf<(usize, usize)>,
) -> bool {
    if !parser.can_read() {
        out.clear();
        return false;
    }
    let raw_html = extensions.contains(Extension::RawHtml);
    let tex_math_dollars = extensions.contains(Extension::TexMathDollars);
    let tex_math_single = extensions.contains(Extension::TexMathSingleBackslash);
    let tex_math_double = extensions.contains(Extension::TexMathDoubleBackslash);
    if let Some(found) = split_pipes_plain(line, raw_html, tex_math_dollars, out) {
        return found;
    }
    out.clear();
    let bytes = line.as_bytes();
    let mut cell_start = 0usize;
    let mut pipes = 0usize;
    let mut scan = PipeScan::default();
    let mut index = 0usize;
    let mut iter_steps = 0usize;
    while let Some(&b) = bytes.get(index) {
        crate::step(1);
        if (iter_steps & 255) == 0 && !parser.can_read() {
            return false;
        }
        iter_steps += 1;
        let next = match b {
            b'\\' => scan.skip_escape(line, index, tex_math_single, tex_math_double, parser),
            b'`' => skip_code_span(bytes, index, parser),
            b'$' if tex_math_dollars => scan.skip_dollar_math(line, index, parser),
            b'<' if raw_html => scan.skip_html(line, index, parser),
            b'|' => {
                pipes += 1;
                out.push((cell_start, index));
                cell_start = index + 1;
                Ok(index + 1)
            }
            _ => Ok(index + 1),
        };
        let Ok(next) = next else {
            return false;
        };
        index = next;
    }
    if pipes == 0 {
        return false;
    }
    out.push((cell_start, line.len()));
    if out
        .as_slice()
        .first()
        .is_some_and(|&(s, e)| is_blank(line.get(s..e).unwrap_or("")))
    {
        out.remove_first();
    }
    if out
        .as_slice()
        .last()
        .is_some_and(|&(s, e)| is_blank(line.get(s..e).unwrap_or("")))
    {
        out.pop();
    }
    true
}

/// Joins continuation lines when a pipe table row ends inside an unclosed HTML
/// processing instruction (`<?name ...`).
pub(crate) fn join_pipe_pi<'a>(
    line: &str,
    next_line: &mut dyn FnMut(usize) -> Option<&'a str>,
    scanned_pi_end: &mut bool,
    parser: &mut dyn CellParser,
) -> PipePiJoin {
    let Ok(tail) = chunked_rsplit_once_pi(line, parser) else {
        return PipePiJoin::Stopped;
    };
    if let Some(tail) = tail
        && tail.starts_with(|ch: char| ch.is_ascii_alphabetic())
    {
        let Ok(has_gt) = chunked_contains_byte(tail.as_bytes(), b'>', parser) else {
            return PipePiJoin::Stopped;
        };
        if !has_gt {
            let mut scanned_lines = 0usize;
            while let Some(next) = next_line(scanned_lines) {
                if (scanned_lines & 255) == 0 && !parser.can_read() {
                    return PipePiJoin::Stopped;
                }
                crate::step(next.len() + 1);
                match chunked_is_blank(next, parser) {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(()) => return PipePiJoin::Stopped,
                }
                match chunked_contains_byte(next.as_bytes(), b'>', parser) {
                    Ok(true) => {
                        let extra = scanned_lines + 1;
                        let mut joined = String::from(line);
                        for k in 0..extra {
                            if ((k + 1) & 255) == 0 && !parser.can_read() {
                                return PipePiJoin::Stopped;
                            }
                            if let Some(part) = next_line(k) {
                                joined.push('\n');
                                joined.push_str(part);
                            }
                        }
                        return PipePiJoin::Joined(joined, extra);
                    }
                    Ok(false) => {}
                    Err(()) => return PipePiJoin::Stopped,
                }
                scanned_lines += 1;
            }
            *scanned_pi_end = true;
        }
    }
    PipePiJoin::None
}

fn skip_code_span(bytes: &[u8], index: usize, parser: &mut dyn CellParser) -> Result<usize, ()> {
    let mut run = 1;
    while bytes.get(index + run) == Some(&b'`') {
        run += 1;
        if (run & 255) == 0 && !parser.can_read() {
            return Err(());
        }
    }
    Ok(match closing_backticks(bytes, index + run, run, parser)? {
        Some(close) => close + run,
        None => index + run,
    })
}

#[derive(Default)]
struct PipeScan {
    no_more_gt: bool,
    next_gt: usize,
    no_more_comment_end: bool,
    no_more_dquote: bool,
    no_more_squote: bool,
    no_more_double_dollar: bool,
    inline_dollar_cache: Option<InlineDollarCache>,
    no_more_bs_paren: bool,
    no_more_bs_bracket: bool,
}

impl PipeScan {
    fn skip_escape(
        &mut self,
        line: &str,
        index: usize,
        tex_math_single: bool,
        tex_math_double: bool,
        parser: &mut dyn CellParser,
    ) -> Result<usize, ()> {
        let bytes = line.as_bytes();
        if tex_math_double
            && bytes.get(index + 1) == Some(&b'\\')
            && let Some(&open @ (b'(' | b'[')) = bytes.get(index + 2)
        {
            if let Some(end) = self.backslash_math(bytes, index + 3, 2, open, parser)? {
                return Ok(end);
            }
        } else if tex_math_single
            && let Some(&open @ (b'(' | b'[')) = bytes.get(index + 1)
            && let Some(end) = self.backslash_math(bytes, index + 2, 1, open, parser)?
        {
            return Ok(end);
        }
        let mut index = index + 1;
        if let Some(ch) = line.get(index..).and_then(|s| s.chars().next()) {
            index += ch.len_utf8();
        }
        Ok(index)
    }

    fn backslash_math(
        &mut self,
        bytes: &[u8],
        from: usize,
        slashes: usize,
        open: u8,
        parser: &mut dyn CellParser,
    ) -> Result<Option<usize>, ()> {
        let close = if open == b'(' { b')' } else { b']' };
        let no_more = if open == b'(' {
            &mut self.no_more_bs_paren
        } else {
            &mut self.no_more_bs_bracket
        };
        if *no_more {
            return Ok(None);
        }
        let end = closing_backslash_math(bytes, from, slashes, close, parser)?;
        if end.is_none() {
            *no_more = true;
        }
        Ok(end)
    }

    fn skip_dollar_math(
        &mut self,
        line: &str,
        index: usize,
        parser: &mut dyn CellParser,
    ) -> Result<usize, ()> {
        let bytes = line.as_bytes();
        if bytes.get(index + 1) != Some(&b'$') {
            let end =
                closing_inline_dollar(line, index + 1, &mut self.inline_dollar_cache, parser)?;
            return Ok(end.unwrap_or(index + 1));
        }
        if !self.no_more_double_dollar {
            match closing_double_dollar(bytes, index + 2, parser)? {
                Some(end) => return Ok(end),
                None => {
                    if bytes.get(index + 2..index + 4) != Some(b"$$") {
                        self.no_more_double_dollar = true;
                    }
                }
            }
        }
        Ok(index + 1)
    }

    fn skip_html(
        &mut self,
        line: &str,
        index: usize,
        parser: &mut dyn CellParser,
    ) -> Result<usize, ()> {
        let bytes = line.as_bytes();
        if !self.no_more_gt
            && bytes.get(index + 1) == Some(&b'?')
            && bytes.get(index + 2).is_some_and(u8::is_ascii_alphabetic)
        {
            let Some(rest) = bytes.get(index + 3..) else {
                return Ok(index + 1);
            };
            return Ok(match find_gt_checked(rest, parser)? {
                Some(end) => {
                    crate::step(end + 1);
                    index + 4 + end
                }
                None => {
                    crate::step(rest.len());
                    self.no_more_gt = true;
                    index + 1
                }
            });
        }
        if !self.no_more_comment_end
            && bytes.get(index..index + 4) == Some(b"<!--")
            && bytes.get(index + 4) != Some(&b'>')
            && bytes.get(index + 4..index + 6) != Some(b"->")
        {
            return Ok(match find_comment_end_checked(bytes, index + 4, parser)? {
                Some(end) => end,
                None => {
                    self.no_more_comment_end = true;
                    index + 1
                }
            });
        }
        if self.no_more_gt {
            return Ok(index + 1);
        }
        let end = html_tag_end_checked(
            line,
            index,
            &mut self.no_more_gt,
            &mut self.next_gt,
            &mut self.no_more_dquote,
            &mut self.no_more_squote,
            parser,
        )?;
        Ok(end.unwrap_or(index + 1))
    }
}
