//! The column description of the `array` environment.

use super::failure::{ColumnPart, Expect, Follow, Parsed};
use super::{Parser, is_tex_space};
use crate::tree::Aligns;

/// The largest number of columns of a description. The oracle repeats the
/// columns of `*{n}{...}` `n` times for each count of its 64-bit integer.
/// Each column after this number has the alignment of a column that the
/// description does not give.
const MAX_COLUMNS: usize = 4096;

impl Parser<'_> {
    /// The column description of `array`, in braces.
    pub(super) fn array_columns(&mut self) -> Parsed<Aligns> {
        self.expect_brace()?;
        self.pos += 1;
        let mut aligns = Vec::new();
        self.column_group(&mut aligns)?;
        // Columns that are right and left by turns have no padding inside a
        // pair.
        let pairs = !aligns.is_empty()
            && aligns.len().is_multiple_of(2)
            && aligns
                .iter()
                .enumerate()
                .all(|(i, align)| *align == if i % 2 == 0 { "right" } else { "left" });
        Ok(Aligns::Columns(
            aligns.into_iter().map(|align| (align, pairs)).collect(),
        ))
    }

    /// The columns of a group, after its opening brace, up to its closing
    /// brace. A letter other than `l`, `c` and `r` gives no column, and so
    /// do `p`, `m` and `b` with no width in braces. The oracle skips comments
    /// only after `@{...}` and its relatives, and after `*{n}{...}`.
    fn column_group(&mut self, aligns: &mut Vec<&'static str>) -> Parsed<()> {
        self.enter()?;
        let mut part = ColumnPart::Start;
        loop {
            let Some(c) = self.peek() else {
                return self.fail_at_cursor(Expect::Column(part));
            };
            self.pos += 1;
            match c {
                '}' => break,
                c if is_tex_space(c) => {
                    if matches!(part, ColumnPart::Start) {
                        part = ColumnPart::SpacedStart;
                    }
                    continue;
                }
                'l' => aligns.push("left"),
                'c' => aligns.push("center"),
                'r' => aligns.push("right"),
                'p' | 'm' | 'b' => {
                    if self.column_argument() {
                        aligns.push("left");
                    }
                }
                '@' | '!' | '>' | '<' => {
                    if !self.column_argument() {
                        return self.fail_at_cursor(Expect::Bare(r#""{""#));
                    }
                    self.skip_space()?;
                }
                '*' => {
                    self.repeated_columns(aligns)?;
                    self.skip_space()?;
                }
                c if c == '|' || c.is_alphabetic() => {}
                _ => {
                    self.pos -= 1;
                    return self.fail_at_cursor(Expect::Column(part));
                }
            }
            part = ColumnPart::After;
        }
        self.depth -= 1;
        Ok(())
    }

    /// Reads a group in braces at the cursor, and reports whether there was
    /// one. The cursor stays when the group has no closing brace.
    fn column_argument(&mut self) -> bool {
        if self.peek() != Some('{') {
            return false;
        }
        let start = self.pos;
        let mut level = 0usize;
        while let Some(c) = self.peek() {
            self.pos += 1;
            match c {
                '{' => level += 1,
                '}' => {
                    level -= 1;
                    if level == 0 {
                        return true;
                    }
                }
                '\\' => self.pos += 1,
                _ => {}
            }
        }
        self.pos = start;
        false
    }

    /// `*{n}{columns}` after the star: the columns `n` times.
    fn repeated_columns(&mut self, aligns: &mut Vec<&'static str>) -> Parsed<()> {
        if self.peek() != Some('{') {
            return self.fail_at_cursor(Expect::Bare(r#""{""#));
        }
        self.pos += 1;
        let spaced = self.skip_white_space();
        if !self.peek().is_some_and(|c| c.is_ascii_digit()) {
            let expect = if spaced {
                "space or digit"
            } else {
                "white space or digit"
            };
            return self.fail_at_cursor(Expect::Bare(expect));
        }
        // The count of the oracle is a 64-bit integer that wraps.
        let mut count = 0i64;
        while let Some(digit) = self.peek().and_then(|c| c.to_digit(10)) {
            count = count.wrapping_mul(10).wrapping_add(i64::from(digit));
            self.pos += 1;
        }
        if self.skip_white_space() {
            if self.peek() != Some('}') {
                return self.fail_at_cursor(Expect::Bare(r#"space or "}""#));
            }
        } else if self.peek() != Some('}') {
            return self.fail_at_cursor(Expect::Bare(r#"digit, white space or "}""#));
        }
        self.pos += 1;
        self.skip_space()?;
        if self.peek() != Some('{') {
            return self.fail_at_cursor(Expect::Follow {
                letter: false,
                next: Follow::Brace,
            });
        }
        self.pos += 1;
        let mut group = Vec::new();
        self.column_group(&mut group)?;
        if group.is_empty() {
            return Ok(());
        }
        for _ in 0..count.max(0) {
            if aligns.len() >= MAX_COLUMNS {
                break;
            }
            let room = MAX_COLUMNS - aligns.len();
            aligns.extend(group.iter().take(room));
        }
        Ok(())
    }
}
