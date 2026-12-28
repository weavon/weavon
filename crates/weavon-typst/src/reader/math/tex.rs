//! The TeX text of one item and of its scripts, rows and delimiters.

use super::super::symbols;
#[derive(PartialEq)]
pub(super) enum Class {
    Ordinary,
    /// An item with a space on each side.
    Binary,
    /// An item that needs braces when it has scripts.
    Call,
    /// A [`Class::Call`] with a space before it.
    BinaryCall,
    /// An item that needs braces when it has scripts or neighbours.
    Braced,
    /// An item that takes scripts above and below.
    Limits,
    /// An item with a space before it.
    Spaced,
    /// A command that needs no space before a letter.
    Tight,
}

pub(super) struct Atom {
    pub(super) tex: String,
    pub(super) group: Option<String>,
    pub(super) class: Class,
    pub(super) relation: bool,
}

impl Atom {
    pub(super) fn new(tex: impl Into<String>, class: Class) -> Self {
        Self {
            tex: tex.into(),
            group: None,
            class,
            relation: false,
        }
    }
    pub(super) fn ordinary(tex: impl Into<String>) -> Self {
        Self::new(tex, Class::Ordinary)
    }
    pub(super) fn symbol(symbol: &str) -> Self {
        let Some(c) = only_char(symbol) else {
            return Self::ordinary(symbol);
        };
        if let Some(tex) = space_symbol(c) {
            let tight = !matches!(c, '\u{2002}' | '\u{2003}' | '\u{2007}' | '\u{2009}');
            return Self::new(tex, if tight { Class::Tight } else { Class::Ordinary });
        }
        let Some((tex, spaced)) = symbols::character(c) else {
            return Self {
                relation: in_ranges(RELATIONS, c),
                ..Self::ordinary(symbol)
            };
        };
        if tex.starts_with('^') {
            return Self::ordinary(weavon_data::concat3("{", tex, "}"));
        }
        if let Some(tex) = tex.strip_prefix('{').and_then(|tex| tex.strip_suffix('}')) {
            return Self::new(tex, Class::Braced);
        }
        let class = if spaced {
            Class::Binary
        } else {
            Class::Ordinary
        };
        Self {
            relation: in_ranges(RELATIONS, c),
            ..Self::new(if tex.is_empty() { symbol } else { tex }, class)
        }
    }
    pub(super) fn inner(&self) -> &str {
        trim_tex(self.group.as_deref().unwrap_or(&self.tex))
    }
}

/// The relations and arrows, which take scripts above and below. The first
/// character of a range and the character after the range are a pair.
const RELATIONS: &[u16] = &[
    0x3c, 0x3f, 0x2020, 0x2022, 0x204f, 0x2051, 0x2190, 0x21b4, 0x21b6, 0x21b8, 0x21ba, 0x2200,
    0x2208, 0x220e, 0x221d, 0x221e, 0x2223, 0x2227, 0x2234, 0x2238, 0x2239, 0x223e, 0x2241, 0x228c,
    0x228f, 0x2293, 0x22a2, 0x22a4, 0x22a5, 0x22b9, 0x22c8, 0x22c9, 0x22cd, 0x22ce, 0x22d0, 0x22d2,
    0x22d4, 0x2300, 0x2322, 0x2324, 0x233f, 0x2340, 0x237c, 0x237d, 0x23b0, 0x23b2, 0x27c2, 0x27cc,
    0x27cd, 0x27ce, 0x27d2, 0x27d5, 0x27da, 0x27e0, 0x27f0, 0x2800, 0x2900, 0x2980, 0x29ce, 0x29d6,
    0x29df, 0x29e0, 0x29e1, 0x29e2, 0x29e3, 0x29e7, 0x29f4, 0x29f5, 0x2a59, 0x2a5a, 0x2a66, 0x2a71,
    0x2a73, 0x2ae1, 0x2ae2, 0x2af1, 0x2af2, 0x2af4, 0x2af7, 0x2afb, 0x2b00, 0x2b12, 0x2b30, 0x2b4d,
    0x2b95, 0x2b96,
];

/// The symbols that are an accent when an argument follows, in the same form.
const ACCENTS: &[u16] = &[
    0x2e, 0x2f, 0x5e, 0x61, 0x7e, 0x7f, 0xa8, 0xa9, 0xaf, 0xb0, 0xb4, 0xb5, 0xb7, 0xb8, 0x2c7,
    0x2c8, 0x2d8, 0x2d9, 0x2dd, 0x2de, 0x2012, 0x2015, 0x20db, 0x20dd, 0x2190, 0x21a8, 0x21a9,
    0x21b0, 0x21b6, 0x21b8, 0x21ba, 0x21c4, 0x21cd, 0x21de, 0x21e0, 0x21ea, 0x21f3, 0x21f4, 0x2212,
    0x2214, 0x2218, 0x221a, 0x2238, 0x223a, 0x223c, 0x223e, 0x2241, 0x2248, 0x224b, 0x224d, 0x229f,
    0x22a0, 0x22a1, 0x22a2, 0x22c5, 0x22c6, 0x22cd, 0x22ce, 0x25cb, 0x25cd, 0x25cf, 0x25d0, 0x25ef,
    0x25f0, 0x26ac, 0x26ad, 0x27a1, 0x27a2, 0x27f0, 0x27f2, 0x27f5, 0x2800, 0x2905, 0x2908, 0x290a,
    0x290c, 0x2911, 0x2914, 0x2921, 0x2927, 0x2934, 0x2938, 0x294a, 0x2962, 0x2972, 0x2973, 0x2981,
    0x2982, 0x2a3a, 0x2a3b, 0x2a6a, 0x2a6b, 0x2b00, 0x2b0e, 0x2b24, 0x2b25, 0x2b33, 0x2b34, 0x2b36,
    0x2b37, 0x2b38, 0x2b39, 0x2b45, 0x2b47, 0x2b49, 0x2b4a, 0x2b8c, 0x2b90, 0x2e3a, 0x2e3c, 0x301c,
    0x301d, 0x3030, 0x3031,
];

fn in_ranges(ranges: &[u16], c: char) -> bool {
    u16::try_from(u32::from(c)).is_ok_and(|c| ranges.partition_point(|&bound| bound <= c) % 2 == 1)
}

pub(super) fn only_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    chars.next().filter(|_| chars.next().is_none())
}

/// Removes the outer spaces. The space of the command `\ ` stays.
pub(super) fn trim_tex(tex: &str) -> &str {
    let tex = tex.trim_start();
    let end = tex.trim_end();
    let escapes = end.len() - end.trim_end_matches('\\').len();
    let space = usize::from(escapes % 2 == 1 && end.len() < tex.len());
    weavon_core::shared::str_to(tex, end.len() + space)
}

/// The TeX of a symbol that is a space.
fn space_symbol(c: char) -> Option<&'static str> {
    Some(match c {
        ' ' => "\\ ",
        '\u{a0}' => "~",
        '\u{2002}' | '\u{2007}' => "\\enspace",
        '\u{2003}' => "\\quad",
        '\u{2004}' => "\\;",
        '\u{2005}' => "\\:",
        '\u{2006}' | '\u{2008}' | '\u{2009}' | '\u{200a}' | '\u{202f}' => "\\,",
        '\u{200b}' => "\\hspace{0pt}",
        '\u{2061}'..='\u{2064}' => "",
        _ => return None,
    })
}

/// The close delimiter of an open delimiter that is a function.
pub(super) fn closing(open: char) -> Option<&'static str> {
    Some(match open {
        '(' => ")",
        '[' => "]",
        '{' => "}",
        '|' => "|",
        '‖' => "‖",
        '⟨' => "⟩",
        '⟪' => "⟫",
        '⟦' => "⟧",
        '⌈' => "⌉",
        '⌊' => "⌋",
        '⧘' => "⧙",
        '⧚' => "⧛",
        '❲' => "❳",
        _ => return None,
    })
}

/// The body between an open delimiter and its close delimiter.
pub(super) fn pair(open: char, close: &str, inner: &str) -> String {
    let left = Atom::symbol(open.encode_utf8(&mut [0; 4])).tex;
    let right = Atom::symbol(close).tex;
    if left.starts_with(['\\', '|', '(']) {
        let tall = !matches!(open, '(' | '[' | '|') || is_tall(inner);
        delimited(&left, inner, &right, tall)
    } else {
        weavon_data::concat5("\\left. ", &left, inner, " \\right.", &right)
    }
}

/// The body with a symbol as an accent above it.
pub(super) fn accented(accent: char, body: &str) -> Option<String> {
    let command = match accent {
        '´' => "acute",
        '`' => "grave",
        '^' => "hat",
        '¯' => "overline",
        '˘' => "breve",
        '¨' => "ddot",
        '⋅' => "dot",
        '\u{20db}' => "dddot",
        '\u{20dc}' => "ddddot",
        '∼' => tilde(body),
        _ if in_ranges(ACCENTS, accent) => {
            let symbol = Atom::symbol(accent.encode_utf8(&mut [0; 4])).tex;
            return Some(weavon_data::concat5("\\overset{", &symbol, "}{", body, "}"));
        }
        _ => return None,
    };
    Some(weavon_data::concat5("\\", command, "{", body, "}"))
}

/// The tilde command for the width of the body.
pub(super) fn tilde(body: &str) -> &'static str {
    let letter = body
        .strip_prefix("\\math")
        .and_then(|styled| styled.split_once('{'))
        .and_then(|(_, letter)| letter.strip_suffix('}'))
        .unwrap_or(body);
    let command = letter
        .strip_prefix('\\')
        .is_some_and(|name| name.bytes().all(|b| b.is_ascii_alphabetic()));
    if command || only_char(letter).is_some() {
        "tilde"
    } else {
        "widetilde"
    }
}

/// The item with its scripts.
pub(super) fn scripts(mut base: Atom, mut sub: Option<String>, mut sup: Option<String>) -> Atom {
    if sub.is_none() && sup.is_none() {
        return base;
    }
    if matches!(base.class, Class::Call | Class::BinaryCall | Class::Braced) {
        base.tex = weavon_data::concat3("{", &base.tex, "}");
    }
    if base.tex.is_empty() {
        base.tex.push_str("{}");
    }
    let spaced = base.class == Class::Binary && !base.relation || base.class == Class::Spaced;
    if is_operator_with_limits(&base.tex)
        || base.class == Class::Limits
            && (is_big(&base.tex) || operator(base.tex.trim_start_matches('\\')).is_some())
    {
        base.tex.push_str("\\limits");
    } else if base.relation || base.class == Class::Limits {
        for (command, arg) in [("\\overset{", sup.take()), ("\\underset{", sub.take())] {
            if let Some(arg) = arg {
                base.tex = weavon_data::concat5(command, &arg, "}{", &base.tex, "}");
            }
        }
    }
    for (mark, arg) in [("_{", sub), ("^{", sup)] {
        if let Some(arg) = arg {
            if mark == "^{" && arg == "'" {
                base.tex.push('\'');
                continue;
            }
            base.tex.push_str(&weavon_data::concat3(mark, &arg, "}"));
        }
    }
    Atom::new(
        base.tex,
        if spaced {
            Class::Spaced
        } else {
            Class::Ordinary
        },
    )
}

pub(super) fn join_rows(rows: Vec<Vec<String>>) -> String {
    let mut out = String::new();
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            out.push_str(" \\\\\n");
        }
        for (column, cell) in row.into_iter().enumerate() {
            if column > 0 {
                out.push_str(if out.ends_with(' ') { "& " } else { " & " });
            }
            out.push_str(&cell);
        }
    }
    out
}

pub(super) fn environment(name: &str, rows: Vec<Vec<String>>) -> String {
    weavon_data::concat_slices(&[
        "\\begin{",
        name,
        "}\n",
        &join_rows(rows),
        "\n\\end{",
        name,
        "}",
    ])
}

/// The command of an operator name.
pub(super) fn operator(name: &str) -> Option<String> {
    if weavon_data::cold::contains_line(weavon_data::cold::TYPST_MATH_OPS, name)
        || weavon_ast::is_name!(name, "hom" | "Pr")
    {
        Some(weavon_data::concat2("\\", name))
    } else if weavon_ast::is_name!(
        name,
        "csch" | "ctg" | "id" | "lcm" | "im" | "sech" | "sinc" | "tg" | "tr"
    ) {
        Some(weavon_data::concat3("\\operatorname{", name, "}"))
    } else {
        None
    }
}

fn is_operator_with_limits(tex: &str) -> bool {
    weavon_ast::is_name!(
        tex,
        "\\lim"
            | "\\liminf"
            | "\\limsup"
            | "\\max"
            | "\\min"
            | "\\sup"
            | "\\inf"
            | "\\det"
            | "\\gcd"
            | "\\Pr"
    )
}

/// A large operator, which takes `\limits`.
fn is_big(tex: &str) -> bool {
    weavon_ast::is_name!(
        tex,
        "\\sum"
            | "\\prod"
            | "\\coprod"
            | "\\int"
            | "\\bigcup"
            | "\\bigcap"
            | "\\bigvee"
            | "\\bigwedge"
    )
}

/// A body with brackets that TeX must make larger.
pub(super) fn is_tall(inner: &str) -> bool {
    inner.contains(['^', '_', '(', '{', '|']) || inner.contains("\\lbrack")
}

pub(super) fn delimited(open: &str, inner: &str, close: &str, tall: bool) -> String {
    if tall {
        let inner = inner.trim();
        let space = if inner.is_empty() { "" } else { " " };
        weavon_data::concat_slices(&["\\left", open, " ", inner, space, "\\right", close])
    } else {
        let letter = inner.starts_with(|c: char| c.is_ascii_alphanumeric());
        let space = if letter && is_control(open) { " " } else { "" };
        weavon_data::concat4(open, space, inner, close)
    }
}

/// A command that needs a space before a letter or a digit.
pub(super) fn is_control(tex: &str) -> bool {
    tex.rsplit_once('\\').is_some_and(|(_, name)| {
        name.len() == 1 && name != " "
            || !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphabetic())
    })
}

pub(super) fn is_function(name: &str) -> bool {
    weavon_data::cold::lookup(weavon_data::cold::TYPST_MATH_STYLE, name).is_some()
        || weavon_ast::is_name!(
            name,
            "text"
                | "sqrt"
                | "root"
                | "frac"
                | "binom"
                | "round"
                | "floor"
                | "ceil"
                | "norm"
                | "abs"
                | "limits"
                | "scripts"
                | "cancel"
                | "display"
                | "inline"
                | "script"
                | "sscript"
                | "mid"
                | "stretch"
                | "class"
                | "op"
                | "arrow"
                | "overbrace"
                | "underbrace"
                | "overbracket"
                | "underbracket"
                | "overparen"
                | "underparen"
                | "accent"
                | "lr"
                | "attach"
                | "mat"
                | "vec"
                | "cases"
        )
}

/// The TeX of a horizontal space. Pandoc gives one width to each other unit.
pub(super) fn space(size: &str) -> String {
    let end = size
        .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%')
        .len();
    let number = weavon_core::shared::str_to(size, end)
        .parse()
        .unwrap_or(0f64);
    let units = match weavon_core::shared::str_from(size, end) {
        "em" => (number * 18.).floor(),
        "pt" => (number * 1.5).floor(),
        _ => 6.,
    };
    match units as i64 {
        0 => " ".into(),
        18 => "\\quad".into(),
        36 => "\\qquad".into(),
        units => weavon_ast::join_text!("\\mspace{", units, "mu} "),
    }
}

pub(super) fn symbol(name: &str) -> Option<&'static str> {
    match name {
        "dots" => return Some("\\ldots"),
        "Dif" => return Some("D"),
        "wide" => return Some("\\text{\\quad{}\\quad{}}"),
        _ => {}
    }
    let mut parts = weavon_data::cold::get(weavon_data::cold::TYPST_MATH).split('\0');
    while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
        if k == name {
            return Some(v);
        }
    }
    None
}

/// Returns `body` below the accent `mark` of the function `accent`.
pub(super) fn accent(mark: &str, body: &str) -> String {
    // The TeX of a combining character is a command with an empty group.
    let name = mark.strip_prefix('\\').and_then(|b| b.strip_suffix("{}"));
    let name = name.unwrap_or(mark);
    let accent = weavon_ast::match_name! { name,
        "´" => "acute",
        "`" => "grave",
        "~" | "\\sim" | "˜" | "tilde" => tilde(body),
        "\\cdot" => "dot",
        "¨" => "ddot",
        "˘" => "breve",
        "¯" | "macron" => "overline",
        "vec" => if tilde(body) == "tilde" { "vec" } else { "overrightarrow" },
        "acute" | "bar" | "breve" | "check" | "dddot" | "ddddot" | "ddot" | "dot"
        | "grave" | "hat" | "mathring" | "overleftarrow" | "overline" => name,
        _ => "",
    };
    if accent.is_empty() {
        weavon_data::concat5("\\overset{", mark, "}{", body, "}")
    } else {
        weavon_data::concat5("\\", accent, "{", body, "}")
    }
}

/// Returns the text of the function `lr`. A delimiter at an end of `body` grows
/// with the text between the two.
pub(super) fn fenced(body: &str) -> String {
    const PAIRS: &str = "| | \\| \\| \\langle \\rangle \\lfloor \\rfloor \\lceil \\rceil";
    let mut names = PAIRS.split(' ');
    let mut inner = body.trim();
    let (mut left, mut right) = (".", ".");
    while let (Some(open), Some(close)) = (names.next(), names.next()) {
        if left == "."
            && let Some(rest) = inner.strip_prefix(open)
        {
            (left, inner) = (open, rest);
        }
        if right == "."
            && let Some(rest) = inner.strip_suffix(close)
        {
            // `|` is also the end of the command `\|`.
            if close != "|" || !rest.ends_with('\\') {
                (right, inner) = (close, rest);
            }
        }
    }
    let tall = left != "|" || right != "|" || is_tall(inner);
    delimited(left, inner, right, tall)
}
