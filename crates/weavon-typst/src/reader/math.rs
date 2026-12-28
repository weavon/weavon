use weavon_core::shared::{is_haskell_alpha, is_haskell_alphanum};
mod tex;

use super::eval::decode_string;
use super::symbols;
use tex::{
    Atom, Class, accent, accented, closing, delimited, environment, fenced, is_control,
    is_function, is_tall, join_rows, only_char, operator, pair, scripts, space, symbol, tilde,
    trim_tex,
};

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
        let symbolic = !is_haskell_alphanum(first);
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
                let word = self.scan(|c| is_haskell_alphanum(c) || c == '.' || c == '-');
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
            c if is_haskell_alpha(c) => {
                self.scan(is_haskell_alphanum);
                while self.rest.len() < start.len()
                    && self
                        .rest
                        .strip_prefix('.')
                        .is_some_and(|rest| rest.starts_with(is_haskell_alpha))
                {
                    self.pop();
                    self.scan(is_haskell_alphanum);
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
            let key = self.scan(|c| is_haskell_alpha(c) || c == '-').to_owned();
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
                "accent" => accent(b, a),
                "lr" => fenced(&args.join(",")),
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
