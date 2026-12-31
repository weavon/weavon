use crate::*;
use proof::{Fraction, Op};
use weavon_resolve::CivilDate;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Literal {
    Number(Fraction),
    Bool(bool),
    Enum(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operand {
    Variable(String),
    Literal(Literal),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guard {
    pub lhs: String,
    pub negated: bool,
    pub rhs: Operand,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Atom {
    Linear {
        terms: BTreeMap<String, Fraction>,
        rhs: Fraction,
        strict: bool,
    },
    Equality(Guard),
    Duty {
        op: Op,
        actor: String,
        action: String,
        first: u32,
        last: u32,
        dated: bool,
    },
}

pub(crate) type Vars = BTreeMap<String, Type>;
type Parsed<T> = std::result::Result<T, Diagnostic>;
use Diagnostic::InvalidExpression as Bad;

pub(crate) struct Names<'a> {
    pub vars: &'a Vars,
    pub terms: &'a [String],
}

impl Names<'_> {
    fn read<'a>(&'a self, operand: &'a str) -> Parsed<&'a str> {
        let slot = operand
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'));
        match slot {
            Some(slot) => slot
                .parse()
                .ok()
                .and_then(|i: usize| self.terms.get(i))
                .map(String::as_str)
                .ok_or(Bad),
            None if operand.contains(['{', '}']) => Err(Bad),
            None => Ok(operand),
        }
    }

    fn declared(&self, name: &str) -> Parsed<&Type> {
        if !variable(name) {
            return Err(Bad);
        }
        self.vars
            .get(name)
            .ok_or_else(|| Diagnostic::UnknownVariable(name.into()))
    }
}

pub(crate) fn variable(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && !name.as_bytes()[0].is_ascii_digit()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub(crate) fn validate(vars: &Vars, f: &mut Fuel) -> Result<()> {
    for (name, ty) in vars {
        charge(f, sum(name.len(), 1)?, 32, 4)?;
        if !variable(name) || name.starts_with("_occ_") {
            return Err(Error::InvalidDeclaration);
        }
        if let Type::Enum { domain, values } = ty {
            if values.len() < 2 || domain.as_ref().is_some_and(|id| !slug(id, 128)) {
                return Err(Error::InvalidDeclaration);
            }
            for value in values {
                charge(f, value.len(), 32, 4)?;
                if !line(value) {
                    return Err(Error::InvalidDeclaration);
                }
            }
        }
    }
    Ok(())
}

fn integer(s: &str) -> Option<i128> {
    let n = s.parse::<i128>().ok()?;
    (n.to_string() == s).then_some(n)
}

pub(crate) fn fraction(s: &str) -> Option<Fraction> {
    if let Some((n, d)) = s.split_once('/') {
        let (num, den) = (integer(n)?, integer(d)?);
        if den < 2 {
            return None;
        }
        let (mut a, mut b) = (num.unsigned_abs(), den as u128);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        return (a == 1).then_some(Fraction { num, den });
    }
    integer(s).map(Fraction::integer)
}

pub(crate) fn ordinal(s: &str) -> Option<u32> {
    let date = s.parse::<CivilDate>().ok()?;
    let year = u32::from(date.year()) - 1;
    let month = s[5..7].parse::<u32>().ok()?;
    let day = s[8..].parse::<u32>().ok()?;
    let before = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][month as usize - 1];
    let leap = month > 2 && CivilDate::new(date.year(), 2, 29).is_some();
    Some(365 * year + year / 4 - year / 100 + year / 400 + before + u32::from(leap) + day)
}

pub(crate) fn iso_day(n: u32) -> String {
    let z = n + 305;
    let era = z / 146097;
    let d = z % 146097;
    let y = (d - d / 1460 + d / 36524 - d / 146096) / 365;
    let doy = d - (365 * y + y / 4 - y / 100);
    let m = (5 * doy + 2) / 153;
    let day = doy - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = era * 400 + y + u32::from(month < 3);
    format!("{year:04}-{month:02}-{day:02}")
}

pub(crate) fn literal(t: &Type, raw: &str) -> Option<Literal> {
    match t {
        Type::Bool => match raw {
            "true" => Some(Literal::Bool(true)),
            "false" => Some(Literal::Bool(false)),
            _ => None,
        },
        Type::Enum { values, .. } => values.get(raw).cloned().map(Literal::Enum),
        Type::Int | Type::TimeDay => integer(raw)
            .or_else(|| {
                if *t == Type::TimeDay {
                    ordinal(raw).map(i128::from)
                } else {
                    None
                }
            })
            .map(|n| Literal::Number(Fraction::integer(n))),
        Type::Real => fraction(raw).map(Literal::Number),
    }
}

fn split(s: &str) -> Option<(&str, &str, &str)> {
    let at = s.find(['=', '<', '>', '!'])?;
    let rest = &s[at..];
    let n = if rest.as_bytes().get(1) == Some(&b'=') {
        2
    } else {
        1
    };
    Some((s[..at].trim(), &rest[..n], rest[n..].trim()))
}

pub(crate) fn guard(s: &str, names: &Names<'_>) -> Parsed<Guard> {
    let (lhs, op, rhs) = split(s).unwrap_or((s.trim(), "=", "true"));
    if !matches!(op, "=" | "!=") {
        return Err(Bad);
    }
    let (lhs, rhs) = (names.read(lhs)?, names.read(rhs)?);
    let ty = names.declared(lhs)?;
    let rhs = if let Some(value) = literal(ty, rhs) {
        if names.vars.contains_key(rhs) {
            return Err(Diagnostic::AmbiguousName(rhs.into()));
        }
        Operand::Literal(value)
    } else if lhs != rhs && names.declared(rhs)? == ty {
        Operand::Variable(rhs.into())
    } else {
        return Err(Bad);
    };
    Ok(Guard {
        lhs: lhs.into(),
        negated: op == "!=",
        rhs,
    })
}

fn duty(op: Op, body: &str, names: &Names<'_>) -> Parsed<Atom> {
    let (actor, rest) = body.split_once(',').ok_or(Bad)?;
    let (action, window) = rest.split_once(',').ok_or(Bad)?;
    let (actor, action) = (names.read(actor.trim())?, names.read(action.trim())?);
    if !line(actor) || actor.contains(['(', ')', '[', ']']) || !variable(action) {
        return Err(Bad);
    }
    let (lo, hi) = window
        .trim()
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .and_then(|s| s.split_once(','))
        .ok_or(Bad)?;
    let (lo, hi) = (names.read(lo.trim())?, names.read(hi.trim())?);
    let number = |s: &str| {
        u32::try_from(integer(s)?)
            .ok()
            .filter(|n| (1..=3652059).contains(n))
    };
    let dates = ordinal(lo).zip(ordinal(hi));
    let (first, last) = dates.or_else(|| number(lo).zip(number(hi))).ok_or(Bad)?;
    if last < first {
        return Err(Bad);
    }
    Ok(Atom::Duty {
        op,
        actor: actor.into(),
        action: action.into(),
        first,
        last,
        dated: dates.is_some(),
    })
}

fn linear(lhs: &str, op: &str, rhs: &str, names: &Names<'_>) -> Parsed<Atom> {
    let flip = matches!(op, ">" | ">=");
    let mut terms = BTreeMap::new();
    let mut tail = lhs;
    let mut temporal = false;
    while !tail.is_empty() {
        let negative = tail.starts_with('-');
        if negative || tail.starts_with('+') {
            if terms.is_empty() && !negative {
                return Err(Bad);
            }
            tail = tail[1..].trim_start();
        }
        let end = tail.find(['+', '-']).unwrap_or(tail.len());
        let term = tail[..end].trim_end();
        tail = &tail[end..];
        let (coeff, name) = if let Some((coeff, name)) = term
            .split_once('*')
            .or_else(|| term.rsplit_once(char::is_whitespace))
        {
            (Some(coeff.trim()), name.trim())
        } else if term.contains('{') {
            (None, term)
        } else {
            let at = term
                .find(|c: char| c.is_ascii_alphabetic() || c == '_')
                .ok_or(Bad)?;
            ((at > 0).then_some(&term[..at]), &term[at..])
        };
        let name = names.read(name)?;
        let ty = names.declared(name)?;
        if !matches!(ty, Type::Int | Type::Real | Type::TimeDay) {
            return Err(Bad);
        }
        temporal |= *ty == Type::TimeDay;
        let mut coeff = match coeff {
            Some(text) => fraction(names.read(text)?).ok_or(Bad)?,
            None => Fraction::integer(1),
        };
        if negative != flip {
            coeff.num = coeff.num.checked_neg().ok_or(Bad)?;
        }
        if coeff.num == 0 || terms.insert(name.to_owned(), coeff).is_some() {
            return Err(Bad);
        }
    }
    if terms.is_empty() {
        return Err(Bad);
    }
    let rhs = names.read(rhs)?;
    let mut bound = if let Some(value) = fraction(rhs) {
        value
    } else if temporal && let Some(day) = ordinal(rhs) {
        Fraction::integer(day.into())
    } else {
        let ty = names.declared(rhs)?;
        if !matches!(ty, Type::Int | Type::Real | Type::TimeDay)
            || terms
                .insert(rhs.to_owned(), Fraction::integer(if flip { 1 } else { -1 }))
                .is_some()
        {
            return Err(Bad);
        }
        Fraction::ZERO
    };
    if flip {
        bound.num = bound.num.checked_neg().ok_or(Bad)?;
    }
    Ok(Atom::Linear {
        terms,
        rhs: bound,
        strict: matches!(op, "<" | ">"),
    })
}

fn atom(text: &str, names: &Names<'_>) -> Parsed<Atom> {
    if let Some((name, body)) = text.split_once('(') {
        let op = match name.trim() {
            "O" => Op::O,
            "P" => Op::P,
            "F" => Op::F,
            _ => return Err(Bad),
        };
        return duty(op, body.strip_suffix(')').ok_or(Bad)?, names);
    }
    let (lhs, op, rhs) = split(text).ok_or(Bad)?;
    match op {
        "=" | "!=" => guard(text, names).map(Atom::Equality),
        "<" | "<=" | ">" | ">=" => linear(lhs, op, rhs, names),
        _ => Err(Bad),
    }
}

fn source_text(text: &str, references: &[TermReference]) -> String {
    let mut parts = text.split('{');
    let mut source = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let read = part.split_once('}').and_then(|(slot, rest)| {
            let reference = references.get(slot.parse::<usize>().ok()?)?;
            Some((reference.text.as_str(), rest))
        });
        let (term, rest) = read.unwrap_or(("", part));
        source.push_str(&format!("{{{term}}}{rest}"));
    }
    source
}

pub(crate) fn clause(c: &mut Clause, text: &str, names: &Names<'_>, f: &mut Fuel) -> Result<()> {
    charge(f, sum(text.len(), 1)?, 128, 32)?;
    let mut body = text.trim();
    if let Some(rest) = body.strip_prefix("if ") {
        let Some((conditions, then)) = rest.split_once(" then ") else {
            c.diagnostics.push(Bad);
            c.status = Status::Outside(Reason::AmbiguousSyntax);
            return Ok(());
        };
        for condition in conditions.split(" and ") {
            match guard(condition.trim(), names) {
                Ok(g) => c.guards.push(g),
                Err(e) => {
                    c.diagnostics.push(e);
                    c.status = Status::Outside(Reason::AmbiguousSyntax);
                    return Ok(());
                }
            }
        }
        body = then.trim();
    }
    let mut reason = None;
    let mut unread = Vec::new();
    for part in body
        .split(';')
        .filter(|part| !part.trim().is_empty())
        .flat_map(|part| part.split(" and "))
    {
        let part = part.trim();
        match atom(part, names) {
            Ok(mut a) => {
                if let Atom::Duty { actor, .. } = &mut a {
                    *actor = unicode::nfc(actor, f)?;
                }
                c.atoms.push(a);
            }
            Err(e) => {
                let why = if split(part).is_some()
                    || ["O(", "P(", "F("].iter().any(|p| part.starts_with(p))
                {
                    c.diagnostics.push(e);
                    Reason::AmbiguousSyntax
                } else if part.contains("reasonable") {
                    Reason::OpenTextured
                } else if part.contains("discretion") {
                    Reason::Discretionary
                } else {
                    Reason::UnsupportedLogic
                };
                reason.get_or_insert(why);
                unread.push(part);
            }
        }
    }
    c.status = match (reason, c.atoms.is_empty()) {
        (None, false) => Status::Formalized,
        (None, true) => Status::Outside(Reason::UnsupportedLogic),
        (Some(r), true) => Status::Outside(r),
        (Some(r), false) => {
            c.unread = Some(source_text(&unread.join("; "), &c.references));
            Status::Partial(r)
        }
    };
    Ok(())
}
