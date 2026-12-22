//! The tokens of a Pikchr source and the expansion of its macros.
//!
//! The expansion runs before the parser. A macro body is a list of tokens,
//! so an expansion cannot join two tokens or open a comment.

use std::collections::HashMap;
use std::iter::Peekable;
use std::str::CharIndices;

use weavon_core::shared::{named_entity, numeric_entity};

use crate::diagrams::budget::Budget;
use crate::diagrams::error::ParseError;

/// The largest number of tokens that the expansion reads or writes.
const MAX_TOKENS: usize = 1 << 17;
/// The largest number of macro calls inside each other.
const MAX_MACRO_DEPTH: usize = 16;

pub(super) type Parsed<T> = Result<T, ParseError>;

/// The operators, with the longer ones first.
const SYMBOLS: [(&str, &str); 32] = [
    ("<->", "<->"),
    ("->", "->"),
    ("<-", "<-"),
    ("\u{2192}", "->"),
    ("\u{2190}", "<-"),
    ("\u{2194}", "<->"),
    ("==", "=="),
    ("+=", "+="),
    ("-=", "-="),
    ("*=", "*="),
    ("/=", "/="),
    ("=", "="),
    ("+", "+"),
    ("-", "-"),
    ("*", "*"),
    ("/", "/"),
    ("(", "("),
    (")", ")"),
    ("[", "["),
    ("]", "]"),
    ("{", "{"),
    ("}", "}"),
    (",", ","),
    ("<", "<"),
    (">", ">"),
    (":", ":"),
    (".", "."),
    ("%", "%"),
    ("&rarr;", "->"),
    ("&larr;", "<-"),
    ("&leftrightarrow;", "<->"),
    ("&harr;", "<->"),
];

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Tok {
    /// The end of a statement.
    End,
    Text(String),
    /// A number, with its unit changed to inches.
    Number(f64),
    /// An ordinal, for example `2nd`.
    Nth(usize),
    /// A word that starts with a small letter, `$`, `@` or `_`.
    Word(String),
    /// A word that starts with a capital letter.
    Label(String),
    Symbol(&'static str),
    /// `$1` to `$9` in a macro body.
    Argument(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Token {
    pub(super) tok: Tok,
    pub(super) line: usize,
    /// Whether the token follows the one before it without a space.
    joined: bool,
}

/// Reads the tokens of a source and expands its macros.
pub(super) fn tokens(source: &str, budget: &Budget) -> Parsed<Vec<Token>> {
    let tokens = scan(source, budget)?;
    let mut expander = Expander {
        macros: HashMap::new(),
        out: Vec::with_capacity(tokens.len() + 1),
        work: 0,
        budget,
    };
    expander.expand(&tokens, &[], 0)?;
    let line = tokens.last().map_or(1, |token| token.line);
    expander.out.push(Token {
        tok: Tok::End,
        line,
        joined: false,
    });
    Ok(expander.out)
}

fn scan(source: &str, budget: &Budget) -> Parsed<Vec<Token>> {
    let mut out: Vec<Token> = Vec::new();
    let mut line = 1;
    let mut end = 0;
    let mut chars = source.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        budget.step()?;
        let rest = &source[at..];
        let tok = match c {
            '\n' | ';' => Tok::End,
            _ if c.is_whitespace() => continue,
            '\\' if rest[1..]
                .trim_start_matches([' ', '\t', '\r'])
                .starts_with('\n') =>
            {
                while chars.next_if(|&(_, c)| c != '\n').is_some() {}
                chars.next();
                line += 1;
                continue;
            }
            '#' => {
                skip_line(&mut chars);
                continue;
            }
            '/' if rest.starts_with("//") => {
                skip_line(&mut chars);
                continue;
            }
            '/' if rest.starts_with("/*") => {
                let Some(size) = rest[2..].find("*/") else {
                    return Err(ParseError::syntax(line, "a comment has no end"));
                };
                line += rest[..size + 2].matches('\n').count();
                skip_to(&mut chars, at + size + 4);
                continue;
            }
            '"' => string(source, &mut chars, line)?,
            _ if c.is_ascii_digit() || c == '.' && starts_with_digit(&rest[1..]) => {
                let (tok, size) = number(rest, line)?;
                skip_to(&mut chars, at + size);
                tok
            }
            _ if c.is_ascii_alphabetic() || matches!(c, '$' | '@' | '_') => {
                let size = rest
                    .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '$' | '@' | '_')))
                    .unwrap_or(rest.len());
                skip_to(&mut chars, at + size);
                word(&rest[..size])
            }
            _ => {
                let Some((text, symbol)) = SYMBOLS.iter().find(|(text, _)| rest.starts_with(text))
                else {
                    return Err(ParseError::syntax(
                        line,
                        weavon_ast::join_text!("the character '", c, "' is not expected"),
                    ));
                };
                skip_to(&mut chars, at + text.len());
                Tok::Symbol(symbol)
            }
        };
        let next = chars.peek().map_or(source.len(), |&(at, _)| at);
        let number = line;
        line += source[at..next].matches('\n').count();
        out.push(Token {
            tok,
            line: number,
            joined: end == at && at > 0,
        });
        end = next;
    }
    Ok(out)
}

type Chars<'a> = Peekable<CharIndices<'a>>;

fn skip_line(chars: &mut Chars<'_>) {
    while chars.next_if(|&(_, c)| c != '\n').is_some() {}
}

fn skip_to(chars: &mut Chars<'_>, end: usize) {
    while chars.next_if(|&(at, _)| at < end).is_some() {}
}

fn starts_with_digit(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_digit())
}

fn string(source: &str, chars: &mut Chars<'_>, line: usize) -> Parsed<Tok> {
    let mut text = String::new();
    while let Some((_, c)) = chars.next() {
        match c {
            '"' => {
                crate::diagrams::graph::check_label(&text)
                    .map_err(|error| ParseError::syntax(line, *error.0))?;
                return Ok(Tok::Text(text));
            }
            '\\' => match chars.next() {
                Some((_, c @ ('"' | '\\'))) => text.push(c),
                Some((_, c)) => text.extend(['\\', c]),
                None => break,
            },
            '&' => match chars.peek().and_then(|&(at, _)| entity(source.get(at..)?)) {
                Some((value, size)) => {
                    text.push_str(&value);
                    chars.nth(size - 1);
                }
                None => text.push('&'),
            },
            _ if c.is_whitespace() => text.push(' '),
            _ => text.push(c),
        }
    }
    Err(ParseError::syntax(line, "a text has no closing quote"))
}

/// Decodes an HTML entity after its `&`. The result has the size in bytes,
/// which is also the number of characters.
fn entity(text: &str) -> Option<(String, usize)> {
    let size = text.bytes().take(32).position(|byte| byte == b';')?;
    let name = text.get(..size)?;
    let value = match name.strip_prefix('#') {
        None => named_entity(text.get(..=size)?)?.to_owned(),
        Some(code) => match code.strip_prefix(['x', 'X']) {
            Some(digits) => numeric_entity(digits, true)?.to_string(),
            None => numeric_entity(code, false)?.to_string(),
        },
    };
    Some((value, size + 1))
}

/// Reads a number with its unit, or an ordinal. The result has the size in
/// bytes.
fn number(text: &str, line: usize) -> Parsed<(Tok, usize)> {
    let digits = |text: &str| {
        text.find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len())
    };
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        let size = hex
            .find(|c: char| !c.is_ascii_hexdigit())
            .unwrap_or(hex.len());
        let value = u32::from_str_radix(&hex[..size], 16)
            .map_err(|_| ParseError::syntax(line, "a hexadecimal number is not correct"))?;
        return Ok((Tok::Number(f64::from(value)), size + 2));
    }
    let whole = digits(text);
    let suffix = text.get(whole..whole + 2).unwrap_or_default();
    if matches!(suffix, "st" | "nd" | "rd" | "th") {
        let nth = text[..whole].parse().unwrap_or(0);
        return Ok((Tok::Nth(nth), whole + 2));
    }
    let mut size = whole;
    if text[size..].starts_with('.') {
        size += 1 + digits(&text[size + 1..]);
    }
    if let Some(power) = text[size..].strip_prefix(['e', 'E']) {
        let sign = usize::from(power.starts_with(['+', '-']));
        let count = digits(&power[sign..]);
        if count > 0 {
            size += 1 + sign + count;
        }
    }
    let value: f64 = text[..size]
        .parse()
        .map_err(|_| ParseError::syntax(line, "a number is not correct"))?;
    // The number of units in one inch.
    let unit = match text.get(size..size + 2).unwrap_or_default() {
        "in" => Some(1.0),
        "cm" => Some(2.54),
        "mm" => Some(25.4),
        "px" => Some(96.0),
        "pt" => Some(72.0),
        "pc" => Some(6.0),
        _ => None,
    };
    if let Some(unit) = unit {
        return Ok((Tok::Number(value / unit), size + 2));
    }
    Ok((Tok::Number(value), size))
}

fn word(text: &str) -> Tok {
    if let Some(digits) = text.strip_prefix('$')
        && let Ok(index @ 1..=9) = digits.parse::<usize>()
    {
        return Tok::Argument(index);
    }
    if text.starts_with(|c: char| c.is_ascii_uppercase()) {
        return Tok::Label(text.to_owned());
    }
    match text {
        "first" => Tok::Nth(1),
        "previous" => Tok::Word("last".to_owned()),
        _ => Tok::Word(text.to_owned()),
    }
}

struct Expander<'a> {
    macros: HashMap<String, std::rc::Rc<[Token]>>,
    out: Vec<Token>,
    /// The number of tokens that the expansion has read or copied.
    work: usize,
    budget: &'a Budget,
}

impl Expander<'_> {
    fn expand(&mut self, tokens: &[Token], args: &[Vec<Token>], depth: usize) -> Parsed<()> {
        let mut at = 0;
        while let Some(token) = tokens.get(at) {
            self.spend(1, token.line)?;
            at += 1;
            match &token.tok {
                Tok::Argument(index) => {
                    if let Some(arg) = args.get(index - 1) {
                        self.enter(arg, &[], depth, token.line)?;
                    }
                }
                Tok::Word(word) if word == "define" => {
                    at = self.define(tokens, at, token.line)?;
                }
                Tok::Word(word) => {
                    let Some(body) = self.macros.get(word).cloned() else {
                        self.out.push(token.clone());
                        continue;
                    };
                    let mut values = Vec::new();
                    if tokens
                        .get(at)
                        .is_some_and(|next| next.joined && next.tok == Tok::Symbol("("))
                    {
                        (values, at) = self.arguments(tokens, at + 1, args, token.line)?;
                    }
                    self.enter(&body, &values, depth, token.line)?;
                }
                _ => self.out.push(token.clone()),
            }
        }
        Ok(())
    }

    fn enter(
        &mut self,
        body: &[Token],
        args: &[Vec<Token>],
        depth: usize,
        line: usize,
    ) -> Parsed<()> {
        if depth >= MAX_MACRO_DEPTH {
            return Err(ParseError::syntax(
                line,
                weavon_ast::join_text!(
                    "the macros call each other more than ",
                    MAX_MACRO_DEPTH,
                    " times (the macro limit)"
                ),
            ));
        }
        self.expand(body, args, depth + 1)
    }

    fn spend(&mut self, count: usize, line: usize) -> Parsed<()> {
        self.budget.step()?;
        self.work += count;
        if self.work > MAX_TOKENS {
            return Err(ParseError::syntax(
                line,
                weavon_ast::join_text!(
                    "the source has more than ",
                    MAX_TOKENS,
                    " words and signs (the token limit)"
                ),
            ));
        }
        Ok(())
    }

    /// Reads `NAME { BODY }` and returns the place after it.
    fn define(&mut self, tokens: &[Token], at: usize, line: usize) -> Parsed<usize> {
        let error = |text: &str| Err(ParseError::syntax(line, text));
        let Some(Tok::Word(name)) = tokens.get(at).map(|token| &token.tok) else {
            return error("'define' must have a name that starts with a small letter");
        };
        if tokens.get(at + 1).map(|token| &token.tok) != Some(&Tok::Symbol("{")) {
            return error("'define' must have a body in braces");
        }
        let start = at + 2;
        let mut level = 1;
        for (index, token) in tokens.iter().enumerate().skip(start) {
            match token.tok {
                Tok::Symbol("{") => level += 1,
                Tok::Symbol("}") => level -= 1,
                _ => {}
            }
            if level == 0 {
                self.spend(index - start, line)?;
                self.macros
                    .insert(name.clone(), tokens[start..index].into());
                return Ok(index + 1);
            }
        }
        error("a macro body has no closing brace")
    }

    /// Reads the arguments of a call up to its closing parenthesis. An
    /// argument of the outer macro goes into the text of the argument.
    fn arguments(
        &mut self,
        tokens: &[Token],
        mut at: usize,
        outer: &[Vec<Token>],
        line: usize,
    ) -> Parsed<(Vec<Vec<Token>>, usize)> {
        let mut values = vec![Vec::new()];
        let mut level = 0usize;
        while let Some(token) = tokens.get(at) {
            at += 1;
            let mut part = std::slice::from_ref(token);
            match token.tok {
                Tok::Symbol(")") if level == 0 => return Ok((values, at)),
                Tok::Symbol(",") if level == 0 => {
                    values.push(Vec::new());
                    continue;
                }
                Tok::Symbol("(" | "[" | "{") => level += 1,
                Tok::Symbol(")" | "]" | "}") => level = level.saturating_sub(1),
                Tok::Argument(index) => {
                    part = outer.get(index - 1).map_or(&[], Vec::as_slice);
                }
                _ => {}
            }
            self.spend(part.len(), line)?;
            if let Some(value) = values.last_mut() {
                value.extend_from_slice(part);
            }
        }
        Err(ParseError::syntax(
            line,
            "a macro call has no closing parenthesis",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(source: &str) -> Vec<Tok> {
        tokens(source, &Budget::none())
            .expect("the source is correct")
            .into_iter()
            .map(|token| token.tok)
            .collect()
    }

    #[test]
    fn a_number_can_have_a_unit() {
        assert_eq!(
            words("2.54cm .5 96px 1e2 0x10 2nd 1.e"),
            [
                Tok::Number(1.0),
                Tok::Number(0.5),
                Tok::Number(1.0),
                Tok::Number(100.0),
                Tok::Number(16.0),
                Tok::Nth(2),
                Tok::Number(1.0),
                Tok::Word("e".to_owned()),
                Tok::End,
            ]
        );
    }

    #[test]
    fn a_comment_and_a_joined_line_give_no_token() {
        assert_eq!(
            words("box # one\n// two\n/* three\n */ box \\\n fit"),
            [
                Tok::Word("box".to_owned()),
                Tok::End,
                Tok::End,
                Tok::Word("box".to_owned()),
                Tok::Word("fit".to_owned()),
                Tok::End,
            ]
        );
        let tokens = tokens("/* a\n b */ box \\\n fit\n dot", &Budget::none()).expect("tokens");
        let lines: Vec<usize> = tokens.iter().map(|token| token.line).collect();
        assert_eq!(lines, [2, 3, 3, 4, 4]);
    }

    #[test]
    fn a_macro_gets_its_arguments() {
        assert_eq!(
            words("define two { $1 $2 }\ndefine three { two($2, ($1, x)) }\nthree(a, b)"),
            words("\n\nb (a, x)")
        );
        assert_eq!(words("define f { [$1] }; f"), words("; []"));
    }

    #[test]
    fn a_macro_that_calls_itself_gives_an_error() {
        let error = tokens("define f { f }\nf", &Budget::none()).expect_err("an endless macro");
        assert!(error.to_string().contains("the macro limit"), "{error}");
        let mut source = "define a0 { box }\n".to_owned();
        for level in 1..15 {
            let calls = format!("a{} ", level - 1).repeat(8);
            source.push_str(&format!("define a{level} {{ {calls} }}\n"));
        }
        let error = tokens(&format!("{source}a14"), &Budget::none()).expect_err("too many tokens");
        assert!(error.to_string().contains("the token limit"), "{error}");
    }
}
