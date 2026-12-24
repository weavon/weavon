use super::*;
use weavon_core::FormatId;

/// `fixPunct`: the punctuation where two parts meet, by the table of
/// `citeproc-js`.
///
/// The loop reads only the characters at the edges and changes the parts in
/// place. A part loses its empty `Str` elements
/// before its first change, as `removeEmptyStrs` does after each change.
pub fn fix_punct(parts: Vec<Vec<Inline>>) -> Vec<Vec<Inline>> {
    let mut out: Vec<Vec<Inline>> = Vec::with_capacity(parts.len());
    let mut rest = parts.into_iter();
    let Some(mut x) = rest.next() else {
        return out;
    };
    let mut x_clean = false;
    for mut y in rest {
        let mut y_clean = false;
        loop {
            let y_start = first_char(&y).unwrap_or('\u{FFFD}');
            let x_last = last_char(&x).unwrap_or('\u{FFFD}');
            let x_end = if y_start == '.' {
                terminal_before_quote(&x).unwrap_or(x_last)
            } else {
                x_last
            };
            let changed = match punct_rule(x_end, y_start) {
                Keep::Both => false,
                Keep::First => {
                    clean_once(&mut y, &mut y_clean);
                    let mut changed = false;
                    drop_start(&|c| c == y_start, &mut y, &mut true, &mut changed);
                    changed
                }
                Keep::Second => {
                    clean_once(&mut x, &mut x_clean);
                    let mut changed = false;
                    drop_end(&|c| c == x_end, &mut x, &mut true, &mut changed);
                    changed
                }
            };
            if !changed {
                break;
            }
        }
        out.push(std::mem::replace(&mut x, y));
        x_clean = y_clean;
    }
    out.push(x);
    out
}

fn clean_once(inlines: &mut Vec<Inline>, clean: &mut bool) {
    if !*clean {
        remove_empty_strs(inlines);
        *clean = true;
    }
}

/// The first character of `stringify`.
pub(super) fn first_char(inlines: &[Inline]) -> Option<char> {
    let first = match inlines.first()? {
        Inline::Str(text) => text.chars().next(),
        _ => None,
    };
    crate::eval::step();
    first.or_else(|| EdgeChars::forward(inlines).next())
}

/// The last character of `stringify`.
fn last_char(inlines: &[Inline]) -> Option<char> {
    let last = match inlines.last()? {
        Inline::Str(text) => text.chars().next_back(),
        _ => None,
    };
    crate::eval::step();
    last.or_else(|| EdgeChars::backward(inlines).next())
}

/// The characters of `stringify`, from the start or from the end.
struct EdgeChars<'a> {
    pub(super) pending: Vec<Piece<'a>>,
    current: std::str::Chars<'a>,
    forward: bool,
}

impl<'a> EdgeChars<'a> {
    fn forward(inlines: &'a [Inline]) -> EdgeChars<'a> {
        EdgeChars {
            pending: inlines.iter().rev().map(Piece::Inline).collect(),
            current: "".chars(),
            forward: true,
        }
    }

    fn backward(inlines: &'a [Inline]) -> EdgeChars<'a> {
        EdgeChars {
            pending: inlines.iter().map(Piece::Inline).collect(),
            current: "".chars(),
            forward: false,
        }
    }
}

impl<'a> Iterator for EdgeChars<'a> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        loop {
            let next = if self.forward {
                self.current.next()
            } else {
                self.current.next_back()
            };
            if next.is_some() {
                crate::eval::step();
                return next;
            }
            crate::eval::step();
            let inline = match self.pending.pop()? {
                Piece::Text(text) => {
                    self.current = text.chars();
                    continue;
                }
                Piece::Inline(inline) => inline,
            };
            match inline {
                Inline::Space | Inline::SoftBreak | Inline::LineBreak => self.current = " ".chars(),
                Inline::Str(text) | Inline::Math(_, text) => {
                    self.current = text.chars();
                }
                Inline::Code(b) => {
                    let (_, text) = &**b;
                    self.current = text.chars();
                }
                Inline::RawInline(b) if b.0.0 == FormatId::Html && b.1.starts_with("<br") => {
                    self.current = " ".chars();
                }
                Inline::Quoted(kind, parts) => {
                    let (open, close) = match kind {
                        QuoteType::SingleQuote => ("\u{2018}", "\u{2019}"),
                        QuoteType::DoubleQuote => ("\u{201C}", "\u{201D}"),
                    };
                    let (first, last) = if self.forward {
                        (open, close)
                    } else {
                        (close, open)
                    };
                    self.pending.push(Piece::Text(last));
                    self.push_parts(parts);
                    self.pending.push(Piece::Text(first));
                }
                other => {
                    if let Some(parts) = children(other) {
                        self.push_parts(parts);
                    }
                }
            }
        }
    }
}

impl<'a> EdgeChars<'a> {
    fn push_parts(&mut self, parts: &'a [Inline]) {
        if self.forward {
            self.pending.extend(parts.iter().rev().map(Piece::Inline));
        } else {
            self.pending.extend(parts.iter().map(Piece::Inline));
        }
    }
}

#[derive(Clone, Copy)]
enum Keep {
    First,
    Second,
    Both,
}

fn punct_rule(x: char, y: char) -> Keep {
    match (x, y) {
        ('!', '.' | ':')
        | ('?', '.' | ':')
        | (':', '.')
        | (';', ':' | '.')
        | ('!', '!')
        | ('?', '?')
        | ('.', '.')
        | (':', ':')
        | (';', ';')
        | (',', ',') => Keep::First,
        (':' | ';', '!' | '?') | (' ', ' ' | ',' | '.') => Keep::Second,
        _ => Keep::Both,
    }
}

/// The last character of the text before closing quotes and spaces at the end.
fn terminal_before_quote(inlines: &[Inline]) -> Option<char> {
    let mut chars = EdgeChars::backward(inlines).skip_while(|c| haskell::is_space(*c));
    if !is_quote_like(chars.next()?) {
        return None;
    }
    chars.find(|c| !(haskell::is_space(*c) || is_quote_like(*c)))
}

/// `"`, `'` or the general category Pf.
fn is_quote_like(c: char) -> bool {
    matches!(
        c,
        '"' | '\''
            | '\u{BB}'
            | '\u{2019}'
            | '\u{201D}'
            | '\u{203A}'
            | '\u{2E03}'
            | '\u{2E05}'
            | '\u{2E0A}'
            | '\u{2E0D}'
            | '\u{2E1D}'
            | '\u{2E21}'
    )
}
