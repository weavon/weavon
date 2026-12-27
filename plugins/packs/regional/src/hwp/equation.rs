//! Converts an equation script of Hangul to a LaTeX formula.
//!
//! A script is a list of terms with spaces between them. A command takes the
//! term next to it, so `1 over 2a = b` is the fraction `1/2a`, an equals
//! sign, and `b`. Braces join terms.

use std::iter::Peekable;
use std::vec::IntoIter;

use weavon_plugin_kit::text::can_look_up;
use weavon_plugin_kit::work::{Kept, Work, check_fuel, push, release};
use weavon_plugin_sdk::{Failure, fueled, proceed};

use crate::Budget;

const MAX_DEPTH: usize = 32;
/// The bytes of the formula budget that one place uses in a matrix that has its
/// columns as groups.
const PLACE_BYTES: usize = 16;
const UNITS_PER_BYTE: u64 = 60;
const UNITS_PER_TOKEN: u64 = 1_600;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Space,
    Word(String),
    Number(String),
    Quoted(String),
    Char(char),
}

fn tokens(script: &str, work: &Work) -> Result<Vec<Token>, Failure> {
    let mut tokens = Kept::new(Vec::new());
    let mut chars = script.chars().peekable();
    while let Some(ch) = chars.next() {
        work.spend(1, UNITS_PER_TOKEN)?;
        let mut take = |first: Option<char>, accepts: fn(char) -> bool| {
            let mut text = String::from_iter(first);
            while let Some(ch) = chars.next_if(|&ch| accepts(ch)) {
                text.push(ch);
            }
            text
        };
        let token = match ch {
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
        };
        push(&mut tokens, token)?;
    }
    Ok(Kept::into_inner(tokens))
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

enum Stop {
    NoFormula,
    Failure(Failure),
}

impl From<Failure> for Stop {
    fn from(failure: Failure) -> Self {
        Stop::Failure(failure)
    }
}

type Parsed<T> = Result<T, Stop>;

struct Parser<'b> {
    tokens: Peekable<IntoIter<Token>>,
    depth: usize,
    font: Font,
    budget: &'b mut Budget,
}

pub(crate) fn latex(script: &str, budget: &mut Budget) -> Result<Option<String>, Failure> {
    const UNITS_PER_RELEASED_TOKEN: u64 = 400;
    budget.work.spend(script.len(), UNITS_PER_BYTE)?;
    if !can_look_up(script) {
        return Err(Failure::Limit);
    }
    let tokens = tokens(script, &budget.work)?;
    check_fuel(tokens.len() as u64 * UNITS_PER_TOKEN)?;
    let mut parser = Kept::new(Parser {
        tokens: tokens.into_iter().peekable(),
        depth: 0,
        font: Font::Italic,
        budget,
    });
    let latex = match parser.formula() {
        Ok(latex) => Some(latex),
        Err(Stop::NoFormula) => None,
        Err(Stop::Failure(failure)) => return Err(failure),
    };
    let released = parser.tokens.len() as u64 * UNITS_PER_RELEASED_TOKEN;
    release(parser, released);
    Ok(latex)
}

/// The rows of a formula, with the cells of each row.
type Rows = Kept<Vec<Vec<String>>>;

/// The measured fuel to join the cells of `rows`, and to release them.
fn units_of(rows: &[Vec<String>]) -> u64 {
    const UNITS_PER_ROW: u64 = 900;
    const UNITS_PER_CELL: u64 = 400;
    let units = rows
        .iter()
        .map(|row| UNITS_PER_ROW + row.len() as u64 * UNITS_PER_CELL);
    units.sum()
}

/// Gives `rows` to `write`, and then releases them. Without the fuel for both steps, this
/// ends the run as [`proceed`] does.
fn write_rows(rows: Rows, write: impl FnOnce(&[Vec<String>]) -> String) -> String {
    if !proceed(units_of(&rows)) {
        return String::new();
    }
    write(&Kept::into_inner(rows))
}

fn environment(name: &str, rows: Rows) -> String {
    write_rows(rows, |rows| {
        let rows: Vec<String> = rows.iter().map(|row| row.join(" & ")).collect();
        format!(
            "\\begin{{{name}}} {} \\end{{{name}}}",
            rows.join(" \\\\ ").trim()
        )
    })
}

/// The formula of `rows`, which has no environment when it is one cell.
fn aligned(rows: Rows) -> String {
    match rows.as_slice() {
        [row] if row.len() == 1 => write_rows(rows, |rows| {
            rows.iter().flatten().map(String::as_str).collect()
        }),
        _ => environment("aligned", rows),
    }
}

fn join(atoms: Vec<Atom>) -> String {
    let mut out = String::new();
    for atom in fueled(atoms) {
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

impl Parser<'_> {
    fn formula(&mut self) -> Parsed<String> {
        let mut rows = self.grid(End::Group)?;
        while self.tokens.peek().is_some() {
            self.tokens.next();
            rows.extend(Kept::into_inner(self.grid(End::Group)?));
        }
        check_fuel(units_of(&rows))?;
        rows.retain(|row| row.iter().any(|cell| !cell.is_empty()));
        Ok(match rows.as_slice() {
            [_] => write_rows(rows, |rows| rows.iter().map(|row| row.join(" ")).collect()),
            _ => environment("aligned", rows),
        })
    }

    fn join(&mut self, atoms: Vec<Atom>) -> Parsed<String> {
        let latex = join(atoms);
        self.budget.spend_formula(latex.len() + 1)?;
        Ok(latex)
    }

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
    fn grid(&mut self, end: End) -> Parsed<Rows> {
        let mut rows = Kept::new(Vec::new());
        let mut row = Kept::new(Vec::new());
        loop {
            push(&mut row, self.row(end)?)?;
            if self.next_is('#') {
                push(&mut rows, std::mem::take(&mut *row))?;
            } else if !self.next_is('&') {
                break;
            }
            self.next_token();
        }
        if rows.is_empty() || row.iter().any(|cell| !cell.is_empty()) {
            push(&mut rows, Kept::into_inner(row))?;
        }
        Ok(rows)
    }

    fn group_grid(&mut self) -> Parsed<Rows> {
        self.skip_space();
        if !self.next_is('{') {
            return Ok(Kept::new(vec![vec![self.operand()?]]));
        }
        self.enter(|parser| {
            parser.next_token();
            let rows = parser.grid(End::Group)?;
            parser.next_token();
            Ok(rows)
        })
    }

    fn enter<T>(&mut self, read: impl FnOnce(&mut Self) -> Parsed<T>) -> Parsed<T> {
        if self.depth == MAX_DEPTH {
            return Err(Stop::NoFormula);
        }
        self.depth += 1;
        let font = self.font;
        let value = read(self);
        self.font = font;
        self.depth -= 1;
        value
    }

    fn operand(&mut self) -> Parsed<String> {
        self.skip_space();
        self.enter(|parser| parser.row(End::Term))
    }

    fn row(&mut self, end: End) -> Parsed<String> {
        let mut atoms: Kept<Vec<Atom>> = Kept::new(Vec::new());
        let mut starts_term = true;
        loop {
            check_fuel(0)?;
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
                let atom = Atom {
                    latex,
                    starts_term,
                    is_group: was_group,
                };
                push(&mut atoms, atom)?;
                starts_term = false;
            }
            if was_group && matches!(end, End::Term | End::Script) {
                self.scripts(&mut atoms, end)?;
                break;
            }
        }
        self.join(Kept::into_inner(atoms))
    }

    fn scripts(&mut self, atoms: &mut Vec<Atom>, end: End) -> Parsed<()> {
        while end != End::Script && (self.next_is('^') || self.next_is('_')) {
            let token = self.next_token().ok_or(Stop::NoFormula)?;
            self.atom(token, atoms)?;
        }
        Ok(())
    }

    fn atom(&mut self, token: Token, atoms: &mut Vec<Atom>) -> Parsed<Option<String>> {
        let latex = match token {
            Token::Space => return Ok(None),
            Token::Number(number) => self.styled(number),
            Token::Quoted(text) => {
                check_fuel(text.len() as u64 * UNITS_PER_BYTE)?;
                format!("\\text{{{}}}", escaped(&text))
            }
            Token::Char('^') => return self.script(atoms, '^'),
            Token::Char('_') => return self.script(atoms, '_'),
            Token::Char('{') => {
                let rows = self.enter(|parser| {
                    let rows = parser.grid(End::Group)?;
                    parser.next_token();
                    Ok(rows)
                })?;
                match rows.as_slice() {
                    [row] if row.len() == 1 => format!("{{{}}}", aligned(rows)),
                    _ => aligned(rows),
                }
            }
            Token::Char(ch) => self.symbol(ch),
            Token::Word(word) => return self.word(&word, atoms),
        };
        Ok(Some(latex))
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

    fn script(&mut self, atoms: &mut [Atom], mark: char) -> Parsed<Option<String>> {
        self.skip_space();
        let script = self.enter(|parser| parser.row(End::Script))?;
        let script = without_braces(&script);
        if mark == '^' && atoms.last().is_none_or(|atom| atom.latex == "\\,") {
            self.skip_space();
            if self.next_is_word(&["sqrt"]) {
                self.next_token();
                let radicand = self.operand()?;
                return Ok(Some(format!(
                    "\\sqrt[{script}]{{{}}}",
                    without_braces(&radicand)
                )));
            }
        }
        let script = format!("{mark}{{{script}}}");
        match atoms.last_mut() {
            Some(atom) => {
                atom.latex.push_str(&script);
                Ok(None)
            }
            None => Ok(Some(format!("{{}}{script}"))),
        }
    }

    fn term_before(&mut self, atoms: &mut Vec<Atom>) -> Parsed<(String, bool)> {
        let mut term = Kept::new(Vec::new());
        while let Some(atom) = atoms.pop() {
            let ends = atom.starts_term || (term.is_empty() && atom.is_group);
            push(&mut term, atom)?;
            if ends {
                break;
            }
        }
        term.reverse();
        let starts_term = term.first().is_none_or(|atom| atom.starts_term);
        let term = self.join(Kept::into_inner(term))?;
        Ok((without_braces(&term).to_owned(), starts_term))
    }

    fn argument(&mut self) -> Parsed<String> {
        let operand = self.operand()?;
        Ok(without_braces(&operand).to_owned())
    }

    fn binary(&mut self, name: &str, atoms: &mut Vec<Atom>) -> Parsed<Option<String>> {
        let (above, starts_term) = self.term_before(atoms)?;
        let below = self.argument()?;
        atoms.push(Atom {
            latex: format!("\\{name}{{{above}}}{{{below}}}"),
            starts_term,
            is_group: true,
        });
        Ok(None)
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

    fn arrow(&mut self) -> Parsed<String> {
        self.skip_space();
        let token = self.next_token().ok_or(Stop::NoFormula)?;
        let arrow = self.enter(|parser| parser.atom(token, &mut Vec::new()))?;
        Ok(arrow.unwrap_or_default())
    }

    fn word(&mut self, word: &str, atoms: &mut Vec<Atom>) -> Parsed<Option<String>> {
        if let Some(symbol) = symbol_name(word) {
            return Ok(Some(symbol.into()));
        }
        if is_function(word) {
            return Ok(Some(function(word)));
        }
        let lower = word.to_ascii_lowercase();
        let latex = match lower.as_str() {
            "over" => return self.binary("frac", atoms),
            "choose" => return self.binary("binom", atoms),
            "atop" => {
                let (above, starts_term) = self.term_before(atoms)?;
                let below = self.argument()?;
                atoms.push(Atom {
                    latex: format!("\\begin{{matrix}} {above} \\\\ {below} \\end{{matrix}}"),
                    starts_term,
                    is_group: true,
                });
                return Ok(None);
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
                let inner = aligned(self.enter(|parser| parser.grid(End::Right))?);
                let close = if self.next_is_word(&["right"]) {
                    self.next_token();
                    self.delimiter()
                } else {
                    ".".into()
                };
                format!("\\left{open} {inner} \\right{close}")
            }
            "right" => return Ok(None),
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
                return Ok(None);
            }
            "cases" => environment("cases", self.group_grid()?),
            "eqalign" => environment("aligned", self.group_grid()?),
            "pile" | "lpile" | "rpile" | "matrix" | "ladder" | "sladder" => {
                environment("matrix", self.matrix()?)
            }
            "pmatrix" | "bmatrix" => environment(&lower, self.matrix()?),
            "dmatrix" => environment("vmatrix", self.matrix()?),
            "longdiv" => {
                let divisor = self.argument()?;
                let quotient = self.argument()?;
                let steps = environment("matrix", self.group_grid()?);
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
        Ok(Some(latex))
    }

    fn set_font(&mut self, font: Font) -> Parsed<Option<String>> {
        self.font = font;
        Ok(None)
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
    fn matrix(&mut self) -> Parsed<Rows> {
        self.skip_space();
        if !self.next_is('{') {
            return self.group_grid();
        }
        self.enter(|parser| {
            parser.next_token();
            parser.skip_space();
            let mut columns = Kept::new(Vec::new());
            while parser.next_is_word(&["col", "lcol", "rcol", "ccol"]) {
                parser.next_token();
                push(&mut columns, Kept::into_inner(parser.group_grid()?))?;
                parser.skip_space();
            }
            let rows = if columns.is_empty() {
                parser.grid(End::Group)?
            } else {
                let height = columns.iter().map(Vec::len).max().unwrap_or_default();
                let places = height.saturating_mul(columns.len());
                let bytes = places.saturating_mul(PLACE_BYTES);
                parser.budget.spend_formula(bytes)?;
                check_fuel(columns.iter().map(|column| units_of(column)).sum())?;
                let columns = Kept::into_inner(columns);
                let cell = |column: &Vec<Vec<String>>, row: usize| {
                    column.get(row).map(|cells| cells.concat())
                };
                let rows = (0..height).map(|row| {
                    let cells = columns.iter();
                    let cells = cells.map(|column| cell(column, row).unwrap_or_default());
                    cells.collect()
                });
                Kept::new(rows.collect())
            };
            parser.next_token();
            Ok(rows)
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
