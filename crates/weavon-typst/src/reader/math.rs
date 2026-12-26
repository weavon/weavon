use super::eval::decode_string;
use super::symbols;

type Variable<'f> = dyn FnMut(&str) -> weavon_core::Result<Option<String>> + 'f;

pub(super) enum Error {
    Depth,
    Incomplete,
    Evaluation(weavon_core::Error),
}

type Result<T> = std::result::Result<T, Error>;

struct Math<'a, 'f> {
    rest: &'a str,
    /// There is a space before the next item.
    spaced: bool,
    compat: bool,
    /// The last sequence has more than one item.
    several: bool,
    /// The lengths of `rest` after each open delimiter that opens no group.
    plain: std::collections::HashSet<usize>,
    /// The number of bytes that the parser can still read a second time.
    again: usize,
    variable: &'f mut Variable<'f>,
}

#[derive(PartialEq)]
enum Class {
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

struct Atom {
    tex: String,
    group: Option<String>,
    class: Class,
    relation: bool,
}

impl Atom {
    fn new(tex: impl Into<String>, class: Class) -> Self {
        Self {
            tex: tex.into(),
            group: None,
            class,
            relation: false,
        }
    }
    fn ordinary(tex: impl Into<String>) -> Self {
        Self::new(tex, Class::Ordinary)
    }
    fn symbol(symbol: &str) -> Self {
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
    fn inner(&self) -> &str {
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

fn only_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    chars.next().filter(|_| chars.next().is_none())
}

/// Removes the outer spaces. The space of the command `\ ` stays.
fn trim_tex(tex: &str) -> &str {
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
fn closing(open: char) -> Option<&'static str> {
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
fn pair(open: char, close: &str, inner: &str) -> String {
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
fn accented(accent: char, body: &str) -> Option<String> {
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
fn tilde(body: &str) -> &'static str {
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

/// The shorthands, with a longer one before each shorthand that starts it.
const SHORTHANDS: &str = "<==>⟺ <-->⟷ <=>⇔ <==⟸ ==>⟹ |=>⤇ <~~⬳ ~~>⟿ <->↔ <<-↞ <-<↢ <--⟵ ->>↠ >->↣ |->↦ -->⟶ >>>⋙ <<<⋘ ::=⩴ ...… ||‖ |]⟧ [|⟦ =>⇒ <~⇜ ~>⇝ <-← ->→ >=≥ <=≤ >>≫ <<≪ =:≕ :=≔ !=≠ ~∼ *∗ -−";

pub(super) fn convert(
    source: &str,
    depth: usize,
    compat: bool,
    variable: &mut Variable<'_>,
) -> Result<String> {
    let mut math = Math {
        rest: source,
        spaced: false,
        compat,
        several: false,
        plain: std::collections::HashSet::new(),
        again: source.len().saturating_mul(8),
        variable,
    };
    let rows = math.rows(depth, &['\0', '&'])?;
    Ok(equation(rows))
}

fn equation(rows: Vec<Vec<String>>) -> String {
    if let [row] = rows.as_slice()
        && let [equation] = row.as_slice()
    {
        return equation.clone();
    }
    let mut rows = rows;
    for row in &mut rows {
        while row.len() > 1 && row.last().is_some_and(String::is_empty) {
            row.pop();
        }
    }
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1);
    if columns == 1 {
        for line in rows.iter_mut().skip(1).flatten() {
            if line.starts_with("+ ") || line.starts_with("- ") {
                line.insert(0, ' ');
            }
        }
    }
    if columns % 2 == 0 {
        environment("aligned", rows)
    } else {
        let columns: String = "rl".chars().cycle().take(columns).collect();
        weavon_data::concat5(
            "\\begin{array}{",
            &columns,
            "}\n",
            &join_rows(rows),
            "\n\\end{array}",
        )
    }
}

impl<'a> Math<'a, '_> {
    fn variable(&mut self, name: &str) -> Result<Option<String>> {
        Ok((self.variable)(name)
            .map_err(Error::Evaluation)?
            .map(|value| match value.as_str() {
                "\u{2001}" => "\\quad".into(),
                "\u{2001}\u{2001}" => "\\qquad".into(),
                _ => value,
            }))
    }

    fn trim(&mut self) {
        self.rest = self.rest.trim_start();
    }
    fn peek(&self) -> Option<char> {
        self.rest.chars().next()
    }
    fn pop(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.rest = weavon_core::shared::str_from(self.rest, c.len_utf8());
        Some(c)
    }
    fn take(&mut self, s: &str) -> bool {
        if let Some(rest) = self.rest.strip_prefix(s) {
            self.rest = rest;
            true
        } else {
            false
        }
    }
    fn scan(&mut self, predicate: impl Fn(char) -> bool) -> &'a str {
        self.scan_dyn(&predicate)
    }
    #[inline(never)]
    fn scan_dyn(&mut self, predicate: &dyn Fn(char) -> bool) -> &'a str {
        let end = self.rest.find(|c| !predicate(c)).unwrap_or(self.rest.len());
        let word = weavon_core::shared::str_to(self.rest, end);
        self.rest = weavon_core::shared::str_from(self.rest, end);
        word
    }
    /// Reads the rows before one of the `ends`, which also has `&`.
    fn rows(&mut self, depth: usize, ends: &[char]) -> Result<Vec<Vec<String>>> {
        if depth == 0 {
            return Err(Error::Depth);
        }
        let mut rows = Vec::new();
        let mut columns = Vec::new();
        loop {
            columns.push(trim_tex(&self.sequence(depth, ends)?).to_owned());
            if self.take("&") {
                continue;
            }
            rows.push(std::mem::take(&mut columns));
            if self.take("\\") {
                self.trim();
                if self.peek().is_some_and(|c| c == '&' || !ends.contains(&c)) {
                    continue;
                }
            }
            break;
        }
        Ok(rows)
    }

    fn sequence(&mut self, depth: usize, ends: &[char]) -> Result<String> {
        if depth == 0 {
            return Err(Error::Depth);
        }
        let mut out = String::new();
        let mut control_word = false;
        let mut items = 0;
        loop {
            let spaced = self.peek().is_some_and(char::is_whitespace);
            self.trim();
            let Some(c) = self.peek() else { break };

            if ends.contains(&c)
                || c == '\\' && self.rest.chars().nth(1).is_none_or(char::is_whitespace)
            {
                break;
            }
            self.spaced = spaced;
            let mut left = self.attachment(depth, false)?;
            let joined = matches!(left.class, Class::Call | Class::BinaryCall)
                || left.tex.ends_with(['\'', '!']);
            items += 1 + usize::from(joined);
            if c == '|' && spaced && left.tex == "|" && self.peek().is_some_and(char::is_whitespace)
            {
                left.tex = "~|~".into();
            }
            loop {
                let save = self.rest;
                self.trim();
                if !self.take("/") {
                    self.rest = save;
                    break;
                }
                self.trim();
                let right = self.attachment(depth, false)?;
                left = Atom::ordinary(weavon_data::concat5(
                    "\\frac{",
                    left.inner(),
                    "}{",
                    right.inner(),
                    "}",
                ));
            }
            if left.class == Class::Braced
                && (!out.is_empty() || self.rest.trim_start().starts_with(|c| !ends.contains(&c)))
            {
                left.tex = weavon_data::concat3("{", &left.tex, "}");
            }
            if left.class == Class::Binary {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
                out.push_str(&left.tex);
                out.push(' ');
                control_word = false;
            } else if !left.tex.is_empty() {
                if matches!(left.class, Class::BinaryCall | Class::Spaced) && !out.ends_with(' ')
                    || control_word && left.tex.starts_with(|c: char| c.is_ascii_alphanumeric())
                {
                    out.push(' ');
                }
                control_word = left.class != Class::Tight && is_control(&left.tex);
                out.push_str(&left.tex);
            }
        }
        self.several = items > 1;
        Ok(out)
    }

    fn attachment(&mut self, depth: usize, script: bool) -> Result<Atom> {
        let mut base = self.atom(depth)?;
        if script {
            return Ok(base);
        }
        let mut sub = None;
        let mut sup = None;
        let mut primes = String::new();
        loop {
            let save = self.rest;
            self.trim();
            let Some(c @ ('_' | '^' | '\'')) = self.peek() else {
                self.rest = save;
                break;
            };
            self.pop();
            if c == '\'' {
                primes.push('\'');
                continue;
            }
            if !primes.is_empty() {
                base = scripts(base, sub.take(), sup.take());
                base = if base.class == Class::Binary {
                    Atom::new(weavon_data::concat3(&base.tex, " ", &primes), Class::Spaced)
                } else {
                    Atom::ordinary(weavon_data::concat2(&base.tex, &primes))
                };
                primes.clear();
            } else if if c == '_' { &sub } else { &sup }.is_some() {
                base = scripts(base, sub.take(), sup.take());
                base.class = Class::Braced;
            }
            self.trim();
            let arg = self.attachment(depth.saturating_sub(1), true)?;
            if c == '_' {
                sub = Some(arg.inner().to_owned());
            } else {
                sup = Some(arg.inner().to_owned());
            }
        }
        base = scripts(base, sub, sup);
        if !primes.is_empty() {
            if base.class == Class::Binary {
                base = Atom::ordinary(weavon_data::concat3(" ", &base.tex, " "));
            } else if base.class == Class::Braced {
                base = Atom::ordinary(weavon_data::concat3("{", &base.tex, "}"));
            }
            base.tex.push_str(&primes);
            base.group = None;
        }
        while !self.rest.starts_with("!=") && self.take("!") {
            base.tex.push('!');
            base.group = None;
        }
        Ok(base)
    }

    fn atom(&mut self, depth: usize) -> Result<Atom> {
        if depth == 0 {
            return Err(Error::Depth);
        }
        let spaced = std::mem::take(&mut self.spaced);
        let first = self.peek().ok_or(Error::Incomplete)?;
        let symbolic = !first.is_alphanumeric();
        for shorthand in SHORTHANDS.split(' ').take_while(|_| symbolic) {
            let end = shorthand
                .char_indices()
                .next_back()
                .map_or(0, |(end, _)| end);
            if self.take(weavon_core::shared::str_to(shorthand, end)) {
                let symbol = Atom::symbol(weavon_core::shared::str_from(shorthand, end));
                if !self.compat || self.peek() != Some('(') {
                    return Ok(symbol);
                }
                let group = self.atom(depth - 1)?;
                return Ok(if symbol.class == Class::Binary {
                    let tex = weavon_data::concat3(&symbol.tex, " ", &group.tex);
                    Atom::new(tex, Class::BinaryCall)
                } else {
                    Atom::new(weavon_data::concat2(&symbol.tex, &group.tex), Class::Call)
                });
            }
        }
        let c = self.pop().ok_or(Error::Incomplete)?;
        let start = self.rest;
        let out = match c {
            '(' | '[' | '{' => return self.group(c, depth),
            '"' => {
                let mut end = 0;
                let mut escaped = false;
                for (index, c) in start.char_indices() {
                    if c == '"' && !escaped {
                        end = index;
                        break;
                    }
                    escaped = c == '\\' && !escaped;
                }
                self.rest = weavon_core::shared::str_from(start, end + 1);
                let text = decode_string(weavon_core::shared::str_to(start, end));
                Atom::ordinary(self.text(&text, spaced))
            }
            '#' => {
                let word = self.scan(|c| c.is_alphanumeric() || c == '.' || c == '-');
                if let Some(value) = self.variable(word)? {
                    Atom::ordinary(value)
                } else if word == "h" && self.take("(") {
                    let size = self.scan(|c| !matches!(c, ',' | ')'));
                    self.scan(|c| c != ')');
                    self.take(")");
                    Atom::ordinary(space(size.trim()))
                } else {
                    symbols::lookup(word).map_or_else(|| Atom::ordinary(""), Atom::symbol)
                }
            }
            '\\' if self.take("u{") => {
                let digits = self.scan(|c| c.is_ascii_hexdigit());
                let c = u32::from_str_radix(digits, 16)
                    .ok()
                    .and_then(char::from_u32);
                self.take("}");
                Atom::symbol(c.unwrap_or('\u{fffd}').encode_utf8(&mut [0; 4]))
            }
            '\\' => {
                let c = self.pop().ok_or(Error::Incomplete)?;
                if c.is_whitespace() {
                    Atom::ordinary("")
                } else {
                    Atom::symbol(c.encode_utf8(&mut [0; 4]))
                }
            }
            '0'..='9' => {
                self.scan(|c| c.is_ascii_digit() || c == '.');
                Atom::ordinary(self.since(c, start))
            }
            c if c.is_alphabetic() => {
                self.scan(char::is_alphanumeric);
                while self.rest.len() < start.len()
                    && self
                        .rest
                        .strip_prefix('.')
                        .is_some_and(|rest| rest.starts_with(char::is_alphabetic))
                {
                    self.pop();
                    self.scan(char::is_alphanumeric);
                }
                let name = self.since(c, start);
                let operator = operator(&name);
                let plain = self.compat && name.len() > c.len_utf8();
                let mut glyph = None;
                let out = if name.len() == c.len_utf8() {
                    Atom::symbol(&name)
                } else if let Some(tex) = &operator {
                    Atom::ordinary(tex.as_str())
                } else if self.peek() == Some('(') && is_function(&name) {
                    self.pop();
                    let out = self.function(&name, depth - 1)?;
                    if !plain || self.peek() != Some('(') {
                        return Ok(out);
                    }
                    out
                } else if let Some(variable) = self.variable(&name)? {
                    Atom::ordinary(variable)
                } else if weavon_ast::is_name!(name.as_str(), "smile" | "frown") {
                    Atom::new(weavon_data::concat2("\\", &name), Class::Binary)
                } else if self.compat && name == "thick" {
                    Atom::new("\\:", Class::Tight)
                } else if self.compat
                    && self.peek() != Some('(')
                    && is_function(&name)
                    && (weavon_ast::is_name!(name.as_str(), "floor" | "ceil")
                        || symbols::lookup(&weavon_data::concat2("sym.", &name)).is_none())
                {
                    Atom::ordinary("")
                } else if let [a, b] = name.as_bytes()
                    && a == b
                    && a.is_ascii_uppercase()
                {
                    let letter = weavon_core::shared::str_to(&name, 1);
                    Atom::new(
                        weavon_data::concat3("\\mathbb{", letter, "}"),
                        Class::Braced,
                    )
                } else if !matches!(name.as_str(), "dots" | "planck")
                    && let Some(symbol) = symbols::lookup(&weavon_data::concat2("sym.", &name))
                {
                    // Pandoc gives the arrow with this name no accent.
                    glyph = only_char(symbol).filter(|_| !name.starts_with("mapsto"));
                    Atom::symbol(symbol)
                } else {
                    Atom::ordinary(symbol(&name).map_or(name, str::to_owned))
                };
                if self.peek() != Some('(') {
                    return Ok(out);
                }
                let save = self.rest;
                let group = self.atom(depth - 1)?;
                if let Some(c) = glyph {
                    if let Some(close) = closing(c) {
                        return Ok(Atom::ordinary(pair(c, close, group.inner())));
                    }
                    if let Some(tex) = accented(c, group.inner()) {
                        return Ok(Atom::new(tex, Class::Call));
                    }
                }
                let rows = group.tex.starts_with("\\left. \\begin{");
                let symbol = operator.is_some() || plain;
                if rows && symbol && self.read_again(weavon_core::shared::str_from(save, 1))
                    || out.class == Class::Binary && !plain
                {
                    self.rest = save;
                    return Ok(out);
                }
                let (open, close) = if out.class == Class::Braced && plain {
                    ("{", "}")
                } else {
                    ("", if out.class == Class::Binary { " " } else { "" })
                };
                let argument = if (operator.is_some() || plain) && group.group.is_some() {
                    weavon_data::concat3("(", group.inner(), ")")
                } else {
                    group.tex
                };
                let tex = weavon_data::concat4(open, trim_tex(&out.tex), close, &argument);
                Atom::new(
                    tex,
                    if out.class == Class::Binary {
                        Class::BinaryCall
                    } else {
                        Class::Call
                    },
                )
            }
            '&' => Atom::ordinary("&"),
            c => Atom::symbol(c.encode_utf8(&mut [0; 4])),
        };
        Ok(out)
    }

    /// The character `c` and the source from `start` to the current position.
    fn since(&self, c: char, start: &str) -> String {
        let end = start.len() - self.rest.len();
        weavon_data::concat2(
            c.encode_utf8(&mut [0; 4]),
            weavon_core::shared::str_to(start, end),
        )
    }

    /// The TeX of a text. The spaces around the text are a part of it.
    fn text(&self, text: &str, spaced: bool) -> String {
        let before = if spaced { " " } else { "" };
        let after = if self.peek().is_some_and(char::is_whitespace) {
            " "
        } else {
            ""
        };
        let text = weavon_data::concat3(before, text, after);
        if text.trim().parse::<f64>().is_ok() {
            return text.replace(char::is_whitespace, "\\ ");
        }
        let mut out = String::new();
        for c in text.chars() {
            match c {
                '^' => out.push_str("\\textasciicircum"),
                '~' => out.push_str("\\textasciitilde"),
                '\\' => out.push_str("\\textbackslash"),
                '_' | '{' | '}' | '#' | '%' | '&' | '$' => {
                    out.push('\\');
                    out.push(c);
                }
                c => out.push(c),
            }
        }
        if text.chars().count() > 1 {
            weavon_data::concat3("\\text{", &out, "}")
        } else {
            out
        }
    }

    /// Goes back to the `content` of a group and makes its open delimiter a
    /// plain symbol. Returns `false` when the limit for this is reached.
    fn read_again(&mut self, content: &'a str) -> bool {
        let Some(again) = self.again.checked_sub(content.len() - self.rest.len()) else {
            return false;
        };
        self.again = again;
        self.plain.insert(content.len());
        self.rest = content;
        true
    }

    fn group(&mut self, c: char, depth: usize) -> Result<Atom> {
        let (open, closing, close) = match c {
            '(' => ("(", ')', ")"),
            '[' => ("\\lbrack", ']', "\\rbrack"),
            _ => ("\\{", '}', "\\}"),
        };
        let content = self.rest;
        if self.plain.contains(&content.len()) {
            return Ok(Atom::ordinary(open));
        }
        let mut rows = self.rows(depth - 1, &[closing, '&'])?;
        let closed = self.take(closing.encode_utf8(&mut [0; 4]));
        if rows.len() > 1 || rows.iter().any(|row| row.len() > 1) {
            if !closed && self.read_again(content) {
                return Ok(Atom::ordinary(open));
            }
            let group = (c == '(').then(|| equation(rows.clone()));
            if let Some(first) = rows.first_mut().and_then(|row| row.first_mut()) {
                *first = delimited(open, first, "", false);
            }
            if let Some(last) = rows.last_mut().and_then(|row| row.last_mut()) {
                last.push_str(if closed { close } else { "" });
            }
            let mut out = Atom::ordinary(weavon_data::concat3(
                "\\left. ",
                &equation(rows),
                " \\right.",
            ));
            out.group = group;
            return Ok(out);
        }
        let inner = rows.pop().and_then(|mut row| row.pop()).unwrap_or_default();
        let tall = c == '{' || is_tall(&inner);
        let mut out = Atom::ordinary(if closed {
            delimited(open, &inner, close, tall)
        } else {
            delimited(open, &inner, "", false)
        });
        if closed && c == '(' {
            out.group = Some(inner);
        }
        Ok(out)
    }

    fn function(&mut self, name: &str, depth: usize) -> Result<Atom> {
        if depth == 0 {
            return Err(Error::Depth);
        }
        let mut rows = Vec::new();
        let mut args = Vec::new();
        let mut several = false;
        let mut named: Vec<(String, String)> = Vec::new();
        self.trim();
        while !self.take(")") {
            if self.rest.is_empty() {
                break;
            }
            let save = self.rest;
            self.trim();
            let key = self.scan(|c| c.is_alphabetic() || c == '-').to_owned();
            self.trim();
            if !key.is_empty() && self.take(":") {
                self.trim();
                let val = self.sequence(depth, &[',', ';', ')'])?.trim().to_owned();
                if let Some((_, slot)) = named.iter_mut().find(|(k, _)| *k == key) {
                    *slot = val;
                } else {
                    named.push((key, val));
                }
            } else {
                self.rest = save;
                let rows = self.rows(depth, &[',', ';', ')', '&'])?;
                self.several &= rows.len() == 1 && rows.iter().all(|row| row.len() == 1);
                let argument = if name == "cases" && rows.len() == 1 {
                    join_rows(rows).trim_end().to_owned()
                } else {
                    equation(rows)
                };
                several |= args.is_empty() && self.several;
                args.push(argument);
            }
            if self.take(";") {
                rows.push(std::mem::take(&mut args));
            } else if !self.take(",") {
                self.take(")");
                break;
            }
        }
        let a = args.first().map_or("", String::as_str);
        let b = args.get(1).map_or("", String::as_str);
        let style =
            weavon_data::cold::lookup(weavon_data::cold::TYPST_MATH_STYLE, name).unwrap_or("");
        let style = weavon_ast::match_name! { style,
            "tilde" => tilde(a),
            _ => style,
        };
        let tex = if self.compat && style == "check" {
            weavon_data::concat3("\\overset{ˇ}{", a, "}")
        } else if !style.is_empty() {
            weavon_data::concat5("\\", style, "{", a, "}")
        } else {
            weavon_ast::match_name! { name,
                "text" => args.last().cloned().unwrap_or_default(),
                "sqrt" => weavon_data::concat3("\\sqrt{", a, "}"),
                "root" => weavon_data::concat5("\\sqrt[", a, "]{", b, "}"),
                "frac" => weavon_data::concat5("\\frac{", a, "}{", b, "}"),
                "binom" => weavon_data::concat5("\\binom{", a, "}{", b, "}"),
                "floor" | "ceil" | "norm" | "abs" | "round" => {
                    let (l, r) = weavon_ast::match_name! { name,
                        "floor" => ("\\lfloor", "\\rfloor"),
                        "ceil" => ("\\lceil", "\\rceil"),
                        "norm" => ("\\|", "\\|"),
                        "round" => ("\\lfloor", "\\rceil"),
                        _ => ("|", "|"),
                    };
                    let letter = self.compat && a.starts_with("\\mathbb{") && !several;
                    let braced = weavon_data::concat3("{", a, "}");
                    let a = if letter || self.compat && several { &braced } else { a };
                    let low = letter || !a.contains(['^', '_', '(', '{', '|']);
                    if name == "abs" && !a.is_empty() && low {
                        weavon_data::concat3("|", a, "|")
                    } else {
                        weavon_data::concat_slices(&[
                            "\\left",
                            l,
                            " ",
                            if a.is_empty() { "{}" } else { a },
                            " \\right",
                            r,
                        ])
                    }
                },
                "limits" => return Ok(Atom::new(a, Class::Limits)),
                "scripts" | "cancel" | "display" | "inline" | "script" | "sscript" | "mid"
                | "stretch" => a.into(),
                "class" => b.into(),
                "op" => {
                    let name = a.strip_prefix("\\text{").and_then(|a| a.strip_suffix('}'));
                    let name = name.unwrap_or(a);
                    let limits = named.iter().any(|(k, v)| k == "limits" && !v.contains("false"));
                    weavon_data::concat2(
                        &operator(name).unwrap_or_else(|| {
                            let name = name.replace(' ', "\\ ");
                            weavon_data::concat3("\\operatorname{", &name, "}")
                        }),
                        if limits { "\\limits" } else { "" },
                    )
                },
                "arrow" => weavon_data::concat3("\\overset{\\rightarrow}{", a, "}"),
                "overbrace" | "underbrace" | "overbracket" | "underbracket" | "overparen"
                | "underparen" => {
                    let braced = weavon_data::concat5("\\", name, "{", a, "}");
                    let command = if name.starts_with('o') { "\\overset{" } else { "\\underset{" };
                    if b.is_empty() {
                        braced
                    } else {
                        weavon_data::concat5(command, b, "}{", &braced, "}")
                    }
                },
                "accent" => {
                    // The TeX of a combining character is a command with an empty group.
                    let name = b.strip_prefix('\\').and_then(|b| b.strip_suffix("{}"));
                    let name = name.unwrap_or(b);
                    let accent = weavon_ast::match_name! { name,
                        "´" => "acute",
                        "`" => "grave",
                        "~" | "\\sim" | "˜" | "tilde" => tilde(a),
                        "\\cdot" => "dot",
                        "¨" => "ddot",
                        "˘" => "breve",
                        "¯" | "macron" => "overline",
                        "vec" => if tilde(a) == "tilde" { "vec" } else { "overrightarrow" },
                        "acute" | "bar" | "breve" | "check" | "dddot" | "ddddot" | "ddot" | "dot"
                        | "grave" | "hat" | "mathring" | "overleftarrow" | "overline" => name,
                        _ => "",
                    };
                    if accent.is_empty() {
                        weavon_data::concat5("\\overset{", b, "}{", a, "}")
                    } else {
                        weavon_data::concat5("\\", accent, "{", a, "}")
                    }
                },
                "lr" => {
                    const PAIRS: &str = "| | \\| \\| \\langle \\rangle \\lfloor \\rfloor \\lceil \\rceil";
                    let mut names = PAIRS.split(' ');
                    let body = args.join(",");
                    let mut inner = body.trim();
                    let (mut left, mut right) = (".", ".");
                    while let (Some(open), Some(close)) = (names.next(), names.next()) {
                        if left == "." && let Some(rest) = inner.strip_prefix(open) {
                            (left, inner) = (open, rest);
                        }
                        if right == "." && let Some(rest) = inner.strip_suffix(close) {
                            // `|` is also the end of the command `\|`.
                            if close != "|" || !rest.ends_with('\\') {
                                (right, inner) = (close, rest);
                            }
                        }
                    }
                    let tall = left != "|" || right != "|" || is_tall(inner);
                    delimited(left, inner, right, tall)
                },
                "attach" => {
                    let get = |key| named.iter().find(|(k, _)| k == key).map(|(_, v)| v);
                    let mut left = String::new();
                    let mut base = a.to_owned();
                    let mut script = |mark, side, main, edge| {
                        if let Some(v) = get(side) {
                            left.push_str(&weavon_data::concat3(mark, v, "}"));
                        }
                        if let Some(v) = get(edge).or_else(|| get(main)) {
                            base.push_str(&weavon_data::concat3(mark, v, "}"));
                        }
                    };
                    script("_{", "bl", "b", "br");
                    script("^{", "tl", "t", "tr");
                    let mut cover = |main, edge, command| {
                        if let (Some(v), Some(_)) = (get(main), get(edge)) {
                            base = weavon_data::concat5(command, v, "}{", &base, "}");
                        }
                    };
                    cover("t", "tr", "\\overset{");
                    cover("b", "br", "\\underset{");
                    weavon_data::concat3(if left.is_empty() { "" } else { "{}" }, &left, &base)
                },
                "mat" => {
                    rows.push(args);
                    let delim = named
                        .iter()
                        .find(|(k, _)| k == "delim")
                        .map(|(_, v)| v.as_str())
                        .unwrap_or_default();
                    weavon_ast::match_name! { delim,
                        "[" => environment("bmatrix", rows),
                        "\\{" => environment("Bmatrix", rows),
                        "\\text{||}" => environment("Vmatrix", rows),
                        "|" => weavon_data::concat3(
                            "\\left| ",
                            &(environment("matrix", rows)),
                            " \\right|",
                        ),
                        _ => environment("pmatrix", rows),
                    }
                },
                "vec" | "cases" => {
                    let rows = args
                        .into_iter()
                        .map(|value| vec![value])
                        .collect();
                    environment(if name == "cases" { "cases" } else { "pmatrix" }, rows)
                },
                _ => a.into(),
            }
        };
        Ok(Atom::ordinary(tex))
    }
}

/// The item with its scripts.
fn scripts(mut base: Atom, mut sub: Option<String>, mut sup: Option<String>) -> Atom {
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

fn join_rows(rows: Vec<Vec<String>>) -> String {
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

fn environment(name: &str, rows: Vec<Vec<String>>) -> String {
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
fn operator(name: &str) -> Option<String> {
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
fn is_tall(inner: &str) -> bool {
    inner.contains(['^', '_', '(', '{', '|']) || inner.contains("\\lbrack")
}

fn delimited(open: &str, inner: &str, close: &str, tall: bool) -> String {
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
fn is_control(tex: &str) -> bool {
    tex.rsplit_once('\\').is_some_and(|(_, name)| {
        name.len() == 1 && name != " "
            || !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphabetic())
    })
}

fn is_function(name: &str) -> bool {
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
fn space(size: &str) -> String {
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

fn symbol(name: &str) -> Option<&'static str> {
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
