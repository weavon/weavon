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
    variable: &'f mut Variable<'f>,
}

#[derive(PartialEq)]
enum Class {
    Ordinary,
    /// An item with a space on each side.
    Binary,
    /// An item that needs braces when it has scripts.
    Call,
    /// An item that needs braces when it has scripts or neighbours.
    Braced,
    /// An item that takes scripts above and below.
    Limits,
}

struct Atom {
    tex: String,
    group: Option<String>,
    class: Class,
}

impl Atom {
    fn new(tex: impl Into<String>, class: Class) -> Self {
        Self {
            tex: tex.into(),
            group: None,
            class,
        }
    }
    fn ordinary(tex: impl Into<String>) -> Self {
        Self::new(tex, Class::Ordinary)
    }
    fn symbol(symbol: &str) -> Self {
        let mut chars = symbol.chars();
        if let (Some(c), None) = (chars.next(), chars.next())
            && let Some((tex, spaced)) = symbols::character(c)
        {
            return Self::new(
                if tex.is_empty() { symbol } else { tex },
                if spaced {
                    Class::Binary
                } else if tex.starts_with('^') || tex.starts_with("\\math") {
                    Class::Braced
                } else {
                    Class::Ordinary
                },
            );
        }
        Self::ordinary(symbol)
    }
    fn inner(&self) -> &str {
        self.group.as_deref().unwrap_or(&self.tex).trim()
    }
}

/// The shorthands, with a longer one before each shorthand that starts it.
const SHORTHANDS: &str = "<==>⟺ <-->⟷ <=>⇔ <==⟸ ==>⟹ |=>⤇ <~~⬳ ~~>⟿ <->↔ <<-↞ <-<↢ <--⟵ ->>↠ >->↣ |->↦ -->⟶ >>>⋙ <<<⋘ ::=⩴ ...… ||‖ |]⟧ [|⟦ =>⇒ <~⇜ ~>⇝ <-← ->→ >=≥ <=≤ >>≫ <<≪ =:≕ :=≔ !=≠ ~∼ *∗ -−";

pub(super) fn convert(source: &str, depth: usize, variable: &mut Variable<'_>) -> Result<String> {
    let mut math = Math {
        rest: source,
        spaced: false,
        variable,
    };
    let rows = math.rows(depth, '\0')?;
    if let [row] = rows.as_slice()
        && let [equation] = row.as_slice()
    {
        return Ok(equation.clone());
    }
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1);
    let mut rows = rows;
    if columns == 1 {
        for line in rows.iter_mut().skip(1).flatten() {
            if line.starts_with("+ ") || line.starts_with("- ") {
                line.insert(0, ' ');
            }
        }
    }
    Ok(if columns % 2 == 0 {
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
    })
}

impl<'a> Math<'a, '_> {
    fn variable(&mut self, name: &str) -> Result<Option<String>> {
        Ok((self.variable)(name)
            .map_err(Error::Evaluation)?
            .map(|value| match value.as_str() {
                "\u{200a}\u{2001}" => "\\quad".into(),
                "\u{200a}\u{2001}\u{2001}" => "\\qquad".into(),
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
    fn rows(&mut self, depth: usize, end: char) -> Result<Vec<Vec<String>>> {
        if depth == 0 {
            return Err(Error::Depth);
        }
        let mut rows = Vec::new();
        let mut columns = Vec::new();
        loop {
            columns.push(self.sequence(depth, &[end, '&'])?.trim().to_owned());
            if self.take("&") {
                continue;
            }
            rows.push(std::mem::take(&mut columns));
            if self.take("\\") {
                self.trim();
                if self.peek().is_some_and(|c| c != end) {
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
                if control_word && left.tex.starts_with(|c: char| c.is_ascii_alphanumeric()) {
                    out.push(' ');
                }
                control_word = is_control(&left.tex);
                out.push_str(&left.tex);
            }
        }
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
                base = Atom::ordinary(base.tex + &std::mem::take(&mut primes));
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
                return Ok(Atom::symbol(weavon_core::shared::str_from(shorthand, end)));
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
                Atom::symbol(c.encode_utf8(&mut [0; 4]))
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
                let out = if name.len() == c.len_utf8() {
                    Atom::symbol(&name)
                } else if let Some(tex) = &operator {
                    Atom::ordinary(tex.as_str())
                } else if self.peek() == Some('(') && is_function(&name) {
                    self.pop();
                    return self.function(&name, depth - 1);
                } else if let Some(variable) = self.variable(&name)? {
                    Atom::ordinary(variable)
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
                    Atom::symbol(symbol)
                } else {
                    Atom::ordinary(symbol(&name).map_or(name, str::to_owned))
                };
                if self.peek() != Some('(') || out.class == Class::Binary {
                    return Ok(out);
                }
                let group = self.atom(depth - 1)?;
                let tex = if operator.is_some() {
                    weavon_data::concat4(&out.tex, "(", group.inner(), ")")
                } else {
                    weavon_data::concat2(&out.tex, &group.tex)
                };
                Atom::new(tex, Class::Call)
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

    fn group(&mut self, c: char, depth: usize) -> Result<Atom> {
        let (open, closing, close) = match c {
            '(' => ("(", ")", ")"),
            '[' => ("\\lbrack", "]", "\\rbrack"),
            _ => ("\\{", "}", "\\}"),
        };
        let ends: Vec<char> = closing.chars().collect();
        let inner = self.sequence(depth - 1, &ends)?;
        let closed = self.take(closing);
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
                args.push(self.sequence(depth, &[',', ';', ')'])?.trim().to_owned());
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
        let tex = if !style.is_empty() {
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
                    if name == "abs" && !a.is_empty() && !a.contains(['^', '_', '(', '{', '|']) {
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
                    let accent = weavon_ast::match_name! { b,
                        "´" | "acute" | "\u{301}" => "acute",
                        "`" | "grave" | "\u{300}" => "grave",
                        "~" | "\\sim" | "tilde" | "\u{303}" => "tilde",
                        "\\hat{}" | "hat" | "\u{302}" => "hat",
                        "." | "\\cdot" | "\u{307}" => "dot",
                        "¨" | "\u{308}" => "ddot",
                        "˘" | "\u{306}" => "breve",
                        "\u{304}" => "bar",
                        "\u{30c}" => "check",
                        "\\vec{}" => "vec",
                        "¯" | "macron" | "\u{305}" => "overline",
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
                        .map(|value| vec![value.replace('&', " & ")])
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
    if matches!(base.class, Class::Call | Class::Braced) {
        base.tex = weavon_data::concat3("{", &base.tex, "}");
    }
    if base.tex.is_empty() {
        base.tex.push_str("{}");
    }
    if is_operator_with_limits(&base.tex)
        || base.class == Class::Limits
            && (is_big(&base.tex) || operator(base.tex.trim_start_matches('\\')).is_some())
    {
        base.tex.push_str("\\limits");
    } else if base.class == Class::Limits {
        for (command, arg) in [("\\overset{", sup.take()), ("\\underset{", sub.take())] {
            if let Some(arg) = arg {
                base.tex = weavon_data::concat5(command, &arg, "}{", &base.tex, "}");
            }
        }
    }
    for (mark, arg) in [("_{", sub), ("^{", sup)] {
        if let Some(arg) = arg {
            base.tex.push_str(&weavon_data::concat3(mark, &arg, "}"));
        }
    }
    Atom::ordinary(base.tex)
}

fn join_rows(rows: Vec<Vec<String>>) -> String {
    rows.into_iter()
        .map(|row| row.join(" & "))
        .collect::<Vec<_>>()
        .join(" \\\\\n")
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
        "csch" | "ctg" | "id" | "im" | "sech" | "sinc" | "tg" | "tr"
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
        "wide" => return Some("\\text{\\quad\\quad}"),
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
