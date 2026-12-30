//! The names, sorts and literals that every part of a case shares.

use super::{Model, Predicate, Right, Sort, Symbol, Value, Var, deletion::check_sort};
use crate::{
    Buf, Error, R, V,
    arithmetic::{BigRational, Fraction},
    envelope::utf8,
    grammar::{charge, line, require, rounds, unique},
    json::{self, Items, closed, decimal, items},
};
use weavon_base::{
    Fuel,
    json::{JsonKind, JsonRef},
};

/// Each text of the graph and its policy once, in byte order.
#[derive(Debug)]
pub(super) struct Names {
    text: Buf,
    ends: V<usize>,
}

impl Names {
    pub(super) fn collect(roots: [JsonRef<'_>; 2], f: &mut Fuel) -> R<Self> {
        let mut open = V::new();
        open.extend_from_slice(&roots, f)?;
        let mut all = V::new();
        let mut size = 0;
        while let Some(node) = open.pop() {
            f.step(1)?;
            match node.kind() {
                JsonKind::String(s) => {
                    size += s.len() + 1;
                    all.push(s, f)?;
                }
                JsonKind::Array(_) => {
                    for x in items(node)? {
                        open.push(x, f)?;
                    }
                }
                JsonKind::Object(_) => {
                    for (_, x) in (0..).map_while(|i| node.field(i)) {
                        open.push(x, f)?;
                    }
                }
                _ => {}
            }
        }
        charge(size, rounds(all.len()), f)?;
        all.sort_unstable();
        let mut names = Self {
            text: Buf::new(),
            ends: V::new(),
        };
        for same in all.chunk_by(|a, b| a == b) {
            names.text.extend_from_slice(same[0].as_bytes(), f)?;
            names.ends.push(names.text.len(), f)?;
        }
        Ok(names)
    }
    pub(super) fn get(&self, x: Symbol) -> R<&str> {
        let end = *self.ends.get(x.at()).ok_or(Error::Unbound)?;
        let start = x.at().checked_sub(1).map_or(0, |at| self.ends[at]);
        utf8(&self.text[start..end])
    }
    pub(super) fn find(&self, s: &str, f: &mut Fuel) -> R<Symbol> {
        f.step(rounds(self.ends.len()) * (s.len() + 1))?;
        let at = |i: usize| {
            let start = i.checked_sub(1).map_or(0, |i| self.ends[i]);
            &self.text[start..self.ends[i]]
        };
        let (mut low, mut high) = (0, self.ends.len());
        while low < high {
            let middle = low + (high - low) / 2;
            if at(middle) < s.as_bytes() {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        if low < self.ends.len() && at(low) == s.as_bytes() {
            Symbol::of(low)
        } else {
            Err(Error::Unbound)
        }
    }
    /// The position of a text in a sorted list of symbols.
    pub(super) fn index(&self, list: &[Symbol], s: &str, f: &mut Fuel) -> R<usize> {
        let symbol = self.find(s, f)?;
        f.step(rounds(list.len()))?;
        list.binary_search(&symbol).map_err(|_| Error::Unbound)
    }
}

/// One list of the graph in the order of its unique identifiers.
pub(super) struct Listing<'a> {
    pub(super) ids: V<Symbol>,
    pub(super) nodes: V<JsonRef<'a>>,
}

impl<'a> Listing<'a> {
    pub(super) fn read(
        list: Items<'a>,
        key: &str,
        form: impl Fn(&str) -> bool,
        names: &Names,
        f: &mut Fuel,
    ) -> R<Self> {
        let mut pairs = V::new();
        for node in list {
            let id = json::text(node.get(key).ok_or(Error::Syntax)?)?;
            require(form(id))?;
            pairs.push((names.find(id, f)?, node), f)?;
        }
        charge(pairs.len(), rounds(pairs.len()), f)?;
        pairs.sort_unstable_by_key(|x| x.0);
        require(pairs.is_sorted_by(|a, b| a.0 < b.0))?;
        let mut all = Self {
            ids: V::new(),
            nodes: V::new(),
        };
        for &(id, node) in pairs.iter() {
            all.ids.push(id, f)?;
            all.nodes.push(node, f)?;
        }
        Ok(all)
    }
}

/// The variables of a case. A variable index is its position in name order.
#[derive(Debug)]
pub(super) struct Typed {
    pub(super) names: Names,
    pub(super) vars: V<Symbol>,
    pub(super) sorts: V<Sort>,
}

impl Typed {
    pub(super) fn var(&self, name: &str, f: &mut Fuel) -> R<Var> {
        Var::of(self.names.index(&self.vars, name, f)?)
    }
    pub(super) fn sort(&self, var: Var) -> R<&Sort> {
        self.sorts.get(var.at()).ok_or(Error::Unbound)
    }

    pub(super) fn declare(&mut self, list: Items<'_>, f: &mut Fuel) -> R<()> {
        let all = Listing::read(list, "name", crate::grammar::variable, &self.names, f)?;
        for &node in all.nodes.iter() {
            let kind = node.get("var_type").ok_or(Error::Syntax)?;
            let sort = match json::text(kind)? {
                "Enum" => {
                    let required = ["name", "var_type", "enum_values"];
                    let o = closed(node, &required, &["enum_domain_id"], f)?;
                    let mut values = V::new();
                    for x in o.items("enum_values")? {
                        let x = json::text(x)?;
                        require(line(x))?;
                        values.push(self.names.find(x, f)?, f)?;
                    }
                    require(values.len() >= 2)?;
                    let domain = o.find("enum_domain_id").map(json::text).transpose()?;
                    require(domain.is_none_or(crate::grammar::item_id))?;
                    Sort::Enum {
                        domain: match domain {
                            Some(x) => Some(self.names.find(x, f)?),
                            None => None,
                        },
                        values: unique(values.iter().copied(), f)?,
                    }
                }
                other => {
                    let o = closed(node, &["name", "var_type"], &["unit"], f)?;
                    let unit = o.find("unit").map(json::text).transpose()?;
                    require(unit.is_none_or(line))?;
                    match other {
                        "Bool" => Sort::Bool,
                        "Real" => Sort::Real,
                        "Int" => Sort::Int,
                        "TimeDay" => Sort::TimeDay,
                        _ => return Err(Error::Syntax),
                    }
                }
            };
            self.sorts.push(sort, f)?;
        }
        self.vars = all.ids;
        Ok(())
    }

    fn literal(&self, sort: &Sort, raw: &str, f: &mut Fuel) -> R<Value> {
        let x = match (sort, raw) {
            (Sort::Bool, "true") => Value::Bool(true),
            (Sort::Bool, "false") => Value::Bool(false),
            (Sort::Bool, _) => return Err(Error::Type),
            (Sort::Enum { .. }, _) => Value::Enum(self.names.find(raw, f)?),
            (Sort::Real, _) if raw.contains('/') => {
                let (num, den) = raw.split_once('/').ok_or(Error::Syntax)?;
                let (num, den) = (decimal(num, f)?, decimal(den, f)?);
                if den < 2 {
                    return Err(Error::Range);
                }
                Value::Number(Fraction { num, den })
            }
            _ => Value::Number(Fraction::integer(decimal(raw, f)?)),
        };
        check_sort(sort, x, f)?;
        Ok(x)
    }

    /// Require two comparable sides. A variable cannot be compared with itself.
    pub(super) fn check_predicate(&self, p: Predicate, f: &mut Fuel) -> R<()> {
        let sort = self.sort(p.lhs)?;
        match p.rhs {
            Right::Literal(x) => check_sort(sort, x, f),
            Right::Var(var) => {
                let other = self.sort(var)?;
                if let Sort::Enum { values, .. } = sort {
                    f.step(values.len())?;
                }
                if p.lhs != var && sort == other {
                    Ok(())
                } else {
                    Err(Error::Type)
                }
            }
        }
    }

    /// Read `lhs`, `negated` and one right side. `extra` names each other key.
    pub(super) fn predicate(
        &self,
        node: JsonRef<'_>,
        extra: Option<&str>,
        f: &mut Fuel,
    ) -> R<Predicate> {
        let by_var = node.get("rhs_var").is_some();
        let rhs = if by_var { "rhs_var" } else { "rhs_literal" };
        let required = ["lhs", "negated", rhs, extra.unwrap_or_default()];
        let len = required.len() - usize::from(extra.is_none());
        let o = closed(node, &required[..len], &[], f)?;
        let lhs = self.var(o.text("lhs")?, f)?;
        let p = Predicate {
            lhs,
            rhs: if by_var {
                Right::Var(self.var(o.text(rhs)?, f)?)
            } else {
                Right::Literal(self.literal(self.sort(lhs)?, o.text(rhs)?, f)?)
            },
            negated: o.flag("negated")?,
        };
        self.check_predicate(p, f)?;
        Ok(p)
    }
    pub(super) fn predicates(&self, node: JsonRef<'_>, f: &mut Fuel) -> R<V<Predicate>> {
        let mut all = V::new();
        for x in items(node)? {
            all.push(self.predicate(x, None, f)?, f)?;
        }
        unique(all.iter().copied(), f)?;
        Ok(all)
    }

    /// Read one value of the declared sort for each named variable.
    pub(super) fn model(&self, node: JsonRef<'_>, f: &mut Fuel) -> R<Model> {
        let mut values = V::new();
        for x in items(node)? {
            let name = json::text(x.get("var").ok_or(Error::Syntax)?)?;
            let var = self.var(name, f)?;
            let sort = self.sort(var)?;
            let key = match sort {
                Sort::Bool => "bool_val",
                Sort::Enum { .. } => "enum_val",
                _ => "rational",
            };
            let raw = closed(x, &["var", key], &[], f)?.at(key)?;
            let value = match sort {
                Sort::Bool => Value::Bool(json::flag(raw)?),
                Sort::Enum { .. } => Value::Enum(self.names.find(json::text(raw)?, f)?),
                _ => Value::Number(json::fraction(raw, f)?),
            };
            check_sort(sort, value, f)?;
            values.push((var, value), f)?;
        }
        let values = unique(values.iter().copied(), f)?;
        require(values.is_sorted_by(|a, b| a.0 < b.0))?;
        Ok(Model { values })
    }

    /// Read a canonical fraction and prove that it is reduced.
    pub(super) fn number(&self, node: JsonRef<'_>, f: &mut Fuel) -> R<Fraction> {
        let x = json::fraction(node, f)?;
        BigRational::from_wire(x, f)?;
        Ok(x)
    }
}
