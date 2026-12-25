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
    weavon_ast::match_name! { variant?,
        "bold" | "bold-italic" | "bold-sans-serif" | "sans-serif-bold-italic" => Some("\\mathbf"),
        "italic" => Some("\\mathit"),
        "double-struck" => Some("\\mathbb"),
        "fraktur" | "bold-fraktur" => Some("\\mathfrak"),
        "script" | "bold-script" => Some("\\mathcal"),
        "sans-serif" | "sans-serif-italic" => Some("\\mathsf"),
        "monospace" => Some("\\mathtt"),
        _ => None,
    }
}

pub(super) fn over_accent_cmd(s: &str) -> Option<&'static str> {
    weavon_ast::match_name! { s,
        "^" | "\u{0302}" | "\u{02C6}" => Some("\\hat"),
        "\u{0303}" | "\u{02DC}" => Some("\\tilde"),
        "\u{0304}" | "\u{203E}" => Some("\\bar"),
        "\u{00AF}" | "\u{0305}" => Some("\\overline"),
        "\u{0307}" => Some("\\dot"),
        "\u{0308}" => Some("\\ddot"),
        "\u{030C}" | "\u{02C7}" => Some("\\check"),
        "\u{0301}" | "\u{00B4}" => Some("\\acute"),
        "\u{0300}" | "`" => Some("\\grave"),
        "\u{0306}" | "\u{02D8}" => Some("\\breve"),
        "\u{20D7}" => Some("\\vec"),
        "⏞" => Some("\\overbrace"),
        "⎴" => Some("\\overbracket"),
        _ => None,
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
    weavon_ast::match_name! { d,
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
        other => other,
    }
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
    // Each alphabet has the letters A to Z and then a to z.
    const LETTERS: [(char, Option<&str>); 13] = [
        ('𝐀', Some("\\mathbf")),
        ('𝐴', None),
        ('𝑨', Some("{\\mathbf")),
        ('𝒜', Some("\\mathcal")),
        ('𝓐', Some("{\\mathcal")),
        ('𝔄', Some("{\\mathfrak")),
        ('𝔸', Some("{\\mathbb")),
        ('𝕬', Some("{\\mathfrak")),
        ('𝖠', Some("\\mathsf")),
        ('𝗔', Some("{\\mathbf")),
        ('𝘈', Some("{\\mathsf")),
        ('𝘼', Some("{\\mathbf")),
        ('𝙰', Some("\\mathtt")),
    ];
    const DIGITS: [(char, Option<&str>); 5] = [
        ('𝟎', Some("\\mathbf")),
        ('𝟘', Some("{\\mathbb")),
        ('𝟢', Some("\\mathsf")),
        ('𝟬', Some("{\\mathbf")),
        ('𝟶', Some("\\mathtt")),
    ];
    // Some letters have code points outside the main alphabet.
    let (style, letter) = match ch {
        'ℬ' => ("\\mathcal", 'B'),
        'ℰ' => ("\\mathcal", 'E'),
        'ℱ' => ("\\mathcal", 'F'),
        'ℋ' => ("\\mathcal", 'H'),
        'ℐ' => ("\\mathcal", 'I'),
        'ℒ' => ("\\mathcal", 'L'),
        'ℳ' => ("\\mathcal", 'M'),
        'ℛ' => ("\\mathcal", 'R'),
        'ℯ' => ("{\\mathcal", 'e'),
        'ℊ' => ("{\\mathcal", 'g'),
        'ℴ' => ("{\\mathcal", 'o'),
        'ℭ' => ("{\\mathfrak", 'C'),
        'ℌ' => ("{\\mathfrak", 'H'),
        'ℨ' => ("{\\mathfrak", 'Z'),
        'ℂ' => ("{\\mathbb", 'C'),
        'ℍ' => ("{\\mathbb", 'H'),
        'ℕ' => ("{\\mathbb", 'N'),
        'ℙ' => ("{\\mathbb", 'P'),
        'ℚ' => ("{\\mathbb", 'Q'),
        'ℝ' => ("{\\mathbb", 'R'),
        'ℤ' => ("{\\mathbb", 'Z'),
        'ⅅ' => ("{\\mathbb", 'D'),
        'ⅆ' => ("{\\mathbb", 'd'),
        'ⅇ' => ("{\\mathbb", 'e'),
        'ⅈ' => ("{\\mathbb", 'i'),
        'ⅉ' => ("{\\mathbb", 'j'),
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
                    // Pandoc has no script small letters in its main alphabet.
                    let style = if start == '𝒜' && small {
                        Some("{\\mathcal")
                    } else {
                        style
                    };
                    return Some((style, char::from_u32(u32::from(base) + offset)?));
                }
            }
            return None;
        }
    };
    Some((Some(style), letter))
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
