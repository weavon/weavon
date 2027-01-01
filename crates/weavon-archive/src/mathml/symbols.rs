use std::collections::HashMap;
use std::sync::OnceLock;

use weavon_ast::slicing::SliceExt as _;

pub(super) fn math_space(width: &str) -> String {
    let (name, sign) = width
        .strip_prefix("negative")
        .map_or((width, 1.0), |name| (name, -1.0));
    let mu = weavon_ast::match_name! { name,
        "veryverythinmathspace" => sign,
        "verythinmathspace" => sign * 2.0,
        "thinmathspace" => sign * 3.0,
        "mediummathspace" => sign * 4.0,
        "thickmathspace" => sign * 5.0,
        "verythickmathspace" => sign * 6.0,
        "veryverythickmathspace" => sign * 7.0,
        _ => numeric_math_space(width),
    };
    match mu {
        -3.5..=-2.5 => "\\!".to_owned(),
        2.5..=3.5 if mu > 2.5 => "\\,".to_owned(),
        3.5..=4.5 if mu > 3.5 => "\\ ".to_owned(),
        4.5..=5.5 if mu > 4.5 => "\\;".to_owned(),
        18.0 => "\\quad".to_owned(),
        36.0 => "\\qquad".to_owned(),
        _ if !mu.is_finite() || mu.abs() < 0.5 => String::new(),
        _ => format!("\\mspace{{{mu:.0}mu}}"),
    }
}

fn numeric_math_space(width: &str) -> f64 {
    let unit_start = width
        .find(|ch: char| !matches!(ch, '-' | '.' | '0'..='9'))
        .unwrap_or(width.len());
    let (number, unit) = width.split_at(unit_start);
    if !number
        .trim_start_matches('-')
        .starts_with(|ch: char| ch.is_ascii_digit())
    {
        return 0.0;
    }
    let mu_per_unit = weavon_ast::match_name! { unit,
        "mu" => 1.0,
        "em" => 18.0,
        "ex" => 7.2,
        "pt" => 1.8,
        "pc" => 21.6,
        "in" => 129.6,
        "cm" => 129.6 / 2.54,
        "mm" => 129.6 / 25.4,
        _ => return 0.0,
    };
    number.parse::<f64>().unwrap_or_default() * mu_per_unit
}

pub(super) fn command_needs_space(previous: &str, next: &str) -> bool {
    next.starts_with(char::is_alphanumeric)
        && previous.rsplit_once('\\').is_some_and(|(_, suffix)| {
            matches!(suffix, "{" | "}" | "|" | "_" | "&" | "#" | "$" | "%")
                || !suffix.is_empty() && suffix.chars().all(|ch| ch.is_ascii_alphabetic())
        })
}

pub(super) fn mathvariant_cmd(variant: Option<&str>) -> Option<&'static str> {
    weavon_ast::map_name! { variant?,
        "bold" | "bold-italic" | "bold-sans-serif" | "sans-serif-bold-italic" => "\\mathbf",
        "italic" => "\\mathit",
        "double-struck" => "\\mathbb",
        "fraktur" | "bold-fraktur" => "\\mathfrak",
        "script" | "bold-script" => "\\mathcal",
        "sans-serif" | "sans-serif-italic" => "\\mathsf",
        "monospace" => "\\mathtt",
    }
}

pub(super) fn over_accent_cmd(s: &str) -> Option<&'static str> {
    weavon_ast::map_name! { s,
        "^" | "\u{0302}" | "\u{02C6}" => "\\hat",
        "\u{0303}" | "\u{02DC}" => "\\tilde",
        "\u{0304}" | "\u{203E}" => "\\bar",
        "\u{00AF}" | "\u{0305}" => "\\overline",
        "\u{0307}" => "\\dot",
        "\u{0308}" => "\\ddot",
        "\u{030C}" | "\u{02C7}" => "\\check",
        "\u{0301}" | "\u{00B4}" => "\\acute",
        "\u{0300}" | "`" => "\\grave",
        "\u{0306}" | "\u{02D8}" => "\\breve",
        "\u{20D7}" => "\\vec",
        "⏞" => "\\overbrace",
        "⎴" => "\\overbracket",
    }
}

pub(super) fn under_accent_cmd(s: &str) -> Option<&'static str> {
    match s {
        "_" | "\u{0332}" => Some("\\underline"),
        "⏟" => Some("\\underbrace"),
        "⎵" => Some("\\underbracket"),
        _ => None,
    }
}

/// Returns the TeX name of a fence character, for example `\langle` for `⟨`.
/// An empty fence gives `.`, and any other character gives itself.
pub fn tex_delim(d: &str) -> &str {
    weavon_ast::map_name! { d,
        "" => ".",
        "[" => "\\lbrack",
        "]" => "\\rbrack",
        "{" => "\\{",
        "}" => "\\}",
        "|" => "|",
        "‖" | "∥" => "\\|",
        "⟨" | "〈" => "\\langle",
        "⟩" | "〉" => "\\rangle",
        "⌊" => "\\lfloor",
        "⌋" => "\\rfloor",
        "⌈" => "\\lceil",
        "⌉" => "\\rceil",
    }
    .unwrap_or(d)
}

/// Returns `true` if `s` is the name of a TeX operator such as `sin` or `log`.
pub fn is_known_func(s: &str) -> bool {
    weavon_ast::is_name!(
        s,
        "arccos"
            | "arcsin"
            | "arctan"
            | "arg"
            | "cos"
            | "cosh"
            | "cot"
            | "coth"
            | "csc"
            | "deg"
            | "det"
            | "dim"
            | "exp"
            | "gcd"
            | "hom"
            | "inf"
            | "ker"
            | "lg"
            | "lim"
            | "liminf"
            | "limsup"
            | "ln"
            | "log"
            | "max"
            | "min"
            | "Pr"
            | "sec"
            | "sin"
            | "sinh"
            | "sup"
            | "tan"
            | "tanh"
    )
}

/// The TeX of each character. A letter of a mathematical alphabet gets the
/// command of its style.
pub(super) fn math_chars(s: &str) -> String {
    styled_math_chars(s, None)
}

/// [`math_chars`] for the argument of `outer`, which needs no second command
/// for the letters of its own style.
pub(super) fn styled_math_chars(s: &str, outer: Option<&str>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut previous = String::new();
    for ch in s.chars() {
        let mut buffer = [0; 4];
        let tex = match styled_letter(ch) {
            Some((None, letter)) => String::from(letter),
            Some((Some(style), letter)) if outer == Some(style.trim_start_matches('{')) => {
                String::from(letter)
            }
            Some((Some(style), letter)) => {
                let close = if style.starts_with('{') { "}}" } else { "}" };
                [style, "{", letter.encode_utf8(&mut buffer), close].concat()
            }
            None => {
                let text: &str = ch.encode_utf8(&mut buffer);
                tex_symbol(text).unwrap_or(text).to_owned()
            }
        };
        if command_needs_space(&previous, &tex) {
            out.push(' ');
        }
        out.push_str(&tex);
        previous = tex;
    }
    out
}

/// Returns the style command and the plain letter of a letter or digit in a
/// mathematical alphabet. An italic letter has no command. A command that
/// starts with a brace makes a group, as in Pandoc.
fn styled_letter(ch: char) -> Option<(Option<&'static str>, char)> {
    const STYLES: weavon_ast::keyword::Column = weavon_ast::word_column!([
        "\\mathbf",
        "{\\mathbf",
        "\\mathcal",
        "{\\mathcal",
        "{\\mathfrak",
        "{\\mathbb",
        "\\mathsf",
        "{\\mathsf",
        "\\mathtt",
    ]);
    const NONE: u8 = u8::MAX;
    const LETTERS: [(char, u8); 13] = [
        ('𝐀', 0),
        ('𝐴', NONE),
        ('𝑨', 1),
        ('𝒜', 2),
        ('𝓐', 3),
        ('𝔄', 4),
        ('𝔸', 5),
        ('𝕬', 4),
        ('𝖠', 6),
        ('𝗔', 1),
        ('𝘈', 7),
        ('𝘼', 1),
        ('𝙰', 8),
    ];
    const DIGITS: [(char, u8); 5] = [('𝟎', 0), ('𝟘', 5), ('𝟢', 6), ('𝟬', 1), ('𝟶', 8)];
    let (style, letter): (u8, char) = match ch {
        'ℬ' => (2, 'B'),
        'ℰ' => (2, 'E'),
        'ℱ' => (2, 'F'),
        'ℋ' => (2, 'H'),
        'ℐ' => (2, 'I'),
        'ℒ' => (2, 'L'),
        'ℳ' => (2, 'M'),
        'ℛ' => (2, 'R'),
        'ℯ' => (3, 'e'),
        'ℊ' => (3, 'g'),
        'ℴ' => (3, 'o'),
        'ℭ' => (4, 'C'),
        'ℌ' => (4, 'H'),
        'ℨ' => (4, 'Z'),
        'ℂ' => (5, 'C'),
        'ℍ' => (5, 'H'),
        'ℕ' => (5, 'N'),
        'ℙ' => (5, 'P'),
        'ℚ' => (5, 'Q'),
        'ℝ' => (5, 'R'),
        'ℤ' => (5, 'Z'),
        'ⅅ' => (5, 'D'),
        'ⅆ' => (5, 'd'),
        'ⅇ' => (5, 'e'),
        'ⅈ' => (5, 'i'),
        'ⅉ' => (5, 'j'),
        'ℎ' => return Some((None, 'h')),
        _ => {
            for (starts, length) in [(LETTERS.as_slice(), 52), (DIGITS.as_slice(), 10)] {
                for &(start, style) in starts {
                    let Some(offset) = u32::from(ch)
                        .checked_sub(u32::from(start))
                        .filter(|offset| *offset < length)
                    else {
                        continue;
                    };
                    let (base, offset, small) = match (length, offset) {
                        (10, offset) => ('0', offset, false),
                        (_, 26..) => ('a', offset - 26, true),
                        (_, offset) => ('A', offset, false),
                    };
                    let style = if start == '𝒜' && small { 3 } else { style };
                    let text = (style != NONE).then(|| STYLES.get(usize::from(style)));
                    return Some((text, char::from_u32(u32::from(base) + offset)?));
                }
            }
            return None;
        }
    };
    Some((Some(STYLES.get(usize::from(style))), letter))
}

pub(super) fn escape_tex_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let command = match c {
            '\\' => "\\textbackslash{}",
            '^' => "\\textasciicircum{}",
            '~' => "\\textasciitilde{}",
            '\u{2003}' => "\\quad ",
            '\u{a0}' => "~",
            '{' | '}' | '#' | '$' | '%' | '&' | '_' => {
                out.push('\\');
                out.push(c);
                continue;
            }
            _ => {
                out.push(c);
                continue;
            }
        };
        out.push_str(command);
    }
    out
}

pub(super) fn operator(name: &str) -> Option<(u8, &'static str)> {
    static TABLE: Table = OnceLock::new();
    let value = lookup(&TABLE, crate::cold_tables::MATHML_MO, name)?;
    Some((value.as_bytes().copy_at(0), own_or_run(value.at(1..), name)))
}

fn tex_symbol(ch: &str) -> Option<&'static str> {
    static TABLE: Table = OnceLock::new();
    lookup(&TABLE, crate::cold_tables::MATHML_TEX, ch).map(|tex| own_or_run(tex, ch))
}

/// `build.rs` empties the TeX that `ch` also has in a run of a Word equation.
fn own_or_run(own: &'static str, ch: &str) -> &'static str {
    if !own.is_empty() {
        return own;
    }
    let tex = ch.chars().next().and_then(crate::omml_tex::char_tex);
    tex.map_or(own, |tex| tex.run)
}

type Table = OnceLock<HashMap<&'static str, &'static str>>;

fn lookup(table: &'static Table, id: usize, key: &str) -> Option<&'static str> {
    let table = table.get_or_init(|| {
        let mut fields = crate::cold_tables::get(id).split('\0');
        std::iter::from_fn(|| Some((fields.next()?, fields.next()?))).collect()
    });
    table.get(key).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_are_the_data_files() {
        let rows = |text: &'static str| -> Vec<(&str, &str)> {
            let fields: Vec<&str> = text.split('\0').collect();
            let rows = fields.as_chunks::<2>().0;
            rows.iter().map(|&[key, value]| (key, value)).collect()
        };
        let tex = rows(include_str!("../../cold_tables/mathml_tex.txt"));
        assert!(tex.len() > 300);
        for (key, value) in tex {
            assert_eq!(tex_symbol(key), Some(value), "{key}");
        }
        let operators = rows(include_str!("../../cold_tables/mathml_mo.txt"));
        assert!(operators.len() > 60);
        for (key, value) in operators {
            let (class, tex) = operator(key).expect("an operator");
            assert_eq!((class, tex), (value.as_bytes()[0], &value[1..]), "{key}");
        }
        assert_eq!(tex_symbol("x"), None);
        assert_eq!(operator("⊎"), None);
    }
}
