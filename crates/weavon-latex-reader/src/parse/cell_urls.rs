//! The table cells of compat mode that hold a URL with a `%`.
//!
//! After `\url{a%b}`, Pandoc shows the rest of the row in the cell as well:
//! `\url{a%b} & c & d` gives the cells `a%b & c & d`, `c`, and `d`. The
//! repeated text ends at the line end.

use super::*;
use std::iter::Peekable;
use std::slice::Iter;

/// The bytes of text that all cells of a document can repeat, on top of one
/// time the input. A row that needs more repeats nothing.
const BASE_REPEATED_BYTES: usize = 200_000;

impl<'a, 'c> Cold<'_, 'a, 'c> {
    pub(super) fn repeat_cells_after_urls(&mut self, cells: &mut [Vec<Tok>], tab: Tok) {
        let mut row_bytes = 0usize;
        let mut bytes_after = 0usize;
        let mut repeats = Vec::new();
        for index in (0..cells.len()).rev() {
            let cell = &cells[index];
            if bytes_after > 0 && self.repeats_row(cell) {
                repeats.push(index);
                row_bytes = row_bytes.saturating_add(bytes_after);
            }
            let line = first_line(cell);
            if line.len() < cell.len() {
                bytes_after = 0;
            }
            bytes_after += tab.span.len() + line.iter().map(|tok| tok.span.len()).sum::<usize>();
        }
        let total = self.repeated_cell_bytes.saturating_add(row_bytes);
        if total > self.input.len() + BASE_REPEATED_BYTES {
            return;
        }
        self.repeated_cell_bytes = total;
        for index in repeats.into_iter().rev() {
            let (before, after) = cells.split_at_mut(index + 1);
            let Some(cell) = before.last_mut() else {
                continue;
            };
            for next in after {
                let line = first_line(next);
                cell.push(tab);
                cell.extend_from_slice(line);
                if line.len() < next.len() {
                    break;
                }
            }
        }
    }

    /// True when the last line of `cell` has a URL or a `\verb` with a `%`
    /// that no backslash escapes. One in an argument that Pandoc reads apart
    /// from the cell does not count, such as an argument of `\multicolumn`.
    fn repeats_row(&self, cell: &[Tok]) -> bool {
        let mut tokens = cell.iter().peekable();
        let mut open = 0usize;
        let mut found = false;
        let mut first = true;
        while let Some(tok) = tokens.next() {
            match tok.kind() {
                Kind::Space | Kind::Comment => continue,
                Kind::Newline | Kind::Par if open == 0 => found = false,
                Kind::Word => match self.tok_word(tok).unwrap_or_default() {
                    "begin" => open += 1,
                    "end" => open = open.saturating_sub(1),
                    "multicolumn" | "multirow" if first => return false,
                    "url" | "href" | "nolinkurl" | "verb" if open == 0 => {
                        while tokens.next_if(|tok| tok.tag() == KindTag::Space).is_some() {}
                        let _ = tokens.next_if(|tok| tok.tag() == KindTag::Open);
                        found |= tokens.peek().is_some_and(|tok| {
                            matches!(tok.kind(), Kind::Verb { .. })
                                && has_plain_percent(self.tok_text(tok))
                        });
                    }
                    name if self.takes_argument_apart(name) => skip_arguments(&mut tokens),
                    _ => {}
                },
                _ => {}
            }
            first = false;
        }
        found
    }

    /// True for a command whose arguments Pandoc does not read again as a
    /// part of the cell: a command that Pandoc does not know, and a macro
    /// with a parameter that is not in braces.
    fn takes_argument_apart(&self, name: &str) -> bool {
        let Some(definition) = self.macros.get(name) else {
            return name == "caption" || is_latex_unknown_command(name, false);
        };
        let mut nesting = 0usize;
        definition.body.iter().any(|tok| {
            match tok.kind() {
                Kind::Open => nesting += 1,
                Kind::Close => nesting = nesting.saturating_sub(1),
                _ => {}
            }
            nesting == 0 && matches!(tok.kind(), Kind::Param(_))
        })
    }
}

fn first_line(cell: &[Tok]) -> &[Tok] {
    cell.split(|tok| matches!(tok.tag(), KindTag::Newline | KindTag::Par))
        .next()
        .unwrap_or_default()
}

/// True when `text` has a `%` after an even number of backslashes.
fn has_plain_percent(text: &str) -> bool {
    let mut escaped = false;
    for byte in text.bytes() {
        match byte {
            b'%' if !escaped => return true,
            b'\\' => escaped = !escaped,
            _ => escaped = false,
        }
    }
    false
}

fn skip_arguments(tokens: &mut Peekable<Iter<'_, Tok>>) {
    let mut nesting = 0usize;
    let mut in_option = false;
    while let Some(tok) = tokens.next_if(|tok| {
        nesting > 0
            || in_option
            || matches!(
                tok.kind(),
                Kind::Space | Kind::Open | Kind::Other('*' | '[')
            )
    }) {
        match tok.kind() {
            Kind::Open => nesting += 1,
            Kind::Close => nesting = nesting.saturating_sub(1),
            Kind::Other('[') if nesting == 0 => in_option = true,
            Kind::Other(']') if nesting == 0 => in_option = false,
            _ => {}
        }
    }
}
