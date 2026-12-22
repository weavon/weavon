//! The plain text form of TeX math source.

/// The deepest group nesting that the cleanup follows. Deeper groups become
/// their text with no commands.
const MAX_DEPTH: usize = 32;

/// Returns a readable text form of TeX math source.
pub(crate) fn tex_to_text(source: &str) -> String {
    let mut out = String::new();
    clean(source, 0, &mut out);
    let mut text = String::with_capacity(out.len());
    for word in out.split_whitespace() {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(word);
    }
    text
}

fn clean(source: &str, depth: usize, out: &mut String) {
    if depth > MAX_DEPTH {
        out.extend(source.chars().filter(|c| !matches!(c, '{' | '}' | '\\')));
        return;
    }
    let mut rest = source;
    while let Some(c) = rest.chars().next() {
        let after = rest.get(c.len_utf8()..).unwrap_or("");
        match c {
            '\\' => {
                let (name, tail) = command(after);
                rest = tail;
                apply(name, &mut rest, depth, out);
            }
            '{' => {
                let (inner, tail) = group(rest);
                clean(inner, depth + 1, out);
                rest = tail;
            }
            '}' => rest = after,
            '^' | '_' => {
                let (argument, tail) = argument(after);
                rest = tail;
                let mut text = String::new();
                clean(argument, depth + 1, &mut text);
                script(c, text.trim(), out);
            }
            '~' | '&' => {
                out.push(' ');
                rest = after;
            }
            _ => {
                out.push(c);
                rest = after;
            }
        }
    }
}

/// Splits a command name from the text after a backslash.
fn command(text: &str) -> (&str, &str) {
    let letters = text
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(text.len());
    if letters > 0 {
        return text.split_at(letters);
    }
    match text.chars().next() {
        Some(c) => text.split_at(c.len_utf8()),
        None => ("", ""),
    }
}

/// Splits a balanced `{...}` group from text that starts with `{`. Returns
/// the inner text and the text after the group.
fn group(text: &str) -> (&str, &str) {
    let mut depth = 0usize;
    let mut escaped = false;
    for (index, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return (
                        text.get(1..index).unwrap_or(""),
                        text.get(index + 1..).unwrap_or(""),
                    );
                }
            }
            _ => {}
        }
    }
    (text.get(1..).unwrap_or(""), "")
}

/// Splits one argument: a group, a command, or one character.
fn argument(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    match text.chars().next() {
        Some('{') => group(text),
        Some('\\') => {
            let (name, _) = command(text.get(1..).unwrap_or(""));
            text.split_at_checked(1 + name.len()).unwrap_or((text, ""))
        }
        Some(c) => text.split_at_checked(c.len_utf8()).unwrap_or((text, "")),
        None => ("", ""),
    }
}

fn script(kind: char, text: &str, out: &mut String) {
    if kind == '^' {
        weavon_ast::match_name! { text,
            "1" => return out.push('\u{B9}'),
            "2" => return out.push('\u{B2}'),
            "3" => return out.push('\u{B3}'),
            "'" | "\u{2032}" => return out.push('\''),
            _ => {}
        }
    }
    out.push(kind);
    if text.chars().count() <= 1 {
        out.push_str(text);
    } else {
        out.push('(');
        out.push_str(text);
        out.push(')');
    }
}

fn apply(name: &str, rest: &mut &str, depth: usize, out: &mut String) {
    let take = |rest: &mut &str| {
        let (argument, tail) = argument(rest);
        *rest = tail;
        let mut text = String::new();
        clean(argument, depth + 1, &mut text);
        text.trim().to_owned()
    };
    weavon_ast::match_name! { name,
        "frac" | "dfrac" | "tfrac" | "cfrac" => {
            let numerator = take(rest);
            let denominator = take(rest);
            out.push_str(&wrap(&numerator));
            out.push('/');
            out.push_str(&wrap(&denominator));
        },
        "sqrt" => {
            if let Some(tail) = rest.trim_start().strip_prefix('[') {
                *rest = tail.split_once(']').map_or("", |(_, after)| after);
            }
            let radicand = take(rest);
            out.push_str("sqrt(");
            out.push_str(&radicand);
            out.push(')');
        },
        "text" | "textrm" | "textit" | "textbf" | "textsf" | "texttt" | "mathrm" | "mathit"
        | "mathbf" | "mathsf" | "mathtt" | "mathcal" | "mathbb" | "mathfrak" | "boldsymbol"
        | "bm" | "operatorname" | "mbox" | "hbox" | "emph" | "overline" | "underline" | "hat"
        | "bar" | "vec" | "tilde" | "dot" | "ddot" => out.push_str(&take(rest)),
        "left" | "right" | "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl" | "Bigr"
        | "displaystyle" | "textstyle" | "scriptstyle" | "limits" | "nolimits" | "!" => {},
        "," | ";" | ":" | " " | "quad" | "qquad" | "enspace" | "thinspace" | "\\" => out.push(' '),
        "{" | "}" | "%" | "$" | "&" | "#" | "_" | "|" => out.push_str(name),
        _ => match symbol(name) {
            Some(text) => out.push_str(text),
            None if name.is_empty() => {}
            None => {
                if out.chars().last().is_some_and(char::is_alphanumeric) {
                    out.push(' ');
                }
                out.push_str(name);
                if rest.chars().next().is_some_and(char::is_alphanumeric) {
                    out.push(' ');
                }
            }
        },
    }
}

fn wrap(text: &str) -> String {
    if text.chars().count() <= 1 || text.chars().all(char::is_alphanumeric) {
        text.to_owned()
    } else {
        weavon_ast::join_text!("(", text, ")")
    }
}

fn symbol(name: &str) -> Option<&'static str> {
    Some(weavon_ast::match_name! { name,
        "cdot" | "cdotp" => "\u{B7}",
        "times" => "\u{D7}",
        "div" => "\u{F7}",
        "pm" => "\u{B1}",
        "mp" => "-+",
        "lt" | "less" => " < ",
        "gt" | "greater" => " > ",
        "le" | "leq" => " \u{2264} ",
        "ge" | "geq" => " \u{2265} ",
        "ne" | "neq" => " \u{2260} ",
        "approx" => " \u{2248} ",
        "sim" => " ~ ",
        "equiv" => " \u{2261} ",
        "to" | "rightarrow" | "longrightarrow" => " \u{2192} ",
        "leftarrow" | "gets" | "longleftarrow" => " \u{2190} ",
        "leftrightarrow" => " \u{2194} ",
        "Rightarrow" | "implies" => " \u{21D2} ",
        "Leftarrow" => " \u{21D0} ",
        "Leftrightarrow" | "iff" => " \u{21D4} ",
        "infty" => "\u{221E}",
        "sum" => "\u{2211}",
        "prod" => "\u{220F}",
        "int" => "\u{222B}",
        "partial" => "\u{2202}",
        "nabla" => "\u{2207}",
        "in" => "\u{2208}",
        "notin" => "\u{2209}",
        "forall" => "\u{2200}",
        "exists" => "\u{2203}",
        "emptyset" | "varnothing" => "\u{2205}",
        "ldots" | "dots" | "cdots" | "dotsc" | "dotsb" => "\u{2026}",
        "circ" | "degree" => "\u{B0}",
        "prime" => "'",
        "neg" | "lnot" => "\u{AC}",
        "langle" => "<",
        "rangle" => ">",
        "vert" | "lvert" | "rvert" | "mid" => "|",
        "Vert" | "lVert" | "rVert" => "||",
        "ast" | "star" => "*",
        "land" | "wedge" => "\u{2227}",
        "lor" | "vee" => "\u{2228}",
        "cap" => "\u{2229}",
        "cup" => "\u{222A}",
        "mu" => "\u{B5}",
        _ => return None,
    })
}
