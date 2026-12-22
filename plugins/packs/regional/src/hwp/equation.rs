//! Converts an equation script of Hangul to a LaTeX formula.
//!
//! A script is a list of terms with spaces between them. A command takes the
//! term next to it, so `1 over 2a = b` is the fraction `1/2a`, an equals
//! sign, and `b`. Braces join terms.

use std::iter::Peekable;
use std::vec::IntoIter;

const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Space,
    Word(String),
    Number(String),
    Quoted(String),
    Char(char),
}

fn tokens(script: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = script.chars().peekable();
    while let Some(ch) = chars.next() {
        let mut take = |first: Option<char>, accepts: fn(char) -> bool| {
            let mut text = String::from_iter(first);
            while let Some(ch) = chars.next_if(|&ch| accepts(ch)) {
                text.push(ch);
            }
            text
        };
        tokens.push(match ch {
            '"' => {
                let text = take(None, |ch| ch != '"');
                chars.next();
                Token::Quoted(text)
            }
            _ if ch.is_whitespace() => {
                take(None, char::is_whitespace);
                Token::Space
            }
            _ if ch.is_ascii_alphabetic() => {
                Token::Word(take(Some(ch), |ch| ch.is_ascii_alphabetic()))
            }
            _ if ch.is_ascii_digit() => {
                Token::Number(take(Some(ch), |ch| ch.is_ascii_digit() || ch == '.'))
            }
            _ if ch.is_alphabetic() && !ch.is_ascii() && !is_greek(ch) => {
                Token::Quoted(take(Some(ch), |ch| {
                    ch.is_alphabetic() && !ch.is_ascii() && !is_greek(ch)
                }))
            }
            _ => Token::Char(ch),
        });
    }
    tokens
}

fn is_greek(ch: char) -> bool {
    ('\u{370}'..='\u{3FF}').contains(&ch)
}

#[derive(Debug, Default)]
struct Atom {
    latex: String,
    starts_term: bool,
    is_group: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Group,
    Right,
    Term,
    Script,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Font {
    Italic,
    Roman,
    Bold,
}

struct Parser {
    tokens: Peekable<IntoIter<Token>>,
    depth: usize,
    font: Font,
}

pub(crate) fn latex(script: &str) -> Option<String> {
    let mut parser = Parser {
        tokens: tokens(script).into_iter().peekable(),
        depth: 0,
        font: Font::Italic,
    };
    let mut rows = parser.grid(End::Group)?;
    while parser.tokens.peek().is_some() {
        parser.tokens.next();
        rows.extend(parser.grid(End::Group)?);
    }
    rows.retain(|row| row.iter().any(|cell| !cell.is_empty()));
    match rows.as_slice() {
        [row] => Some(row.join(" ")),
        _ => Some(environment("aligned", &rows)),
    }
}

fn environment(name: &str, rows: &[Vec<String>]) -> String {
    let rows: Vec<String> = rows.iter().map(|row| row.join(" & ")).collect();
    format!(
        "\\begin{{{name}}} {} \\end{{{name}}}",
        rows.join(" \\\\ ").trim()
    )
}

fn join(atoms: Vec<Atom>) -> String {
    let mut out = String::new();
    for atom in atoms {
        let after_command = out
            .trim_end_matches(|ch: char| ch.is_ascii_alphabetic())
            .ends_with('\\');
        let needs_space = after_command && atom.latex.starts_with(|ch: char| ch.is_alphabetic());
        if !out.is_empty() && (atom.starts_term || needs_space) {
            out.push(' ');
        }
        out.push_str(&atom.latex);
    }
    out
}

impl Parser {
    fn next_token(&mut self) -> Option<Token> {
        self.tokens.next()
    }

    fn skip_space(&mut self) {
        while self
            .tokens
            .next_if(|token| *token == Token::Space)
            .is_some()
        {}
    }

    fn next_is(&mut self, ch: char) -> bool {
        self.tokens.peek() == Some(&Token::Char(ch))
    }

    fn next_is_word(&mut self, names: &[&str]) -> bool {
        matches!(self.tokens.peek(), Some(Token::Word(word))
            if names.iter().any(|name| word.eq_ignore_ascii_case(name)))
    }

    /// The rows and cells up to `end`. `#` ends a row and `&` ends a cell.
    fn grid(&mut self, end: End) -> Option<Vec<Vec<String>>> {
        let mut rows = vec![Vec::new()];
        loop {
            let cell = self.row(end)?;
            rows.last_mut()?.push(cell);
            if self.next_is('#') {
                rows.push(Vec::new());
            } else if !self.next_is('&') {
                break;
            }
            self.next_token();
        }
        if rows.len() > 1 && rows.last().is_some_and(|row| row.concat().is_empty()) {
            rows.pop();
        }
        Some(rows)
    }

    fn group_grid(&mut self) -> Option<Vec<Vec<String>>> {
        self.skip_space();
        if !self.next_is('{') {
            return Some(vec![vec![self.operand()?]]);
        }
        self.enter(|parser| {
            parser.next_token();
            let rows = parser.grid(End::Group)?;
            parser.next_token();
            Some(rows)
        })
    }

    fn enter<T>(&mut self, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        if self.depth == MAX_DEPTH {
            return None;
        }
        self.depth += 1;
        let font = self.font;
        let value = read(self);
        self.font = font;
        self.depth -= 1;
        value
    }

    fn operand(&mut self) -> Option<String> {
        self.skip_space();
        self.enter(|parser| parser.row(End::Term))
    }

    fn row(&mut self, end: End) -> Option<String> {
        let mut atoms: Vec<Atom> = Vec::new();
        let mut starts_term = true;
        loop {
            match self.tokens.peek() {
                None | Some(Token::Char('}' | '#' | '&')) => break,
                Some(Token::Space) if matches!(end, End::Term | End::Script) => break,
                Some(Token::Space) => {
                    self.skip_space();
                    starts_term = true;
                    continue;
                }
                Some(Token::Char('^' | '_')) if end == End::Script => break,
                Some(Token::Char(')' | ']' | '~' | '`'))
                    if matches!(end, End::Term | End::Script) =>
                {
                    break;
                }
                Some(Token::Char('{'))
                    if matches!(end, End::Term | End::Script) && !atoms.is_empty() =>
                {
                    break;
                }
                _ => {}
            }
            if self.next_is_word(&["right"]) {
                if end == End::Group {
                    self.next_token();
                    continue;
                }
                break;
            }
            let ends_term = match end {
                End::Group | End::Right => false,
                End::Term => self.next_is_word(&["over", "atop", "choose"]),
                End::Script => {
                    self.next_is_word(&["over", "atop", "choose"])
                        || (!atoms.is_empty() && self.next_is_word(&["sqrt"]))
                }
            };
            if ends_term {
                break;
            }
            let Some(token) = self.next_token() else {
                break;
            };
            let was_group = token == Token::Char('{');
            if let Some(latex) = self.atom(token, &mut atoms)? {
                atoms.push(Atom {
                    latex,
                    starts_term,
                    is_group: was_group,
                });
                starts_term = false;
            }
            if was_group && matches!(end, End::Term | End::Script) {
                self.scripts(&mut atoms, end)?;
                break;
            }
        }
        Some(join(atoms))
    }

    fn scripts(&mut self, atoms: &mut Vec<Atom>, end: End) -> Option<()> {
        while end != End::Script && (self.next_is('^') || self.next_is('_')) {
            let token = self.next_token()?;
            self.atom(token, atoms)?;
        }
        Some(())
    }

    fn atom(&mut self, token: Token, atoms: &mut Vec<Atom>) -> Option<Option<String>> {
        let latex = match token {
            Token::Space => return Some(None),
            Token::Number(number) => self.styled(number),
            Token::Quoted(text) => format!("\\text{{{}}}", escaped(&text)),
            Token::Char('^') => return self.script(atoms, '^'),
            Token::Char('_') => return self.script(atoms, '_'),
            Token::Char('{') => {
                let rows = self.enter(|parser| {
                    let rows = parser.grid(End::Group)?;
                    parser.next_token();
                    Some(rows)
                })?;
                match rows.as_slice() {
                    [row] if row.len() == 1 => format!("{{{}}}", row.concat()),
                    _ => environment("aligned", &rows),
                }
            }
            Token::Char(ch) => self.symbol(ch),
            Token::Word(word) => return self.word(&word, atoms),
        };
        Some(Some(latex))
    }

    fn styled(&self, text: String) -> String {
        match self.font {
            Font::Italic => text,
            Font::Roman => format!("\\mathrm{{{text}}}"),
            Font::Bold => format!("\\mathbf{{{text}}}"),
        }
    }

    fn symbol(&mut self, ch: char) -> String {
        const PAIRS: [(char, char, &str); 10] = [
            ('-', '>', "\\to"),
            ('<', '=', "\\leq"),
            ('>', '=', "\\geq"),
            ('!', '=', "\\neq"),
            ('=', '=', "\\equiv"),
            ('+', '-', "\\pm"),
            ('-', '+', "\\mp"),
            ('<', '<', "\\ll"),
            ('>', '>', "\\gg"),
            ('<', '-', "\\leftarrow"),
        ];
        for (first, second, latex) in PAIRS {
            if ch == first && self.next_is(second) {
                self.next_token();
                if ch == '<' && second == '-' && self.next_is('>') {
                    self.next_token();
                    return "\\leftrightarrow".into();
                }
                return latex.into();
            }
        }
        match ch {
            '~' => "\\ ".into(),
            '`' => "\\,".into(),
            '×' => "\\times".into(),
            '÷' => "\\div".into(),
            '±' => "\\pm".into(),
            '·' => "\\cdot".into(),
            '∞' => "\\infty".into(),
            '≤' => "\\leq".into(),
            '≥' => "\\geq".into(),
            '≠' => "\\neq".into(),
            '→' => "\\to".into(),
            _ => escaped(ch.encode_utf8(&mut [0; 4])),
        }
    }

    fn script(&mut self, atoms: &mut [Atom], mark: char) -> Option<Option<String>> {
        self.skip_space();
        let script = self.enter(|parser| parser.row(End::Script))?;
        let script = format!("{mark}{{{}}}", without_braces(&script));
        if mark == '^' && atoms.last().is_none_or(|atom| atom.latex == "\\,") {
            self.skip_space();
            if self.next_is_word(&["sqrt"]) {
                self.next_token();
                let index = script.get(2..script.len() - 1)?;
                let radicand = self.operand()?;
                return Some(Some(format!(
                    "\\sqrt[{index}]{{{}}}",
                    without_braces(&radicand)
                )));
            }
        }
        match atoms.last_mut() {
            Some(atom) => {
                atom.latex.push_str(&script);
                Some(None)
            }
            None => Some(Some(format!("{{}}{script}"))),
        }
    }

    fn term_before(atoms: &mut Vec<Atom>) -> (String, bool) {
        let mut term = Vec::new();
        while let Some(atom) = atoms.pop() {
            let ends = atom.starts_term || (term.is_empty() && atom.is_group);
            term.push(atom);
            if ends {
                break;
            }
        }
        term.reverse();
        let starts_term = term.first().is_none_or(|atom| atom.starts_term);
        (without_braces(&join(term)).to_owned(), starts_term)
    }

    fn argument(&mut self) -> Option<String> {
        let operand = self.operand()?;
        Some(without_braces(&operand).to_owned())
    }

    fn binary(&mut self, name: &str, atoms: &mut Vec<Atom>) -> Option<Option<String>> {
        let (above, starts_term) = Self::term_before(atoms);
        let below = self.argument()?;
        atoms.push(Atom {
            latex: format!("\\{name}{{{above}}}{{{below}}}"),
            starts_term,
            is_group: true,
        });
        Some(None)
    }

    fn delimiter(&mut self) -> String {
        self.skip_space();
        match self.next_token() {
            Some(Token::Char('{')) => "\\{".into(),
            Some(Token::Char('}')) => "\\}".into(),
            Some(Token::Char(ch @ ('(' | ')' | '[' | ']' | '|' | '/' | '<' | '>' | '.'))) => {
                ch.into()
            }
            Some(Token::Word(word)) => match word.to_ascii_lowercase().as_str() {
                "lbrace" => "\\{".into(),
                "rbrace" => "\\}".into(),
                "lfloor" | "rfloor" | "lceil" | "rceil" => {
                    format!("\\{}", word.to_ascii_lowercase())
                }
                _ => ".".into(),
            },
            _ => ".".into(),
        }
    }

    fn arrow(&mut self) -> Option<String> {
        self.skip_space();
        let token = self.next_token()?;
        let arrow = self.atom(token, &mut Vec::new())?;
        Some(arrow.unwrap_or_default())
    }

    fn word(&mut self, word: &str, atoms: &mut Vec<Atom>) -> Option<Option<String>> {
        if let Some(symbol) = symbol_name(word) {
            return Some(Some(symbol.into()));
        }
        if is_function(word) {
            return Some(Some(function(word)));
        }
        let lower = word.to_ascii_lowercase();
        let latex = match lower.as_str() {
            "over" => return self.binary("frac", atoms),
            "choose" => return self.binary("binom", atoms),
            "atop" => {
                let (above, starts_term) = Self::term_before(atoms);
                let below = self.argument()?;
                atoms.push(Atom {
                    latex: format!("\\begin{{matrix}} {above} \\\\ {below} \\end{{matrix}}"),
                    starts_term,
                    is_group: true,
                });
                return Some(None);
            }
            "sup" | "to" => return self.script(atoms, '^'),
            "sub" | "from" => return self.script(atoms, '_'),
            "lsub" => format!("{{}}_{{{}}}", self.argument()?),
            "lsup" => format!("{{}}^{{{}}}", self.argument()?),
            "binom" => {
                let above = self.argument()?;
                format!("\\binom{{{above}}}{{{}}}", self.argument()?)
            }
            "sqrt" => format!("\\sqrt{{{}}}", self.argument()?),
            "left" => {
                let open = self.delimiter();
                let inner = self.enter(|parser| parser.grid(End::Right))?;
                let inner = match inner.as_slice() {
                    [row] if row.len() == 1 => row.concat(),
                    _ => environment("aligned", &inner),
                };
                let close = if self.next_is_word(&["right"]) {
                    self.next_token();
                    self.delimiter()
                } else {
                    ".".into()
                };
                format!("\\left{open} {inner} \\right{close}")
            }
            "right" => return Some(None),
            "bigg" => {
                let delimiter = self.delimiter();
                format!("\\bigg{delimiter}")
            }
            "not" => format!("\\not{}", self.arrow()?),
            "rel" | "buildrel" => {
                let arrow = self.arrow()?;
                let above = self.argument()?;
                if lower == "rel" {
                    let below = self.argument()?;
                    format!("\\overset{{{above}}}{{\\underset{{{below}}}{{{arrow}}}}}")
                } else {
                    format!("\\overset{{{above}}}{{{arrow}}}")
                }
            }
            "color" => {
                self.group_grid()?;
                self.argument()?
            }
            "scale" => {
                self.skip_space();
                self.tokens
                    .next_if(|token| matches!(token, Token::Number(_)));
                return Some(None);
            }
            "cases" => environment("cases", &self.group_grid()?),
            "eqalign" => environment("aligned", &self.group_grid()?),
            "pile" | "lpile" | "rpile" | "matrix" | "ladder" | "sladder" => {
                environment("matrix", &self.matrix()?)
            }
            "pmatrix" | "bmatrix" => environment(&lower, &self.matrix()?),
            "dmatrix" => environment("vmatrix", &self.matrix()?),
            "longdiv" => {
                let divisor = self.argument()?;
                let quotient = self.argument()?;
                let steps = environment("matrix", &self.group_grid()?);
                format!(
                    "{divisor}\\,\\overset{{{quotient}}}{{\\overline{{\\left){steps}\\right.}}}}"
                )
            }
            "rm" | "roman" => return self.set_font(Font::Roman),
            "it" => return self.set_font(Font::Italic),
            "bold" => return self.set_font(Font::Bold),
            _ => match accent(&lower) {
                Some(accent) => format!("\\{accent}{{{}}}", self.argument()?),
                None => self.plain_word(word),
            },
        };
        Some(Some(latex))
    }

    fn set_font(&mut self, font: Font) -> Option<Option<String>> {
        self.font = font;
        Some(None)
    }

    /// The function name at the start of a word such as `sinx`, or the word.
    fn plain_word(&self, word: &str) -> String {
        let end = word.len().saturating_sub(1);
        match (word.get(..end), word.get(end..)) {
            (Some(name), Some(variable)) if is_function(name) => {
                format!("{} {variable}", function(name))
            }
            _ => self.styled(word.into()),
        }
    }

    /// The rows of a matrix. A matrix can have its columns as groups after
    /// `COL`.
    fn matrix(&mut self) -> Option<Vec<Vec<String>>> {
        self.skip_space();
        if !self.next_is('{') {
            return self.group_grid();
        }
        self.enter(|parser| {
            parser.next_token();
            parser.skip_space();
            let mut columns = Vec::new();
            while parser.next_is_word(&["col", "lcol", "rcol", "ccol"]) {
                parser.next_token();
                columns.push(parser.group_grid()?);
                parser.skip_space();
            }
            let rows = if columns.is_empty() {
                parser.grid(End::Group)?
            } else {
                let height = columns.iter().map(Vec::len).max().unwrap_or_default();
                let cell = |column: &Vec<Vec<String>>, row: usize| {
                    column.get(row).map(|cells| cells.concat())
                };
                (0..height)
                    .map(|row| {
                        let cells = columns.iter();
                        cells
                            .map(|column| cell(column, row).unwrap_or_default())
                            .collect()
                    })
                    .collect()
            };
            parser.next_token();
            Some(rows)
        })
    }
}

fn without_braces(latex: &str) -> &str {
    let Some(inner) = latex
        .strip_prefix('{')
        .and_then(|latex| latex.strip_suffix('}'))
    else {
        return latex;
    };
    let mut depth = 0_i32;
    let is_one_group = inner.chars().all(|ch| {
        depth += i32::from(ch == '{') - i32::from(ch == '}');
        depth >= 0
    });
    if is_one_group { inner } else { latex }
}

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '%' | '$' | '#' | '&' | '_' | '{' | '}' => out.extend(['\\', ch]),
            '\\' => out.push_str("\\backslash "),
            '^' | '~' => {}
            _ => out.push(ch),
        }
    }
    out
}

fn accent(name: &str) -> Option<&'static str> {
    Some(match name {
        "acute" => "acute",
        "grave" => "grave",
        "dot" => "dot",
        "ddot" => "ddot",
        "bar" => "overline",
        "vec" => "vec",
        "dyad" => "overleftrightarrow",
        "under" => "underline",
        "arch" => "overset{\\frown}",
        "hat" => "widehat",
        "check" => "check",
        "tilde" => "widetilde",
        _ => return None,
    })
}

const FUNCTIONS: [&str; 40] = [
    "sin", "cos", "coth", "log", "tan", "cot", "ln", "lg", "sec", "cosec", "max", "min", "csc",
    "arcsin", "lim", "Lim", "arccos", "arctan", "exp", "Exp", "arc", "sinh", "det", "gcd", "cosh",
    "tanh", "mod", "asin", "acos", "atan", "lcm", "ker", "deg", "arg", "if", "for", "and", "hom",
    "dim", "Pr",
];

fn is_function(word: &str) -> bool {
    FUNCTIONS.contains(&word)
}

fn function(word: &str) -> String {
    match word {
        "sin" | "cos" | "coth" | "log" | "tan" | "cot" | "ln" | "lg" | "sec" | "max" | "min"
        | "csc" | "arcsin" | "lim" | "arccos" | "arctan" | "exp" | "sinh" | "det" | "gcd"
        | "cosh" | "tanh" | "ker" | "deg" | "arg" | "hom" | "dim" | "Pr" => format!("\\{word}"),
        _ => format!("\\operatorname{{{word}}}"),
    }
}

/// The LaTeX command of a symbol. The case of a Greek letter and of an arrow
/// has a meaning. The case of each other name has none.
fn symbol_name(word: &str) -> Option<&'static str> {
    let exact = match word {
        "Alpha" | "ALPHA" => "\\mathrm{A}",
        "Beta" | "BETA" => "\\mathrm{B}",
        "Gamma" | "GAMMA" => "\\Gamma",
        "Delta" | "DELTA" => "\\Delta",
        "Epsilon" | "EPSILON" => "\\mathrm{E}",
        "Zeta" | "ZETA" => "\\mathrm{Z}",
        "Eta" | "ETA" => "\\mathrm{H}",
        "Theta" | "THETA" => "\\Theta",
        "Iota" | "IOTA" => "\\mathrm{I}",
        "Kappa" | "KAPPA" => "\\mathrm{K}",
        "Lambda" | "LAMBDA" => "\\Lambda",
        "Mu" | "MU" => "\\mathrm{M}",
        "Nu" | "NU" => "\\mathrm{N}",
        "Xi" | "XI" => "\\Xi",
        "Omicron" | "OMICRON" => "\\mathrm{O}",
        "Pi" | "PI" => "\\Pi",
        "Rho" | "RHO" => "\\mathrm{P}",
        "Sigma" | "SIGMA" => "\\Sigma",
        "Tau" | "TAU" => "\\mathrm{T}",
        "Upsilon" | "UPSILON" => "\\Upsilon",
        "Phi" | "PHI" => "\\Phi",
        "Chi" | "CHI" => "\\mathrm{X}",
        "Psi" | "PSI" => "\\Psi",
        "Omega" | "OMEGA" => "\\Omega",
        "LARROW" => "\\Leftarrow",
        "RARROW" => "\\Rightarrow",
        "UPARROW" => "\\Uparrow",
        "DOWNARROW" => "\\Downarrow",
        "UDARROW" => "\\Updownarrow",
        "LRARROW" => "\\Leftrightarrow",
        "VERT" => "\\|",
        _ => "",
    };
    if !exact.is_empty() {
        return Some(exact);
    }
    let lower = word.to_ascii_lowercase();
    Some(match lower.as_str() {
        "alpha" => "\\alpha",
        "beta" => "\\beta",
        "gamma" => "\\gamma",
        "delta" => "\\delta",
        "epsilon" => "\\epsilon",
        "zeta" => "\\zeta",
        "eta" => "\\eta",
        "theta" => "\\theta",
        "iota" => "\\iota",
        "kappa" => "\\kappa",
        "lambda" => "\\lambda",
        "mu" => "\\mu",
        "nu" => "\\nu",
        "xi" => "\\xi",
        "omicron" => "o",
        "pi" => "\\pi",
        "rho" => "\\rho",
        "sigma" => "\\sigma",
        "tau" => "\\tau",
        "upsilon" => "\\upsilon",
        "phi" => "\\phi",
        "chi" => "\\chi",
        "psi" => "\\psi",
        "omega" => "\\omega",
        "vartheta" => "\\vartheta",
        "varpi" => "\\varpi",
        "varsigma" => "\\varsigma",
        "varupsilon" => "\\upsilon",
        "varphi" => "\\varphi",
        "varepsilon" => "\\varepsilon",
        "aleph" => "\\aleph",
        "hbar" => "\\hbar",
        "imath" => "\\imath",
        "jmath" => "\\jmath",
        "ohm" => "\\Omega",
        "ell" | "liter" => "\\ell",
        "wp" => "\\wp",
        "imag" | "image" => "\\Im",
        "reimage" => "\\Re",
        "angstrom" => "\\mathring{A}",
        "times" => "\\times",
        "int" => "\\int",
        "oint" => "\\oint",
        "dint" => "\\iint",
        "tint" => "\\iiint",
        "odint" => "\\oiint",
        "otint" => "\\oiiint",
        "sum" => "\\sum",
        "dsum" => "\\dotplus",
        "prod" => "\\prod",
        "coprod" => "\\coprod",
        "union" => "\\bigcup",
        "inter" => "\\bigcap",
        "smallunion" | "cup" => "\\cup",
        "smallinter" | "cap" => "\\cap",
        "smallprod" => "\\Pi",
        "smallsum" => "\\Sigma",
        "sqcap" => "\\sqcap",
        "sqcup" => "\\sqcup",
        "oplus" => "\\oplus",
        "ominus" => "\\ominus",
        "otimes" => "\\otimes",
        "odot" => "\\odot",
        "oslash" => "\\oslash",
        "vee" => "\\vee",
        "wedge" => "\\wedge",
        "subset" => "\\subset",
        "supset" => "\\supset",
        "subseteq" => "\\subseteq",
        "supseteq" => "\\supseteq",
        "in" => "\\in",
        "owns" => "\\ni",
        "notin" => "\\notin",
        "leq" => "\\leq",
        "geq" => "\\geq",
        "sqsubset" => "\\sqsubset",
        "sqsupset" => "\\sqsupset",
        "sqsubseteq" => "\\sqsubseteq",
        "sqsupseteq" => "\\sqsupseteq",
        "lll" => "\\lll",
        "prec" => "\\prec",
        "succ" => "\\succ",
        "uplus" => "\\uplus",
        "plusminus" => "\\pm",
        "minusplus" => "\\mp",
        "div" | "divide" => "\\div",
        "circ" => "\\circ",
        "bullet" => "\\bullet",
        "ast" => "\\ast",
        "star" => "\\star",
        "bigcirc" => "\\bigcirc",
        "emptyset" => "\\emptyset",
        "therefore" => "\\therefore",
        "because" => "\\because",
        "identical" | "equiv" => "\\equiv",
        "exist" => "\\exists",
        "neq" => "\\neq",
        "doteq" => "\\doteq",
        "sim" => "\\sim",
        "approx" => "\\approx",
        "simeq" => "\\simeq",
        "cong" => "\\cong",
        "asymp" => "\\asymp",
        "iso" => "\\Leftrightarrow",
        "diamond" => "\\diamond",
        "forall" => "\\forall",
        "prime" => "\\prime",
        "partial" => "\\partial",
        "inf" => "\\infty",
        "lnot" => "\\lnot",
        "propto" => "\\propto",
        "xor" => "\\veebar",
        "triangled" => "\\triangledown",
        "triangle" => "\\triangle",
        "nabla" => "\\nabla",
        "dagger" => "\\dagger",
        "ddagger" => "\\ddagger",
        "larrow" => "\\leftarrow",
        "rarrow" => "\\rightarrow",
        "uparrow" => "\\uparrow",
        "downarrow" => "\\downarrow",
        "udarrow" => "\\updownarrow",
        "lrarrow" => "\\leftrightarrow",
        "nwarrow" => "\\nwarrow",
        "searrow" => "\\searrow",
        "nearrow" => "\\nearrow",
        "swarrow" => "\\swarrow",
        "hookleft" => "\\hookleftarrow",
        "hookright" => "\\hookrightarrow",
        "mapsto" => "\\mapsto",
        "vert" => "|",
        "cdots" => "\\cdots",
        "ldots" => "\\ldots",
        "vdots" => "\\vdots",
        "ddots" => "\\ddots",
        "cdot" => "\\cdot",
        "angle" => "\\angle",
        "msangle" => "\\measuredangle",
        "sangle" => "\\sphericalangle",
        "vdash" => "\\vdash",
        "hleft" => "\\dashv",
        "bot" => "\\bot",
        "top" => "\\top",
        "models" => "\\models",
        "laplace" => "\\mathcal{L}",
        "centigrade" => "{}^{\\circ}\\mathrm{C}",
        "fahrenheit" => "{}^{\\circ}\\mathrm{F}",
        "lslant" => "/",
        "rslant" => "\\backslash",
        "lbrace" => "\\{",
        "rbrace" => "\\}",
        _ => return None,
    })
}
