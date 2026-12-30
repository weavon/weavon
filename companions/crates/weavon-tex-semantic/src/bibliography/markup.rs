use crate::{Error, Fuel, Result, charge};

/// Control words that read or write files, run code or change how TeX reads
/// the rest of the bibliography. A database value must not contain them.
const REFUSED: &[&str] = &[
    "DeclareRobustCommand",
    "InputIfFileExists",
    "RequirePackage",
    "ShellEscape",
    "afterassignment",
    "aftergroup",
    "batchmode",
    "begin",
    "catcode",
    "closein",
    "closeout",
    "csname",
    "def",
    "delcode",
    "directlua",
    "documentclass",
    "dump",
    "edef",
    "end",
    "endcsname",
    "endinput",
    "errmessage",
    "everyjob",
    "everypar",
    "expandafter",
    "futurelet",
    "gdef",
    "global",
    "immediate",
    "include",
    "includeonly",
    "input",
    "latelua",
    "lccode",
    "let",
    "loop",
    "luadirect",
    "luaexec",
    "makeatletter",
    "makeatother",
    "mathcode",
    "message",
    "newcommand",
    "newenvironment",
    "noexpand",
    "openin",
    "openout",
    "output",
    "pdfliteral",
    "pdfobj",
    "providecommand",
    "read",
    "readline",
    "renewcommand",
    "renewenvironment",
    "scantokens",
    "sfcode",
    "shipout",
    "special",
    "uccode",
    "usepackage",
    "verb",
    "write",
    "xdef",
];

/// The length of the control sequence after a backslash.
fn control(s: &str) -> usize {
    let word = s.find(|c: char| !c.is_ascii_alphabetic());
    match word.unwrap_or(s.len()) {
        0 => s.chars().next().map_or(0, char::len_utf8),
        n => n,
    }
}

/// Checks a database value and returns text that is safe in a TeX argument.
///
/// Braces and dollar signs must balance. A bare `%`, `#`, `&`, `_` or `^` gets
/// a backslash, because the literal character is what the author typed. In the
/// address of a link only `%` gets one, because it starts a TeX comment.
pub(super) fn text(value: &str, f: &mut Fuel) -> Result<String> {
    charge(f, value.len(), 4)?;
    let mut out = String::new();
    let mut depth = 0usize;
    let mut math = false;
    let mut address = None;
    let mut rest = value;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        let plain = address.is_none();
        match c {
            '\\' => {
                let n = control(rest);
                let word = &rest[..n];
                if n == 0 || word.contains(char::is_control) || REFUSED.contains(&word) {
                    return Err(Error::Control);
                }
                out.push('\\');
                out.push_str(word);
                rest = &rest[n..];
                if matches!(word, "url" | "href" | "path" | "nolinkurl") {
                    if !rest.starts_with('{') {
                        return Err(Error::Control);
                    }
                    address.get_or_insert(depth);
                }
            }
            '{' => {
                depth += 1;
                out.push(c);
            }
            '}' => {
                depth = depth.checked_sub(1).ok_or(Error::Control)?;
                address = address.filter(|outside| *outside != depth);
                out.push(c);
            }
            '$' if plain => {
                math = !math;
                out.push(c);
            }
            '^' if rest.starts_with('^') => return Err(Error::Control),
            '^' if plain && !math => out.push_str("\\^{}"),
            '_' if plain && !math => out.push_str("\\_"),
            '#' | '&' if plain => out.extend(['\\', c]),
            '%' => out.push_str("\\%"),
            c if c.is_control() => return Err(Error::Control),
            _ => out.push(c),
        }
    }
    if depth != 0 || math {
        return Err(Error::Control);
    }
    Ok(out)
}

/// White space between words. A control character is not one, so `text` refuses it.
fn space(c: char) -> bool {
    c.is_whitespace() && !c.is_control()
}

pub(super) fn trim(value: &str) -> &str {
    value.trim_matches(space)
}

/// Splits at a separator outside braces. The separator is a whole word if it is
/// `and`, and one character if it is a comma.
fn split<'a>(value: &'a str, at: impl Fn(&'a str, usize) -> Option<usize>) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let mut skip = 0;
    for (i, c) in value.char_indices() {
        if i < skip {
            continue;
        }
        match c {
            '\\' => skip = i + 1 + control(&value[i + 1..]),
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => {
                if let Some(n) = at(value, i) {
                    parts.push(trim(&value[start..i]));
                    start = i + n;
                    skip = start;
                }
            }
            _ => {}
        }
    }
    parts.push(trim(&value[start..]));
    parts
}

/// The members of a list that has `and` between them.
pub(super) fn members(value: &str) -> Vec<&str> {
    split(value, |s, i| {
        let after = s[i..].strip_prefix(space)?.trim_start_matches(space);
        let after = after.strip_prefix("and")?;
        after.starts_with(space).then(|| s.len() - i - after.len())
    })
}

pub(super) fn commas(value: &str) -> Vec<&str> {
    split(value, |s, i| s[i..].starts_with(',').then_some(1))
}

pub(super) fn words(value: &str) -> Vec<&str> {
    let mut words = split(value, |s, i| {
        let c = s[i..].chars().next()?;
        (space(c) || c == '~').then_some(c.len_utf8())
    });
    words.retain(|w| !w.is_empty());
    words
}

/// The first letter that decides if a name word is part of the prefix. A group
/// without a control sequence has none.
pub(super) fn starts_lower(word: &str) -> bool {
    let mut rest = word;
    if let Some(inner) = word.strip_prefix('{') {
        let Some(inner) = inner.strip_prefix('\\') else {
            return false;
        };
        let letters = &inner[..control(inner)];
        if letter(letters).is_some() {
            return letters.starts_with(|c: char| c.is_lowercase());
        }
        rest = &inner[letters.len()..];
    }
    rest.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(char::is_lowercase)
}

/// The plain letters of a control word that prints a letter.
fn letter(word: &str) -> Option<&'static str> {
    Some(match word {
        "ss" => "ss",
        "ae" | "AE" => "ae",
        "oe" | "OE" => "oe",
        "aa" | "AA" => "a",
        "o" | "O" => "o",
        "l" | "L" => "l",
        "i" => "i",
        "j" => "j",
        "dh" | "DH" | "dj" | "DJ" => "d",
        "th" | "TH" => "th",
        "ng" | "NG" => "n",
        _ => return None,
    })
}

/// The base letters of an accented Latin letter in lower case.
fn base(c: char) -> Option<&'static str> {
    const LETTERS: &[(&str, &str)] = &[
        ("àáâãäåāăą", "a"),
        ("çćĉċč", "c"),
        ("ďđð", "d"),
        ("èéêëēĕėęě", "e"),
        ("ĝğġģ", "g"),
        ("ĥħ", "h"),
        ("ìíîïĩīĭįı", "i"),
        ("ĵ", "j"),
        ("ķ", "k"),
        ("ĺļľŀł", "l"),
        ("ñńņňŋ", "n"),
        ("òóôõöøōŏő", "o"),
        ("ŕŗř", "r"),
        ("śŝşšș", "s"),
        ("ţťŧț", "t"),
        ("ùúûüũūŭůűų", "u"),
        ("ŵ", "w"),
        ("ýÿŷ", "y"),
        ("źżž", "z"),
        ("æ", "ae"),
        ("œ", "oe"),
        ("ß", "ss"),
        ("þ", "th"),
    ];
    let found = LETTERS.iter().find(|(accented, _)| accented.contains(c));
    found.map(|(_, plain)| *plain)
}

/// The text without markup, accents and case, for a comparison.
pub(super) fn collation(value: &str, f: &mut Fuel) -> Result<String> {
    charge(f, value.len(), 4)?;
    f.step(value.len().saturating_mul(16))?;
    let mut out = String::new();
    let mut rest = value;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '\\' => {
                let word = &rest[..control(rest)];
                rest = &rest[word.len()..];
                out.push_str(letter(word).unwrap_or_default());
                if word.starts_with(|c: char| c.is_ascii_alphabetic()) {
                    rest = rest.trim_start();
                }
            }
            '{' | '}' | '$' => {}
            '~' => out.push(' '),
            c => {
                for c in c.to_lowercase() {
                    match base(c) {
                        Some(plain) => out.push_str(plain),
                        None => out.push(c),
                    }
                }
            }
        }
    }
    Ok(out)
}
