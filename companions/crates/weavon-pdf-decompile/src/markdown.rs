//! Write GitHub-flavored Markdown with `$` math and footnotes. Source text
//! never becomes markup: each special character is escaped.

use super::*;
use alloc::collections::BTreeMap;
use alloc::format;
use core::fmt::Write;
use core::ops::Range;

impl Table {
    pub fn grid(&self, f: &mut Fuel) -> Result<Vec<Vec<&str>>> {
        self.slots(f, |i| self.cells[i].text.as_str())
    }
    fn slots<'a>(
        &'a self,
        f: &mut Fuel,
        text: impl Fn(usize) -> &'a str,
    ) -> Result<Vec<Vec<&'a str>>> {
        let n = self.rows.checked_mul(self.columns).ok_or(Error::Limit)?;
        if n == 0 || n > 100_000 {
            return Err(Error::Limit);
        }
        charge(f, n, 64, 4)?;
        let mut grid = alloc::vec![alloc::vec!["";self.columns];self.rows];
        for (i, c) in self.cells.iter().enumerate() {
            f.step(1)?;
            let slot = grid
                .get_mut(c.row)
                .and_then(|r| r.get_mut(c.column))
                .ok_or(Error::Coverage)?;
            if !slot.is_empty() {
                return Err(Error::Coverage);
            }
            *slot = text(i);
        }
        Ok(grid)
    }
}

/// Labels of the footnotes, counted over the whole document. The key is the
/// block with the raised number, and that number.
type Labels<'a> = BTreeMap<(usize, &'a str), usize>;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Place {
    Text,
    Heading,
    Cell,
}

fn entity(text: &str) -> bool {
    let rest = &text[1..];
    rest.split_once(';').is_some_and(|(name, _)| {
        !name.is_empty()
            && name.len() <= 32
            && name
                .trim_start_matches('#')
                .bytes()
                .all(|b| b.is_ascii_alphanumeric())
    })
}
fn escape(out: &mut String, text: &str, place: Place) {
    let mut last = out.chars().next_back().unwrap_or(' ');
    for (i, c) in text.char_indices() {
        let next = || text[i + c.len_utf8()..].chars().next().unwrap_or(' ');
        match c {
            '<' => out.push_str("&lt;"),
            '&' if entity(&text[i..]) => out.push_str("&amp;"),
            '\\' | '`' | '*' | '[' | '$' | '~' => {
                out.push('\\');
                out.push(c)
            }
            '|' if place == Place::Cell => out.push_str("\\|"),
            '#' if place == Place::Heading => out.push_str("\\#"),
            '_' if !(last.is_alphanumeric() && next().is_alphanumeric()) => out.push_str("\\_"),
            c if c.is_control() => out.push(' '),
            _ => out.push(c),
        }
        last = c;
    }
}
/// Escape a character that would start a heading, a list, a quotation or a
/// rule at the beginning of a block.
fn escape_start(text: &str) -> String {
    let word = text.split_whitespace().next().unwrap_or("");
    let digits = word.bytes().take_while(u8::is_ascii_digit).count();
    let at = match word.as_bytes() {
        [b'#', ..] if word.bytes().all(|b| b == b'#') => 0,
        [b'>' | b'%' | b':' | b'=', ..] | [b'+' | b'-'] => 0,
        [b'-', ..] if text.bytes().all(|b| b == b'-' || b == b' ') => 0,
        [.., b'.' | b')'] if digits > 0 && digits + 1 == word.len() => digits,
        _ => return text.into(),
    };
    format!("{}\\{}", &text[..at], &text[at..])
}
fn tex(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\backslash "),
            '<' => out.push_str("\\lt "),
            '>' => out.push_str("\\gt "),
            '~' => out.push_str("\\sim "),
            '^' => out.push_str("\\wedge "),
            '{' | '}' | '%' | '&' | '#' | '_' | '$' => {
                out.push('\\');
                out.push(c)
            }
            _ => out.push(c),
        }
    }
}

impl Block {
    fn slice(&self, range: Range<usize>) -> Result<&str> {
        self.text.get(range).ok_or(Error::Coverage)
    }
    pub(crate) fn scripts(&self, range: &Range<usize>) -> impl Iterator<Item = &Inline> {
        self.inlines.iter().filter(move |s| {
            s.kind != InlineKind::Math && s.range.start >= range.start && s.range.end <= range.end
        })
    }
    fn formula(&self, range: Range<usize>) -> Result<String> {
        let mut out = String::new();
        let mut pos = range.start;
        for s in self.scripts(&range) {
            tex(&mut out, self.slice(pos..s.range.start)?);
            out.push(if s.kind == InlineKind::Subscript {
                '_'
            } else {
                '^'
            });
            out.push('{');
            tex(&mut out, self.slice(s.range.clone())?);
            out.push('}');
            pos = s.range.end;
        }
        tex(&mut out, self.slice(pos..range.end)?);
        Ok(out.trim().into())
    }
    fn equation(&self) -> Result<String> {
        let end = self.text.len();
        let Kind::Equation { bar: Some(bar) } = self.kind else {
            return self.formula(0..end);
        };
        Ok(format!(
            "\\frac{{{}}}{{{}}}",
            self.formula(0..bar)?,
            self.formula(bar..end)?
        ))
    }
    /// Write a part of the block with its scripts, notes and formulas.
    fn formatted(
        &self,
        index: usize,
        range: Range<usize>,
        place: Place,
        labels: &Labels<'_>,
    ) -> Result<String> {
        let mut out = String::new();
        let mut pos = range.start;
        for s in &self.inlines {
            if s.range.start < pos || s.range.end > range.end {
                continue;
            }
            escape(&mut out, self.slice(pos..s.range.start)?, place);
            let inner = self.slice(s.range.clone())?;
            let mut raised = |tag: &str| {
                let _ = write!(out, "<{tag}>");
                escape(&mut out, inner, place);
                let _ = write!(out, "</{tag}>");
            };
            match &s.kind {
                InlineKind::Superscript => raised("sup"),
                InlineKind::Subscript => raised("sub"),
                InlineKind::Note(marker) => match labels.get(&(index, marker.as_str())) {
                    Some(label) => {
                        let _ = write!(out, "[^{label}]");
                    }
                    None => raised("sup"),
                },
                InlineKind::Math => {
                    let _ = write!(out, "${}$", self.formula(s.range.clone())?);
                }
            }
            pos = s.range.end;
        }
        escape(&mut out, self.slice(pos..range.end)?, place);
        Ok(out.trim().into())
    }
    /// Write each table cell with its scripts.
    fn cells(&self, index: usize, table: &Table, labels: &Labels<'_>) -> Result<Vec<String>> {
        let mut pos = 0;
        let mut out = Vec::new();
        for cell in &table.cells {
            if cell.text.is_empty() {
                out.push(String::new());
                continue;
            }
            let start = pos + usize::from(pos > 0);
            pos = start + cell.text.len();
            if self.slice(start..pos)? != cell.text {
                return Err(Error::Coverage);
            }
            out.push(self.formatted(index, start..pos, Place::Cell, labels)?);
        }
        Ok(out)
    }
}

fn longest_ticks(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

impl RecoveredDoc {
    /// Write body content, omitting headers, footers and folios.
    pub fn markdown(&self, f: &mut Fuel) -> Result<String> {
        let mut labels = Labels::new();
        let mut body = Vec::new();
        for (i, b) in self.blocks.iter().enumerate() {
            charge(f, 1, 128, 32)?;
            if !b.kind.chrome() {
                body.push((i, b));
            }
            if let Kind::Footnote { marker, anchor } = &b.kind {
                let next = labels.len() + 1;
                labels.entry((*anchor, marker.as_str())).or_insert(next);
            }
        }
        let mut md = String::new();
        let mut fence = 0;
        let mut previous: Option<&Block> = None;
        for (at, &(i, b)) in body.iter().enumerate() {
            charge(f, b.text.len() + b.inlines.len() + 1, 96, 24)?;
            f.reserve(384)?;
            let code = b.kind == Kind::Code;
            let inside = previous.is_some_and(|p| p.kind == Kind::Code);
            if inside && !code {
                let _ = write!(md, "\n{}", "`".repeat(fence));
            }
            let item = |b: &Block| matches!(b.kind, Kind::Item { .. });
            if let Some(p) = previous {
                let tight = code && inside || item(p) && item(b);
                md.push_str(if tight { "\n" } else { "\n\n" })
            }
            previous = Some(b);
            let all = 0..b.text.len();
            let text = |range, place| b.formatted(i, range, place, &labels);
            match &b.kind {
                Kind::Heading(level) => {
                    let title = text(all, Place::Heading)?;
                    let _ = write!(md, "{} {title}", "#".repeat(usize::from(*level)));
                }
                Kind::Equation { .. } => {
                    let _ = write!(md, "$$\n{}\n$$", b.equation()?);
                }
                Kind::Image { digest } => {
                    let _ = write!(md, "![](images/{digest})");
                }
                Kind::Item {
                    depth,
                    ordered,
                    marker,
                } => {
                    charge(f, *depth, 12, 1)?;
                    md.push_str(&"    ".repeat(*depth));
                    let start = b.text.len() - b.text.trim_start().len();
                    let numbered = marker.ends_with(['.', ')'])
                        && marker[..marker.len() - 1]
                            .bytes()
                            .all(|b| b.is_ascii_digit());
                    if *ordered && !numbered {
                        let _ = write!(md, "- {}", text(all, Place::Text)?);
                    } else {
                        let rest = start + marker.len()..b.text.len();
                        let label = if *ordered { marker } else { "-" };
                        let rest = text(rest, Place::Text)?;
                        let _ = write!(md, "{label} {}", escape_start(&rest));
                    }
                }
                Kind::Code => {
                    if !inside {
                        let run = body[at..].iter().take_while(|(_, b)| b.kind == Kind::Code);
                        fence = 3;
                        for (_, b) in run {
                            f.step(b.text.len() + 1)?;
                            fence = fence.max(longest_ticks(&b.text) + 1);
                        }
                        let _ = writeln!(md, "{}", "`".repeat(fence));
                    }
                    md.push_str(&b.text)
                }
                Kind::Footnote { marker, anchor } => {
                    let label = labels
                        .get(&(*anchor, marker.as_str()))
                        .ok_or(Error::Coverage)?;
                    let rest = b.text.trim_start();
                    let rest = rest.strip_prefix(marker.as_str()).unwrap_or(rest);
                    let rest = rest.trim_start_matches(['.', ')', ' ']);
                    let start = b.text.len() - rest.len();
                    let note = text(start..b.text.len(), Place::Text)?;
                    let _ = write!(md, "[^{label}]: {}", escape_start(&note));
                }
                Kind::Quote | Kind::Sidenote => {
                    let _ = write!(md, "> {}", escape_start(&text(all, Place::Text)?));
                }
                Kind::Table(t) => {
                    let cells = b.cells(i, t, &labels)?;
                    for (row, line) in t.slots(f, |i| &cells[i])?.iter().enumerate() {
                        md.push_str(if row > 0 { "\n|" } else { "|" });
                        for text in line {
                            let _ = write!(md, " {text} |");
                        }
                        if row == 0 {
                            md.push_str("\n|");
                            for j in 0..t.columns {
                                md.push_str(if t.decimal_columns.contains(&j) {
                                    " ---: |"
                                } else {
                                    " --- |"
                                })
                            }
                        }
                    }
                }
                _ => md.push_str(&escape_start(&text(all, Place::Text)?)),
            }
        }
        if previous.is_some_and(|p| p.kind == Kind::Code) {
            let _ = write!(md, "\n{}", "`".repeat(fence));
        }
        if !md.is_empty() {
            md.push('\n')
        }
        Ok(md)
    }
}
