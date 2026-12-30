use super::{BAD, Fuel, List, Num, Result, nested};
use crate::xml::{XS, ncname};

#[derive(Default)]
pub struct Namespaces<'a> {
    pub bindings: List<(&'a str, &'a str)>,
    pub xpath1: bool,
}
pub struct Program<'a> {
    pub exprs: List<Expr<'a>>,
    pub root: usize,
    pub xpath1: bool,
}
pub enum Expr<'a> {
    Root,
    Context,
    Literal(&'a str),
    Number(Num),
    Var(&'a str),
    Step(&'a str, &'a str, &'a str),
    Filter(usize, usize),
    Call(&'a str, List<usize>),
    Unary(&'a str, usize),
    Binary(&'a str, usize, usize),
    If(usize, usize, usize),
    Bind(&'a str, &'a str, usize, usize),
    Empty,
}
struct Parser<'a, 'n> {
    tokens: List<&'a str>,
    pos: usize,
    exprs: List<Expr<'a>>,
    ns: &'n Namespaces<'a>,
}
fn tokenize<'a>(mut s: &'a str, f: &mut Fuel) -> Result<List<&'a str>> {
    let mut tokens = List::new();
    f.step(s.len())?;
    while let Some(c) = s.chars().next() {
        if crate::xml::space(c) {
            s = &s[1..];
            continue;
        }
        let mut n = c.len_utf8();
        if matches!(c, '\'' | '"') {
            loop {
                n += s[n..].find(c).ok_or(BAD)? + 1;
                if !s[n..].starts_with(c) {
                    break;
                }
                n += 1;
            }
        } else if c.is_ascii_digit()
            || c == '.' && s.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
        {
            n = s.bytes().take_while(u8::is_ascii_digit).count();
            if s[n..].starts_with('.') {
                n += 1 + s[n + 1..].bytes().take_while(u8::is_ascii_digit).count()
            }
        } else if c.is_alphabetic() || c == '_' || s.starts_with("*:") {
            n = 0;
            for x in s.chars() {
                if x == ':' && s[n..].starts_with("::") {
                    break;
                }
                if x == '*' && (n == 0 || s[..n].ends_with(':')) {
                    n += 1;
                    continue;
                }
                if !x.is_alphanumeric() && !"_.:-".contains(x) {
                    break;
                }
                n += x.len_utf8()
            }
        } else if ["//", "..", "<=", ">=", "!=", "::"]
            .iter()
            .any(|x| s.starts_with(x))
        {
            n = 2
        }
        tokens.push(&s[..n], f)?;
        s = &s[n..];
    }
    Ok(tokens)
}
fn precedence(t: &str) -> usize {
    match t {
        "," => 1,
        "or" => 2,
        "and" => 3,
        "=" | "!=" | "<" | ">" | "<=" | ">=" | "eq" | "ne" | "lt" | "le" | "gt" | "ge" => 4,
        "+" | "-" => 5,
        "*" | "div" | "idiv" | "mod" => 6,
        "|" | "union" => 7,
        "/" | "//" => 9,
        "[" => 10,
        _ => 0,
    }
}
fn function(name: &str, n: usize) -> Result<&str> {
    let name = name.strip_prefix("fn:").unwrap_or(name);
    let valid = match name {
        "last" | "position" | "true" | "false" | "current" => n == 0,
        "string" | "normalize-space" | "string-length" | "local-name" | "name"
        | "namespace-uri" | "number" => n <= 1,
        "count" | "exists" | "empty" | "boolean" | "not" | "abs" | "floor" | "ceiling" | "min"
        | "max" | "distinct-values" | "xs:date" | "xs:decimal" | "xs:integer" | "upper-case"
        | "lower-case" => n == 1,
        "sum" | "round" | "round-half-to-even" => n == 1 || n == 2,
        "contains" | "starts-with" | "ends-with" | "substring-before" | "substring-after" => n == 2,
        "concat" => n >= 2,
        "translate" => n == 3,
        "matches" | "tokenize" | "substring" => (2..=3).contains(&n),
        "doc" | "document" | "unparsed-text" | "collection" => return Err(crate::Error::UnsafeXml),
        _ => false,
    };
    if valid { Ok(name) } else { Err(BAD) }
}
impl<'a> Program<'a> {
    pub fn compile(s: &'a str, ns: &Namespaces<'a>, context: bool, f: &mut Fuel) -> Result<Self> {
        let mut p = Parser {
            tokens: tokenize(s, f)?,
            pos: 0,
            exprs: List::new(),
            ns,
        };
        let root = p.parse(1, context, f)?;
        if p.pos != p.tokens.len() {
            return Err(BAD);
        }
        Ok(Self {
            exprs: p.exprs,
            root,
            xpath1: ns.xpath1,
        })
    }
}
impl<'a> Parser<'a, '_> {
    fn push(&mut self, e: Expr<'a>, f: &mut Fuel) -> Result<usize> {
        let id = self.exprs.len();
        self.exprs.push(e, f)?;
        Ok(id)
    }
    fn peek(&self) -> &'a str {
        self.tokens.get(self.pos).copied().unwrap_or("")
    }
    fn pop(&mut self) -> Result<&'a str> {
        let token = self.peek();
        if token.is_empty() {
            return Err(BAD);
        }
        self.pos += 1;
        Ok(token)
    }
    fn take(&mut self, s: &str) -> bool {
        if self.peek() == s {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn need(&mut self, s: &str) -> Result<()> {
        if self.take(s) { Ok(()) } else { Err(BAD) }
    }
    fn parse(&mut self, min: usize, context: bool, f: &mut Fuel) -> Result<usize> {
        nested(f, |f| {
            let t = self.pop()?;
            let mut left = match t {
                "(" => {
                    if self.take(")") {
                        self.push(Expr::Empty, f)?
                    } else {
                        let inner = self.parse(1, context, f)?;
                        self.need(")")?;
                        inner
                    }
                }
                "if" if self.take("(") => {
                    let test = self.parse(1, false, f)?;
                    self.need(")")?;
                    self.need("then")?;
                    let yes = self.parse(2, false, f)?;
                    self.need("else")?;
                    let no = self.parse(2, false, f)?;
                    self.push(Expr::If(test, yes, no), f)?
                }
                "some" | "every" | "for" if self.take("$") => {
                    let var = self.pop()?;
                    self.need("in")?;
                    let seq = self.parse(2, false, f)?;
                    self.need(if t == "for" { "return" } else { "satisfies" })?;
                    let body = self.parse(2, false, f)?;
                    self.push(Expr::Bind(t, var, seq, body), f)?
                }
                "$" => {
                    let var = self.pop()?;
                    self.push(Expr::Var(var), f)?
                }
                "+" | "-" => {
                    let a = self.parse(8, false, f)?;
                    self.push(Expr::Unary(t, a), f)?
                }
                "." => self.push(Expr::Context, f)?,
                ".." => self.push(Expr::Step("parent", "*", "*"), f)?,
                "/" | "//" => {
                    let root = self.push(Expr::Root, f)?;
                    if t == "/" && matches!(self.peek(), "" | ")" | "]" | "|" | ",") {
                        root
                    } else {
                        let rhs = self.parse(10, false, f)?;
                        self.push(Expr::Binary(t, root, rhs), f)?
                    }
                }
                _ if t.starts_with(['\'', '"']) => self.push(Expr::Literal(t), f)?,
                _ if t.starts_with('.') || t.as_bytes()[0].is_ascii_digit() => {
                    self.push(Expr::Number(Num::parse(t)?), f)?
                }
                _ if self.take("(") => {
                    let mut args = List::new();
                    if !self.take(")") {
                        loop {
                            args.push(self.parse(2, false, f)?, f)?;
                            if self.take(")") {
                                break;
                            }
                            self.need(",")?;
                        }
                    }
                    self.push(Expr::Call(function(t, args.len())?, args), f)?
                }
                _ => {
                    let (axis, q) = if t == "@" {
                        ("attribute", self.pop()?)
                    } else if self.take("::") {
                        (t, self.pop()?)
                    } else {
                        ("child", t)
                    };
                    if !matches!(
                        axis,
                        "child"
                            | "attribute"
                            | "self"
                            | "parent"
                            | "ancestor"
                            | "ancestor-or-self"
                            | "descendant"
                            | "descendant-or-self"
                            | "preceding-sibling"
                            | "following-sibling"
                    ) {
                        return Err(BAD);
                    }
                    let (uri, l) = if q == "*" {
                        ("*", "*")
                    } else if let Some((p, l)) = q.split_once(':') {
                        f.step(self.ns.bindings.len())?;
                        let uri = match p {
                            "*" => "*",
                            "xml" => "http://www.w3.org/XML/1998/namespace",
                            "xs" => XS,
                            _ => self.ns.bindings.iter().find(|(k, _)| *k == p).ok_or(BAD)?.1,
                        };
                        (uri, l)
                    } else {
                        ("", q)
                    };
                    if l != "*" && !ncname(l) {
                        return Err(BAD);
                    }
                    let mut step = self.push(Expr::Step(axis, uri, l), f)?;
                    if context {
                        while self.take("[") {
                            let pred = self.parse(1, false, f)?;
                            self.need("]")?;
                            step = self.push(Expr::Filter(step, pred), f)?;
                        }
                        let root = self.push(Expr::Root, f)?;
                        self.push(Expr::Binary("//", root, step), f)?
                    } else {
                        step
                    }
                }
            };
            loop {
                let op = self.peek();
                let prec = precedence(op);
                if prec < min {
                    break;
                }
                self.pos += 1;
                if op == "[" {
                    let pred = self.parse(1, false, f)?;
                    self.need("]")?;
                    left = self.push(Expr::Filter(left, pred), f)?;
                } else {
                    let rhs = self.parse(prec + 1, context && matches!(op, "|" | "union"), f)?;
                    left = self.push(Expr::Binary(op, left, rhs), f)?;
                }
            }
            Ok(left)
        })
    }
}
