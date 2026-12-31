use crate::{Error, Result, copy, decimal::Num, nested, xml::Doc};
use alloc::{borrow::Cow, rc::Rc, string::String};
use core::cmp::Ordering;
use weavon_base::{BoundedVec as List, Fuel};

mod functions;
mod parser;
use parser::Expr;
pub use parser::{Namespaces, Program};
const BAD: Error = Error::XPath;

#[derive(Clone)]
pub enum Item {
    Node(usize),
    Text(Rc<String>),
    Bool(bool),
    Number(Num),
    Date(Rc<String>),
    Nan,
}
pub type Seq = List<Item>;
pub type Vars<'a> = List<(&'a str, Seq)>;
#[derive(Clone)]
struct Focus {
    item: Item,
    pos: usize,
    size: usize,
    current: usize,
}
impl Item {
    fn node(&self) -> Result<usize> {
        if let Self::Node(i) = self {
            Ok(*i)
        } else {
            Err(BAD)
        }
    }
    fn string<'a>(&'a self, doc: &'a Doc, f: &mut Fuel) -> Result<Cow<'a, str>> {
        let s = match self {
            Self::Node(i) => doc.text(*i),
            Self::Text(s) | Self::Date(s) => s.as_str(),
            Self::Bool(b) => {
                if *b {
                    "true"
                } else {
                    "false"
                }
            }
            Self::Number(n) => {
                f.reserve(160)?;
                return Ok(Cow::Owned(n.render()?));
            }
            Self::Nan => "NaN",
        };
        f.step(s.len())?;
        Ok(Cow::Borrowed(s))
    }
    fn num(&self, doc: &Doc, f: &mut Fuel) -> Result<Num> {
        match self {
            Self::Number(n) => Ok(*n),
            Self::Bool(v) => Ok(Num::int(usize::from(*v))),
            _ => Num::parse(&self.string(doc, f)?),
        }
    }
    fn to_number(&self, doc: &Doc, f: &mut Fuel) -> Result<Self> {
        match self.num(doc, f) {
            Ok(n) => Ok(Self::Number(n)),
            Err(Error::Arithmetic)
                if crate::decimal::Decimal::read(
                    self.string(doc, f)?.trim_matches(crate::xml::space),
                )
                .is_none() =>
            {
                Ok(Self::Nan)
            }
            Err(e) => Err(e),
        }
    }
    fn text(s: &str, f: &mut Fuel) -> Result<Self> {
        f.reserve(48)?;
        Ok(Self::Text(Rc::new(copy(s, f)?)))
    }
}
fn one(item: Item, f: &mut Fuel) -> Result<Seq> {
    let mut seq = Seq::new();
    seq.push(item, f)?;
    Ok(seq)
}
fn boolean(b: bool, f: &mut Fuel) -> Result<Seq> {
    one(Item::Bool(b), f)
}
fn number(n: Num, f: &mut Fuel) -> Result<Seq> {
    one(Item::Number(n), f)
}
pub fn truth(s: &[Item]) -> Result<bool> {
    match s {
        [] | [Item::Nan] => Ok(false),
        [Item::Node(_), ..] => Ok(true),
        [Item::Bool(b)] => Ok(*b),
        [Item::Number(n)] => Ok(*n != Num::ZERO),
        [Item::Text(s)] => Ok(!s.is_empty()),
        _ => Err(BAD),
    }
}
fn single(s: &[Item]) -> Result<&Item> {
    if let [v] = s { Ok(v) } else { Err(BAD) }
}
fn ordered(items: Seq, f: &mut Fuel) -> Result<Seq> {
    f.step(
        items
            .len()
            .saturating_mul(1 + items.len().max(1).ilog2() as usize),
    )?;
    let mut ids = List::new();
    for x in items.iter() {
        ids.push(x.node()?, f)?
    }
    ids.sort_unstable();
    let mut seq = Seq::new();
    let mut last = None;
    for &i in ids.iter() {
        if last != Some(i) {
            seq.push(Item::Node(i), f)?;
            last = Some(i)
        }
    }
    Ok(seq)
}
fn compare(op: &str, a: &Item, b: &Item, doc: &Doc, f: &mut Fuel) -> Result<bool> {
    f.step(1)?;
    let ord = match (a, b) {
        (Item::Nan, _) | (_, Item::Nan) => return Ok(matches!(op, "!=" | "ne")),
        (Item::Date(_), _) | (_, Item::Date(_)) => {
            crate::decimal::date_minutes(&a.string(doc, f)?)?
                .cmp(&crate::decimal::date_minutes(&b.string(doc, f)?)?)
        }
        (Item::Number(_), _) | (_, Item::Number(_)) => a.num(doc, f)?.compare(b.num(doc, f)?),
        (Item::Bool(_), _) | (_, Item::Bool(_)) => {
            let cast = |x: &Item, f: &mut Fuel| match x.string(doc, f)?.as_ref() {
                "true" | "1" => Ok(true),
                "false" | "0" => Ok(false),
                _ => Err(BAD),
            };
            cast(a, f)?.cmp(&cast(b, f)?)
        }
        _ => a.string(doc, f)?.cmp(&b.string(doc, f)?),
    };
    Ok(match op {
        "=" | "eq" => ord == Ordering::Equal,
        "!=" | "ne" => ord != Ordering::Equal,
        "<" | "lt" => ord == Ordering::Less,
        ">" | "gt" => ord == Ordering::Greater,
        "<=" | "le" => ord != Ordering::Greater,
        ">=" | "ge" => ord != Ordering::Less,
        _ => return Err(BAD),
    })
}
impl<'a> Program<'a> {
    pub fn run(&self, doc: &Doc, id: usize, vars: &mut Vars<'a>, f: &mut Fuel) -> Result<Seq> {
        let ctx = Focus {
            item: Item::Node(id),
            pos: 1,
            size: 1,
            current: id,
        };
        self.eval(self.root, doc, &ctx, vars, f)
    }
    fn eval(
        &self,
        idx: usize,
        doc: &Doc,
        ctx: &Focus,
        vars: &mut Vars<'a>,
        f: &mut Fuel,
    ) -> Result<Seq> {
        nested(f, |f| match &self.exprs[idx] {
            Expr::Empty => Ok(Seq::new()),
            Expr::Context => one(ctx.item.clone(), f),
            Expr::Root => one(Item::Node(0), f),
            Expr::Number(n) => number(*n, f),
            Expr::Literal(s) => {
                let body = &s[1..s.len() - 1];
                let quote = &s[..1];
                if body.contains(quote) {
                    f.reserve(s.len())?;
                    let text = body.replace(if quote == "'" { "''" } else { "\"\"" }, quote);
                    one(Item::text(&text, f)?, f)
                } else {
                    one(Item::text(body, f)?, f)
                }
            }
            Expr::Var(key) => {
                f.step(vars.len())?;
                let (_, v) = vars.iter().rev().find(|(name, _)| name == key).ok_or(BAD)?;
                let mut out = Seq::new();
                f.step(v.len())?;
                for item in v.iter() {
                    out.push(item.clone(), f)?
                }
                Ok(out)
            }
            Expr::Step(axis, uri, local) => step(doc, ctx.item.node()?, axis, uri, local, f),
            Expr::Unary(op, a) => {
                let v = self.eval(*a, doc, ctx, vars, f)?;
                if v.is_empty() {
                    return Ok(v);
                }
                let n = single(&v)?.num(doc, f)?;
                number(if *op == "-" { n.neg() } else { n }, f)
            }
            Expr::If(test, yes, no) => {
                let b = truth(&self.eval(*test, doc, ctx, vars, f)?)?;
                self.eval(if b { *yes } else { *no }, doc, ctx, vars, f)
            }
            Expr::Bind(op, var, seq, body) => {
                let input = self.eval(*seq, doc, ctx, vars, f)?;
                let mut out = Seq::new();
                for item in input.into_vec() {
                    vars.push((var, one(item, f)?), f)?;
                    let v = self.eval(*body, doc, ctx, vars, f);
                    vars.pop();
                    let v = v?;
                    if *op == "for" {
                        for x in v.into_vec() {
                            out.push(x, f)?
                        }
                    } else if truth(&v)? == (*op == "some") {
                        return boolean(*op == "some", f);
                    }
                }
                if *op == "for" {
                    Ok(out)
                } else {
                    boolean(*op == "every", f)
                }
            }
            Expr::Filter(a, b) => {
                let input = self.eval(*a, doc, ctx, vars, f)?;
                let mut out = Seq::new();
                for (i, item) in input.iter().enumerate() {
                    let focus = Focus {
                        item: item.clone(),
                        pos: i + 1,
                        size: input.len(),
                        current: ctx.current,
                    };
                    let result = self.eval(*b, doc, &focus, vars, f)?;
                    let ok = if let [Item::Number(n)] = &result[..] {
                        *n == Num::int(i + 1)
                    } else {
                        truth(&result)?
                    };
                    if ok {
                        out.push(item.clone(), f)?
                    }
                }
                Ok(out)
            }
            Expr::Call(name, args) => {
                let mut values = List::new();
                for &a in args.iter() {
                    let mut value = self.eval(a, doc, ctx, vars, f)?;
                    if self.xpath1
                        && matches!(
                            *name,
                            "string"
                                | "number"
                                | "string-length"
                                | "normalize-space"
                                | "local-name"
                                | "namespace-uri"
                                | "name"
                                | "substring"
                                | "substring-before"
                                | "substring-after"
                                | "translate"
                                | "starts-with"
                                | "contains"
                                | "concat"
                                | "round"
                                | "floor"
                                | "ceiling"
                        )
                    {
                        first_node(&mut value, f)?;
                    }
                    values.push(value, f)?
                }
                functions::call(name, &values, doc, ctx, f)
            }
            Expr::Binary(op, a, b) => {
                let lhs = self.eval(*a, doc, ctx, vars, f)?;
                if matches!(*op, "and" | "or") {
                    let first = truth(&lhs)?;
                    if first == (*op == "or") {
                        return boolean(first, f);
                    }
                    return boolean(truth(&self.eval(*b, doc, ctx, vars, f)?)?, f);
                }
                if matches!(*op, "/" | "//") {
                    let mut out = Seq::new();
                    for (pos, item) in lhs.iter().enumerate() {
                        let i = item.node()?;
                        let end = if *op == "//" { doc[i].end } else { i + 1 };
                        f.step(end - i)?;
                        for j in i..end {
                            if j != i && doc[j].attribute {
                                continue;
                            }
                            let focus = Focus {
                                item: Item::Node(j),
                                pos: pos + 1,
                                size: lhs.len(),
                                current: ctx.current,
                            };
                            let v = self.eval(*b, doc, &focus, vars, f)?;
                            for x in v.into_vec() {
                                out.push(x, f)?
                            }
                        }
                    }
                    if out.iter().all(|x| matches!(x, Item::Node(_))) {
                        return ordered(out, f);
                    }
                    if out.iter().any(|x| matches!(x, Item::Node(_))) {
                        return Err(BAD);
                    }
                    return Ok(out);
                }
                let rhs = self.eval(*b, doc, ctx, vars, f)?;
                binary(op, lhs, rhs, doc, self.xpath1, f)
            }
        })
    }
}
fn first_node(s: &mut Seq, f: &mut Fuel) -> Result<()> {
    if let [Item::Node(_), _, ..] = &s[..] {
        f.step(s.len())?;
        let mut first = usize::MAX;
        while let Some(item) = s.pop() {
            first = first.min(item.node()?)
        }
        s.push(Item::Node(first), f)?;
    }
    Ok(())
}
fn binary(
    op: &str,
    mut lhs: Seq,
    mut rhs: Seq,
    doc: &Doc,
    xpath1: bool,
    f: &mut Fuel,
) -> Result<Seq> {
    match op {
        "|" | "union" | "," => {
            for x in rhs.into_vec() {
                lhs.push(x, f)?
            }
            if op == "," { Ok(lhs) } else { ordered(lhs, f) }
        }
        "=" | "!=" | "<" | "<=" | ">" | ">=" => {
            let equality = matches!(op, "=" | "!=");
            if xpath1
                && equality
                && (matches!(&lhs[..], [Item::Bool(_)]) || matches!(&rhs[..], [Item::Bool(_)]))
            {
                return boolean((truth(&lhs)? == truth(&rhs)?) == (op == "="), f);
            }
            for a in lhs.iter() {
                for b in rhs.iter() {
                    let hit = if xpath1
                        && (!equality
                            || matches!(a, Item::Number(_))
                            || matches!(b, Item::Number(_)))
                    {
                        compare(op, &a.to_number(doc, f)?, &b.to_number(doc, f)?, doc, f)?
                    } else {
                        compare(op, a, b, doc, f)?
                    };
                    if hit {
                        return boolean(true, f);
                    }
                }
            }
            boolean(false, f)
        }
        _ if lhs.is_empty() || rhs.is_empty() => Ok(Seq::new()),
        "eq" | "ne" | "lt" | "le" | "gt" | "ge" => {
            boolean(compare(op, single(&lhs)?, single(&rhs)?, doc, f)?, f)
        }
        _ => {
            if xpath1 {
                first_node(&mut lhs, f)?;
                first_node(&mut rhs, f)?
            }
            let a = single(&lhs)?.num(doc, f)?;
            let b = single(&rhs)?.num(doc, f)?;
            number(
                match op {
                    "+" => a.add(b)?,
                    "-" => a.add(b.neg())?,
                    "*" => a.times(b)?,
                    "div" => a.div(b)?,
                    "idiv" => a.div(b)?.trunc(),
                    "mod" => a.add(a.div(b)?.trunc().times(b)?.neg())?,
                    _ => return Err(BAD),
                },
                f,
            )
        }
    }
}
fn step(doc: &Doc, i: usize, axis: &str, uri: &str, local: &str, f: &mut Fuel) -> Result<Seq> {
    let mut out = Seq::new();
    let n = &doc[i];
    let mut visit = |j: usize| -> Result<()> {
        f.step(1 + uri.len() + local.len())?;
        let node = &doc[j];
        if (uri == "*" || node.uri == uri) && (local == "*" || node.local() == local) {
            out.push(Item::Node(j), f)?
        }
        Ok(())
    };
    match axis {
        "child" => {
            for &j in n.children.iter() {
                visit(j)?
            }
        }
        "attribute" => {
            for &j in n.attrs.iter() {
                visit(j)?
            }
        }
        "self" => visit(i)?,
        "parent" => {
            if i != 0 {
                visit(n.parent)?
            }
        }
        "descendant" | "descendant-or-self" => {
            if axis == "descendant-or-self" {
                visit(i)?
            }
            for j in i + 1..n.end {
                if !doc[j].attribute {
                    visit(j)?
                }
            }
        }
        "ancestor" | "ancestor-or-self" => {
            if axis == "ancestor-or-self" {
                visit(i)?
            }
            let mut j = n.parent;
            while j != 0 {
                visit(j)?;
                j = doc[j].parent
            }
        }
        "following-sibling" | "preceding-sibling" => {
            let siblings = &doc[n.parent].children;
            if i != 0 && !n.attribute {
                if axis == "following-sibling" {
                    for &j in siblings.iter().filter(|&&j| j > i) {
                        visit(j)?
                    }
                } else {
                    for &j in siblings.iter().rev().filter(|&&j| j < i) {
                        visit(j)?
                    }
                }
            }
            f.step(siblings.len())?;
        }
        _ => return Err(BAD),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expressions() -> Result<()> {
        let mut f = Fuel::new(8_000_000, 8_000_000, 64);
        let doc=Doc::parse(br#"<r xmlns:p="urn:t"><g><p:v unit="EUR">0.1</p:v><p:v unit="EUR">0.2</p:v></g><g><p:v unit="GBP">0.3</p:v></g></r>"#,&mut f)?;
        let mut ns = Namespaces::default();
        ns.bindings.push(("n", "urn:t"), &mut f)?;
        for s in [
            "sum(//n:v) = 0.6 and sum(g[1]/n:v) = 0.3",
            "count(//n:v[1]) = 2 and count((//n:v)[1]) = 1",
            "count(//n:v[. >= 0.2]) = 2 and count(g/n:v[@unit='EUR']) = 2",
            "every $x in //n:v satisfies xs:decimal($x) gt 0",
            "some $x in //n:v satisfies ($x/@unit eq 'GBP' and $x = 0.3)",
            "sum(for $i in //n:v return $i * 10) eq 6",
            "count(g/* | //n:v) = 3 and count(g/n:*/..) = 2",
            "count(//n:v[position() = last()]) = 2 and local-name(/r) = 'r'",
            "if (not(false()) and true()) then 1 div 3 * 3 eq 1 else 1 div 0",
            "round(-1.5) eq -1 and round(1.005,2) = 1.01 and round-half-to-even(1.005,2) = 1 and round-half-to-even(-1.015,2) = -1.02",
            "abs(-3) = 3 and floor(-1.2) = -2 and ceiling(1.1)=2 and 7 idiv 2=3 and 7 mod 2=1",
            "min(//n:v) = 0.1 and max((3,5,2))=5 and xs:integer(3.7) = 3",
            "starts-with('abcd','ab') and ends-with('abc','bc') and contains('aac','ac')",
            "concat(substring-before('a-b','-'),substring-after('a-b','-'),substring('abcd',3,1)) = 'abc'",
            "translate('abc','ac','X') = 'Xb' and string-length('aä') = 2",
            r#"string(normalize-space('   a   b  ')) = 'a b' and 'don''t' = "don't""#,
            r"count(distinct-values(tokenize('A, B,C,A', ',\s*'))) = 3",
            r"matches('DE123456789','^(DE|FR)[0-9]{9}$') and not(matches('xDE123456789','^DE\d{9}$'))",
            "exists(//n:v) and empty(//missing) and boolean(g) and number('2.00') = 2",
            "namespace-uri(g[1]/n:v[1])='urn:t' and name(g[2]/n:v) = 'p:v'",
            "count(//n:v[current()/g])=3 and count(//n:v[../n:v/@unit='GBP'])=1",
            "xs:date('2024-02-29') lt xs:date('2024-03-01') and 1 ne 2 and 1 le 1 and 2 ge 2",
            "count(//n:v/ancestor::g)=2 and count(//n:v/preceding-sibling::n:v)=1",
        ] {
            let p = Program::compile(s, &ns, false, &mut f);
            assert!(p.is_ok(), "parse {s}");
            let value = p?.run(&doc, 1, &mut Vars::new(), &mut f);
            assert!(value.is_ok(), "run {s} {:?}", value.as_ref().err());
            assert!(truth(&value?)?, "{s}");
        }
        Ok(())
    }
}
