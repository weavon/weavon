//! Fences in a row of MathML tokens.

use weavon_ast::slicing::SliceExt as _;

use super::{Tok, drop_empty_rows, render_tokens};

/// The most open fences around a token. Each one copies its content again.
const MAX_OPEN: usize = 256;

/// Makes one token of each fence in a row. An open fence without its
/// close fence reaches to the end of the row, and a close fence without
/// its open fence starts after the fence before it.
pub(super) fn resolve_fences(tokens: Vec<Tok>) -> Vec<Tok> {
    let first = tokens.iter().position(Tok::has_place);
    let last = tokens.iter().rposition(Tok::has_place);
    let mut row = Vec::with_capacity(tokens.len());
    // The open fences around `row`, each with the row before it.
    let mut open: Vec<(String, Vec<Tok>)> = Vec::new();
    for (index, token) in tokens.into_iter().enumerate() {
        let token = match token {
            Tok::Bar(tex) if first != last && first == Some(index) => Tok::Open(tex.to_owned()),
            Tok::Bar(tex) if first != last && last == Some(index) || tex == "\\|" => {
                Tok::Close(tex.to_owned())
            }
            token => token,
        };
        match token {
            Tok::Open(left) if open.len() < MAX_OPEN => {
                open.push((left, std::mem::take(&mut row)));
            }
            Tok::Close(right) => match open.pop() {
                Some((left, outer)) => {
                    let content = std::mem::replace(&mut row, outer);
                    row.push(Tok::Fence(fence(&left, &right, content)));
                }
                None => close_row(&mut row, Tok::Close(right)),
            },
            Tok::Script(script) => match row.pop() {
                // Pandoc makes a subscript of each script of a dividing bar.
                Some(bar @ Tok::Bar(_)) => {
                    let script = script.replacen('^', "_", 1);
                    row.extend([bar, Tok::Compound(format!("{{}}{script}"))]);
                }
                Some(close) => row.push(Tok::Fence(close.text().to_owned() + &script)),
                None => row.push(Tok::Compound(format!("{{}}{script}"))),
            },
            token => row.push(token),
        }
    }
    while let Some((left, outer)) = open.pop() {
        let content = std::mem::replace(&mut row, outer);
        row.push(if content.is_empty() {
            Tok::Open(left)
        } else {
            Tok::Fence(fence(&left, ".", content))
        });
    }
    row
}

/// Tells whether the bar at `index` divides the content of a fence. A bar
/// between two fences is a symbol.
fn is_middle(content: &[Tok], index: usize) -> bool {
    matches!(content.get(index), Some(Tok::Bar(_)))
        && (index > 0 && !content.at(index - 1).is_fence()
            || content.get(index + 1).is_some_and(|next| !next.is_fence()))
}

pub(super) fn has_middle(content: &[Tok]) -> bool {
    (0..content.len()).any(|index| is_middle(content, index))
}

/// Adds `close`, which no open fence precedes, to `row`.
fn close_row(row: &mut Vec<Tok>, close: Tok) {
    let start = row.iter().rposition(Tok::is_fence).map_or(0, |k| k + 1);
    let content = row.split_off(start);
    row.push(if content.is_empty() {
        close
    } else {
        Tok::Fence(fence(".", close.text(), content))
    });
}

pub(super) fn fence(left: &str, right: &str, content: Vec<Tok>) -> String {
    if content.is_empty() {
        return format!("{{{}}}", plain_fence(left, right, content));
    }
    if let [Tok::Raw(tex)] = content.as_slice()
        && let Some(rows) = tex.strip_prefix("\\begin{matrix}")
        && let Some(rows) = rows.strip_suffix("\\end{matrix}")
        && let Some(environment) = match (left, right) {
            ("(", ")") => Some("pmatrix"),
            ("\\lbrack", "\\rbrack") => Some("bmatrix"),
            ("\\{", "\\}") => Some("Bmatrix"),
            _ => None,
        }
    {
        return format!("\\begin{{{environment}}}{rows}\\end{{{environment}}}");
    }
    let is_simple = |delimiter| matches!(delimiter, "(" | ")" | "\\lbrack" | "\\rbrack" | "|");
    let is_tall = |token: &Tok| {
        token.is_fence()
            || matches!(
                token,
                Tok::Raw(_) | Tok::Compound(_) | Tok::Func(_) | Tok::Text(_) | Tok::Empty
            )
    };
    if is_simple(left) && is_simple(right) && !has_middle(&content) && !content.iter().any(is_tall)
    {
        plain_fence(left, right, content)
    } else {
        stretched_fence(left, right, content)
    }
}

pub(super) fn stretched_fence(left: &str, right: &str, mut content: Vec<Tok>) -> String {
    let middles: Vec<usize> = (0..content.len())
        .filter(|&index| is_middle(&content, index))
        .collect();
    for index in middles {
        if let Some(bar) = content.get_mut(index) {
            *bar = Tok::Rel("\\middle|".to_owned());
        }
    }
    let tex = render_tokens(&content);
    let tex = tex.strip_prefix(' ').unwrap_or(&tex);
    let space = if tex.is_empty() { "" } else { " " };
    format!("\\left{left} {tex}{space}\\right{right}")
}

pub(super) fn plain_fence(left: &str, right: &str, mut content: Vec<Tok>) -> String {
    let delimiter = |tex: &str| Tok::Raw(if tex == "." { "" } else { tex }.to_owned());
    content.insert(0, delimiter(left));
    content.push(delimiter(right));
    drop_empty_rows(&mut content);
    render_tokens(&content)
}
