//! Backslash escapes for text in Markdown output.

use std::borrow::Cow;
use std::fmt::Write;
use weavon_ast::slicing::SliceExt as _;

use weavon_core::shared::parse_roman_numeral;
use weavon_core::{Extension, Extensions};

use crate::{Variant, W};

/// Returns `true` when `rest` (the text after an `&`) starts with an entity reference.
fn starts_with_entity(rest: &str) -> bool {
    let Some(end) = rest.bytes().take(40).position(|b| b == b';') else {
        return false;
    };
    let body = rest.at(..end);
    if let Some(number) = body.strip_prefix('#') {
        if let Some(hex) = number.strip_prefix(['x', 'X']) {
            return !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit());
        }
        return !number.is_empty() && number.chars().all(|c| c.is_ascii_digit());
    }
    weavon_core::shared::named_entity(rest.at(..=end)).is_some()
}

/// Returns `true` when the two characters `a` and `b` make a CriticMarkup
/// mark with a brace: after `{` when `opener` is true (`{++`, `{--`,
/// `{~~`, `{>>`, `{==`), or before `}` otherwise (`++}`, `--}`, `~~}`,
/// `<<}`, `==}`).
fn is_critic_mark(a: Option<char>, b: Option<char>, opener: bool) -> bool {
    match (a, b) {
        (Some(a), Some(b)) if a == b => match a {
            '+' | '-' | '~' | '=' => true,
            '>' => opener,
            '<' => !opener,
            _ => false,
        },
        _ => false,
    }
}

fn unsmart(c: char, old_dashes: bool) -> Option<&'static str> {
    Some(match c {
        '‘' | '’' => "'",
        '“' | '”' => "\"",
        '—' if old_dashes => "--",
        '—' => "---",
        '–' if old_dashes => "-",
        '–' => "--",
        '…' => "...",
        _ => return None,
    })
}

fn ascii_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
        } else if let Some(name) = crate::entities::name(c) {
            out.push('&');
            out.push_str(name);
            out.push(';');
        } else {
            let _ = write!(out, "&#{};", u32::from(c));
        }
    }
    out
}

pub(crate) struct Escapes([u8; 256]);

/// The byte can change in the output.
const SPECIAL: u8 = 1;
/// Two of the byte in a row can change in the output.
const DOUBLED: u8 = 2;
/// The byte is not printable ASCII.
const OTHER: u8 = 4;

impl Escapes {
    pub(crate) fn new(variant: Variant, ext: Extensions, prefer_ascii: bool) -> Self {
        let has = |extension| ext.contains(extension);
        let smart = has(Extension::Smart);
        let mut table = [OTHER; 256];
        table.at_mut(0x20..0x7f).fill(0);
        let mut set = |bytes: &[u8], class: u8, on: bool| {
            for &byte in bytes {
                if on {
                    *table.at_mut(usize::from(byte)) |= class;
                }
            }
        };
        if variant == Variant::Markua {
            set(b"-/", DOUBLED, true);
            return Escapes(table);
        }
        // The first byte of the curly quotes, the dashes and the ellipsis.
        set(&[0xe2], SPECIAL, smart);
        if variant != Variant::Plain {
            set(b"\\*`[]_!<>#&", SPECIAL, true);
            set(b"'\"", SPECIAL, smart);
            set(b"-.", DOUBLED, smart);
            set(
                b"{}",
                SPECIAL,
                has(Extension::XMdxSafe) || has(Extension::XCriticmarkup),
            );
            set(b"$", SPECIAL, has(Extension::TexMathDollars));
            set(b"^", SPECIAL, has(Extension::Superscript));
            set(
                b"~",
                SPECIAL,
                has(Extension::Subscript) || has(Extension::Strikeout),
            );
            set(b"|", SPECIAL, has(Extension::PipeTables));
            set(b"@", SPECIAL, has(Extension::Citations));
            set(b"=", DOUBLED, has(Extension::Mark));
            set(b":", DOUBLED, has(Extension::FencedDivs));
        }
        if prefer_ascii {
            for class in table.at_mut(0x80..) {
                *class |= SPECIAL;
            }
        }
        Escapes(table)
    }

    /// The classes of the bytes of `text`. [`DOUBLED`] stays only when two
    /// equal bytes of this class are in a row.
    fn classes(&self, text: &str) -> u8 {
        let mut classes = 0;
        for &byte in text.as_bytes() {
            classes |= self.0.copy_at(usize::from(byte));
        }
        if classes & DOUBLED != 0
            && !text.as_bytes().windows(2).any(|pair| {
                matches!(pair, [a, b] if a == b && self.0.copy_at(usize::from(*a)) & DOUBLED != 0)
            })
        {
            classes &= !DOUBLED;
        }
        classes
    }

    /// The width of a plain word is its byte length.
    pub(crate) fn is_plain_word(&self, text: &str) -> bool {
        !text.is_empty() && self.classes(text) == 0
    }
}

impl W<'_> {
    /// Escapes the text of a `Str` element.
    pub(crate) fn escape_text<'t>(&self, text: &'t str) -> Cow<'t, str> {
        if self.escapes.classes(text) & (SPECIAL | DOUBLED) == 0 {
            return Cow::Borrowed(text);
        }
        let escaped = match self.variant {
            Variant::Markua => return text.replace("--", "~-~-").replace("//", "~/~/").into(),
            Variant::Plain => {
                let old_dashes = self.has(Extension::OldDashes);
                let mut out = String::with_capacity(text.len());
                for c in text.chars() {
                    match self.has(Extension::Smart).then(|| unsmart(c, old_dashes)) {
                        Some(Some(punctuation)) => out.push_str(punctuation),
                        _ => out.push(c),
                    }
                }
                out
            }
            _ => self.escape_changed(text),
        };
        Cow::Owned(if self.opts.prefer_ascii {
            ascii_text(&escaped)
        } else {
            escaped
        })
    }

    /// Escapes a text with a byte that can need an escape.
    fn escape_changed(&self, text: &str) -> String {
        let smart = self.has(Extension::Smart);
        let old_dashes = self.has(Extension::OldDashes);
        let commonmark = self.variant == Variant::Commonmark;
        let escapable = commonmark || self.has(Extension::AllSymbolsEscapable);
        // Pandoc escapes each backslash only where a backslash can start raw TeX.
        let raw_tex = self.variant == Variant::Markdown && self.has(Extension::RawTex);
        // MDX reads `{` as the start of an expression and `<` as the start
        // of a component. The text of a `Str` is never a component.
        let mdx_safe = self.has(Extension::XMdxSafe);
        let critic = self.has(Extension::XCriticmarkup);
        let mut out = String::with_capacity(text.len() + 8);
        // After a curly opening single quote, the closing one stays curly.
        let mut single_open = false;
        let mut done = 0;
        while let Some(rest) = text.get(done..) {
            let plain = rest
                .bytes()
                .position(|byte| self.escapes.0.copy_at(usize::from(byte)) & !OTHER != 0)
                .unwrap_or(rest.len());
            let (run, rest) = rest.split_at(plain);
            out.push_str(run);
            let i = done + plain;
            let mut chars = rest.chars();
            let Some(c) = chars.next() else {
                break;
            };
            done = i + c.len_utf8();
            let after = chars.as_str();
            let next = chars.next();
            let second = chars.next();
            let mut before = text.at(..i).chars().rev();
            let prev = before.next();
            match c {
                '!' if next == Some('[') => {
                    out.push_str("\\![");
                    done += 1;
                }
                '\\' if !raw_tex
                    && next.is_some_and(|n| !n.is_ascii_punctuation() && !n.is_whitespace()) =>
                {
                    out.push('\\');
                }
                '\\' | '*' | '`' | '[' | ']' => {
                    out.push('\\');
                    out.push(c);
                }
                '_' => {
                    let inside = (commonmark || self.has(Extension::IntrawordUnderscores))
                        && prev.is_some_and(char::is_alphanumeric)
                        && next.is_some_and(char::is_alphanumeric);
                    if !inside {
                        out.push('\\');
                    }
                    out.push('_');
                }
                '{' | '}' | '<' if mdx_safe => {
                    out.push('\\');
                    out.push(c);
                }
                // With `x_criticmarkup`, the text `{++` would open an
                // element, and `++}` would close one.
                '{' if critic && is_critic_mark(next, second, true) => out.push_str("\\{"),
                '}' if critic && is_critic_mark(before.next(), prev, false) => {
                    out.push_str("\\}");
                }
                '<' if escapable => out.push_str("\\<"),
                '<' => out.push_str("&lt;"),
                '>' if escapable => out.push_str("\\>"),
                '>' => out.push_str("&gt;"),
                '$' if self.has(Extension::TexMathDollars) => out.push_str("\\$"),
                '=' if next == Some('=') && self.has(Extension::Mark) => out.push_str("\\="),
                '^' if self.has(Extension::Superscript) => out.push_str("\\^"),
                '~' if self.has(Extension::Subscript) || self.has(Extension::Strikeout) => {
                    out.push_str("\\~");
                }
                '|' if self.has(Extension::PipeTables) => out.push_str("\\|"),
                '\'' | '"' if smart => {
                    out.push('\\');
                    out.push(c);
                }
                '-' if smart && next == Some('-') => {
                    if second == Some('-') {
                        out.push_str("\\-");
                    } else {
                        out.push_str("\\--");
                        done += 1;
                    }
                }
                '.' if smart && next == Some('.') && second == Some('.') => {
                    out.push_str("\\...");
                    done += 2;
                }
                '@' if i == 0
                    && self.has(Extension::Citations)
                    && next.is_some_and(|n| n.is_alphanumeric() || n == '_' || n == '{') =>
                {
                    out.push_str("\\@");
                }
                '&' if starts_with_entity(after) => out.push_str("\\&"),
                '#' if i == 0
                    && (commonmark
                        || !self.has(Extension::SpaceInAtxHeader)
                        || matches!(
                            text.trim_start_matches('#').chars().next(),
                            None | Some(' ' | '\t')
                        )) =>
                {
                    out.push_str("\\#");
                }
                // A run of three colons could open or close a fenced div.
                ':' if next == Some(':')
                    && second == Some(':')
                    && self.has(Extension::FencedDivs) =>
                {
                    out.push_str("\\:::");
                    done += 2;
                }
                // The reader keeps a curly quote as text, but it reads a
                // straight quote as the start or end of quoted text.
                '“' | '”' if self.round_trip => out.push(c),
                '‘' if self.round_trip => {
                    single_open = true;
                    out.push(c);
                }
                '’' if self.round_trip && single_open => {
                    single_open = false;
                    out.push(c);
                }
                _ => match smart.then(|| unsmart(c, old_dashes)) {
                    Some(Some(punctuation)) => out.push_str(punctuation),
                    _ => out.push(c),
                },
            }
        }
        out
    }

    /// Escapes a list marker at the start of a line.
    ///
    /// `text` is the escaped text of the first `Str` of a line. `alone` is
    /// `true` when a space or the end of the line follows it.
    pub(crate) fn escape_line_start<'t>(
        &self,
        raw: &str,
        escaped: Cow<'t, str>,
        alone: bool,
    ) -> Cow<'t, str> {
        if self.plain() {
            return escaped;
        }
        if self.variant == Variant::Markua {
            if !self.in_heading
                && alone
                && (ordered_marker(raw).is_some() || is_example_marker(raw))
            {
                return Cow::Borrowed("");
            }
            return escaped;
        }
        if raw.starts_with(":::") && self.has(Extension::FencedDivs) {
            return escaped;
        }
        if self.in_heading {
            return escaped;
        }
        if raw == "-" || raw == "+" {
            return weavon_ast::join_text!("\\", raw).into();
        }
        if raw == "%"
            && self.has(Extension::PandocTitleBlock)
            && self.has(Extension::AllSymbolsEscapable)
        {
            return weavon_ast::join_text!("\\", escaped).into();
        }
        if alone && let Some(escaped_ex) = escape_example_marker(raw) {
            return escaped_ex.into();
        }
        if alone
            && raw
                .as_bytes()
                .get(..9)
                .is_some_and(|n| n.iter().all(u8::is_ascii_digit))
            && raw
                .as_bytes()
                .get(9)
                .is_some_and(|b| matches!(b, b'.' | b')'))
        {
            return match escaped.split_at_checked(9) {
                Some((digits, suffix)) => weavon_ast::join_text!(digits, "\\", suffix).into(),
                None => escaped,
            };
        }
        if alone && let Some(marker) = ordered_marker(raw) {
            return marker.into();
        }
        escaped
    }
}

/// Splits an ordered list marker into the opening parenthesis, the number
/// and the delimiter, or returns `None` when the text is not a marker.
///
/// The reader needs two spaces after an upper-case letter with a period,
/// and after an upper-case roman numeral with a period whose value is that
/// of one letter (`V.` or `IIIII.`). `loose` accepts these markers too.
#[cfg_attr(weavon_dist, optimize(speed))]
fn marker_parts(text: &str, loose: bool) -> Option<(bool, &str, char)> {
    let (open, body) = match text.strip_prefix('(') {
        Some(body) => (true, body),
        None => (false, text),
    };
    let delim = body.chars().last()?;
    if delim != '.' && delim != ')' || open && delim != ')' {
        return None;
    }
    let number = body.at(..body.len() - 1);
    let upper_period = delim == '.' && number.starts_with(|c: char| c.is_ascii_uppercase());
    let valid =
        (number.len() <= 9 && !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()))
            || number == "#"
            || (number.len() == 1 && number.starts_with(|c: char| c.is_ascii_lowercase()))
            || (number.len() == 1
                && number.starts_with(|c: char| c.is_ascii_uppercase())
                && (loose || !upper_period))
            || parse_roman_numeral(number).is_some_and(|value| {
                loose || !upper_period || !matches!(value, 1 | 5 | 10 | 50 | 100 | 500 | 1000)
            });
    valid.then_some((open, number, delim))
}

/// Returns the escaped form of an ordered list marker, or `None` when the
/// text is not a marker.
#[cfg_attr(weavon_dist, optimize(speed))]
pub(crate) fn ordered_marker(text: &str) -> Option<String> {
    let (open, number, delim) = marker_parts(text, false)?;
    Some(if open {
        weavon_ast::join_text!("\\(", number, "\\", delim)
    } else {
        weavon_ast::join_text!(number, "\\", delim)
    })
}

/// Returns `true` when `label` is a valid Pandoc example list label:
/// zero or more `alphanumeric` characters with optional single `-`/`_`
/// before an alphanumeric character (no trailing `-`/`_` or doubled `-`/`_`).
fn is_example_label(label: &str) -> bool {
    let mut prev_sep = false;
    for c in label.chars() {
        if c.is_alphanumeric() {
            prev_sep = false;
        } else if (c == '_' || c == '-') && !prev_sep {
            prev_sep = true;
        } else {
            return false;
        }
    }
    !prev_sep
}

/// Escapes an example list marker (`@.`, `@)`, or `(@label)`) at line start.
fn escape_example_marker(raw: &str) -> Option<String> {
    if raw == "@." {
        return Some("@\\.".to_owned());
    }
    if raw == "@)" {
        return Some("@\\)".to_owned());
    }
    let label = raw.strip_prefix("(@")?.strip_suffix(')')?;
    is_example_label(label).then(|| weavon_ast::join_text!("\\(@", label, "\\)"))
}

/// Returns `true` when `text` is an example list marker `(@label)`, `@.`, or `@)`.
fn is_example_marker(text: &str) -> bool {
    matches!(text, "@." | "@)")
        || text
            .strip_prefix("(@")
            .and_then(|r| r.strip_suffix(')'))
            .is_some_and(is_example_label)
}

/// Returns `true` when this escaped text starts a list item or a block
/// quote that can interrupt a paragraph.
#[cfg_attr(weavon_dist, optimize(speed))]
pub(crate) fn is_interrupting_marker(text: &str, in_list: bool) -> bool {
    if !matches!(text.as_bytes(), [_] | [b'>', ..] | [.., b'.' | b')']) {
        return false;
    }
    if text.starts_with('>') || weavon_ast::is_name!(text, "-" | "+" | "*" | "1." | "1)") {
        return true;
    }
    if !in_list {
        return false;
    }
    if is_example_marker(text) || marker_parts(text, true).is_some() {
        return true;
    }
    // Any all-digit ordered marker (even > 9 digits) can interrupt inside a list.
    let body = text
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .or_else(|| text.strip_suffix(['.', ')']));
    body.is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_markers_get_an_escaped_delimiter() {
        assert_eq!(ordered_marker("1.").as_deref(), Some("1\\."));
        assert_eq!(ordered_marker("A)").as_deref(), Some("A\\)"));
        assert_eq!(ordered_marker("(1)").as_deref(), Some("\\(1\\)"));
        assert_eq!(ordered_marker("iv.").as_deref(), Some("iv\\."));
        assert_eq!(ordered_marker("#.").as_deref(), Some("#\\."));
        assert_eq!(ordered_marker("12345678901."), None);
        assert_eq!(ordered_marker("1.x"), None);
        assert_eq!(ordered_marker("(1."), None);
        assert_eq!(ordered_marker("."), None);
    }

    #[test]
    fn roman_numerals_follow_the_grammar_of_the_reader() {
        // Values and refusals of the <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> reader.
        for (text, value) in [
            ("IV", 4),
            ("IIII", 4),
            ("IIIII", 5),
            ("IVI", 5),
            ("VIV", 9),
            ("XCXX", 110),
            ("LXL", 90),
            ("CMD", 1400),
            ("DCD", 900),
            ("CDC", 500),
            ("MCMXCIX", 1999),
            ("MMMMM", 5000),
            ("xcxx", 110),
        ] {
            assert_eq!(parse_roman_numeral(text), Some(value), "{text}");
        }
        for text in [
            "ID", "XM", "IC", "VV", "LL", "il", "Iv", "IVV", "XLL", "XCC", "DCM", "MDM", "IIX",
            "VX", "CMCM", "",
        ] {
            assert_eq!(parse_roman_numeral(text), None, "{text}");
        }
    }

    #[test]
    fn an_upper_case_numeral_with_a_period_needs_a_value_of_two_letters() {
        assert_eq!(ordered_marker("IV.").as_deref(), Some("IV\\."));
        assert_eq!(ordered_marker("XCXX.").as_deref(), Some("XCXX\\."));
        assert_eq!(ordered_marker("IIIII)").as_deref(), Some("IIIII\\)"));
        assert_eq!(ordered_marker("iiiii.").as_deref(), Some("iiiii\\."));
        for text in [
            "IIIII.", "IVI.", "CDC.", "CMC.", "I.", "V.", "ID.", "VV.", "il.",
        ] {
            assert_eq!(ordered_marker(text), None, "{text}");
        }
        // In a list a break before these words would start an item.
        for text in ["IIIII.", "IVI.", "CDC.", "V.", "A.", "XCXX."] {
            assert!(is_interrupting_marker(text, true), "{text}");
        }
        for text in ["ID.", "XM.", "IC.", "VV.", "LL.", "il.", "ID)"] {
            assert!(!is_interrupting_marker(text, true), "{text}");
        }
    }

    #[test]
    fn entities_need_a_known_name_or_a_number() {
        assert!(starts_with_entity("amp; x"));
        assert!(starts_with_entity("#1;"));
        assert!(starts_with_entity("#x1F;"));
        assert!(!starts_with_entity("x;"));
        assert!(!starts_with_entity(";"));
        assert!(!starts_with_entity("#;"));
        assert!(!starts_with_entity("amp"));
    }
}
