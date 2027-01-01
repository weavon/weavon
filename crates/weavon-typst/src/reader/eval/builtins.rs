use std::ops::Range;
use std::rc::Rc;

use weavon_ast::{SortCold as _, SortColdFn as _};

use super::super::Result;
use super::values::calc;
use super::{Dictionary, EvalResult, Evaluator, Scope, Selector, Value};

impl<'a> Evaluator<'a, '_> {
    pub(super) fn binary(
        &mut self,
        op: &str,
        a: Value<'a>,
        b: Value<'a>,
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        let order = match (&a, &b) {
            (Value::Text(a), Value::Text(b)) => Some(a.cmp(b)),
            _ => (a.number().zip(b.number())).and_then(|(a, b)| a.partial_cmp(&b)),
        };
        if weavon_ast::is_name!(op, "<" | ">" | "<=" | ">=")
            && let Some(order) = order
        {
            return Ok(Value::Bool(match op {
                "<" => order.is_lt(),
                ">" => order.is_gt(),
                "<=" => order.is_le(),
                _ => order.is_ge(),
            }));
        }
        if weavon_ast::is_name!(op, "==" | "!=") {
            return Ok(Value::Bool(self.same(&a, &b, false, pos)? == (op == "==")));
        }
        if op != "join"
            && let (Some((a, lhs, left_float)), Some((b, rhs, right_float))) =
                (a.numeric(), b.numeric())
        {
            let unit = if lhs.is_empty() { rhs } else { lhs };
            let float = unit.is_empty() && (left_float || right_float);
            let number = |n| {
                if float {
                    Value::Float(n)
                } else {
                    Value::Number(n, unit)
                }
            };
            return Ok(match op {
                "+" => number(a + b),
                "-" => number(a - b),
                "*" => number(a * b),
                "/" if !float && unit.is_empty() && b == 0. => {
                    return self.stop(
                        pos,
                        &weavon_ast::join_text!("Can't / VInteger ", a, " and VInteger ", b),
                    );
                }
                "/" if unit.is_empty() && (a / b).fract() != 0. => Value::Float(a / b),
                "/" => number(a / b),
                _ => Value::None,
            });
        }
        Ok(match (op, a, b) {
            ("and" | "or", _, b) => b,
            ("+" | "join", Value::Array(a), Value::Array(b)) => {
                let mut items = match Rc::try_unwrap(a) {
                    Ok(items) => items,
                    Err(items) => {
                        self.spend(items.len().saturating_mul(32), pos)?;
                        self.copy(items.len() / 16, pos)?;
                        items.as_ref().clone()
                    }
                };
                self.spend(b.len().saturating_mul(32), pos)?;
                items.data.extend(b.iter().cloned());
                items.depth = items.depth.max(b.depth);
                Value::Array(Rc::new(items))
            }
            ("+" | "join", Value::Text(a), Value::Text(b)) => {
                self.spend(a.len().saturating_add(b.len()), pos)?;
                Value::Text(weavon_data::concat2(&a, &b).into())
            }
            ("+", Value::Builtin(a), Value::Builtin(b)) => {
                Value::Builtin(weavon_data::concat3(&a, " + ", &b))
            }
            ("+" | "join", Value::Dict(a), Value::Dict(b)) => {
                self.spend((a.len() + b.len()).saturating_mul(64), pos)?;
                self.copy(a.len() / 8, pos)?;
                self.work(b.len() / 8, pos)?;
                let mut items = a.data.clone();
                for key in &b.order {
                    items.insert(key, b.get(key).cloned().unwrap_or(Value::None));
                }
                Value::dict(items.items, items.order)
            }
            ("+" | "join", a, b) => {
                let mut items = self.content(a, depth, pos)?;
                items.follow(self.content(b, depth, pos)?, true);
                self.new_content(items, pos)?
            }
            ("*", Value::Text(text), Value::Number(n, ""))
            | ("*", Value::Number(n, ""), Value::Text(text)) => {
                let n = n.max(0.) as usize;
                let bytes = text.len().saturating_mul(n).max(n);
                self.work(bytes / 256, pos)?;
                self.spend(bytes, pos)?;
                Value::Text(text.repeat(n).into())
            }
            ("*", Value::Array(items), Value::Number(n, "")) => {
                let n = n.max(0.) as usize;
                let count = items.len().max(1).saturating_mul(n);
                self.work(count / 16, pos)?;
                self.spend(count.saturating_mul(32), pos)?;
                let mut repeated = Vec::with_capacity(items.len() * n);
                for _ in 0..n {
                    repeated.extend_from_slice(&items);
                }
                Value::array(repeated)
            }
            (op, a, b @ (Value::Array(_) | Value::Text(_)))
                if op == "in" || op.starts_with("not") =>
            {
                let found = self.method(b, "contains", vec![a], Scope::new(), depth, pos)?;
                Value::Bool(found.truth() == (op == "in"))
            }
            (op, a, Value::Dict(dict)) if op == "in" || op.starts_with("not") => {
                Value::Bool(dict.contains_key(self.text(&a, pos)?.as_str()) == (op == "in"))
            }
            _ => Value::None,
        })
    }

    /// Tells whether two values are equal. A type is equal to its name. With
    /// `exact`, an integer is not equal to a float or a ratio. Without
    /// `exact`, a label is not equal to itself, as in Pandoc.
    fn same(&mut self, a: &Value<'a>, b: &Value<'a>, exact: bool, pos: usize) -> Result<bool> {
        self.work(1 + a.weight() / 64, pos)?;
        if let (Some(a), Some(b)) = (a.numeric(), b.numeric()) {
            let ratio = |(number, unit, _)| match unit {
                "%" => (number / 100., ""),
                unit => (number, unit),
            };
            return Ok(if exact { a == b } else { ratio(a) == ratio(b) });
        }
        Ok(match (a, b) {
            (Value::None, Value::None) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Text(a), Value::Text(b)) => a == b,
            (Value::Label(a), Value::Label(b)) => exact && a == b,
            (Value::Builtin(a), Value::Builtin(b)) => a == b,
            (Value::Text(text), Value::Builtin(name))
            | (Value::Builtin(name), Value::Text(text)) => weavon_ast::match_name! { &**name,
                "str" => **text == *"string",
                "bool" => **text == *"boolean",
                "int" | "float" | "array" | "dictionary" | "content" | "length" | "label" => {
                    **text == **name
                },
                _ => false,
            },
            (Value::Content(a), Value::Content(b)) => a.as_slice() == b.as_slice(),
            (Value::Array(a), Value::Array(b)) => self.all_same(a, b, exact, pos)?,
            (Value::Dict(a), Value::Dict(b)) => self.fields_same(a, b, exact, pos)?,
            (Value::Element(a), Value::Element(b)) => {
                a.name == b.name
                    && self.all_same(&a.pos, &b.pos, exact, pos)?
                    && self.fields_same(&a.named, &b.named, exact, pos)?
            }
            _ => false,
        })
    }

    fn all_same(
        &mut self,
        a: &[Value<'a>],
        b: &[Value<'a>],
        exact: bool,
        pos: usize,
    ) -> Result<bool> {
        for (a, b) in a.iter().zip(b) {
            if !self.same(a, b, exact, pos)? {
                return Ok(false);
            }
        }
        Ok(a.len() == b.len())
    }

    fn fields_same(
        &mut self,
        a: &Scope<'a>,
        b: &Scope<'a>,
        exact: bool,
        pos: usize,
    ) -> Result<bool> {
        self.work(a.len().saturating_mul(b.len()) / 16, pos)?;
        for (key, value) in a {
            match b.get(key) {
                Some(other) if self.same(value, other, exact, pos)? => {}
                _ => return Ok(false),
            }
        }
        Ok(a.len() == b.len())
    }

    pub(super) fn unknown<T>(&self, kind: &str, name: &str, pos: usize) -> EvalResult<'a, T> {
        self.stop(pos, &weavon_data::wrap_debug_str(kind, name, " not found"))
    }

    pub(super) fn method(
        &mut self,
        value: Value<'a>,
        key: &str,
        args: Vec<Value<'a>>,
        named: Scope<'a>,
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        match value {
            Value::Array(items) => self.array_method(&items, key, &args, named, depth, pos),
            Value::Text(text) => self.text_method(&text, key, &args, &named, pos),
            Value::Dict(items) => self.dictionary_method(&items, key, &args, named, pos),
            Value::Content(content) if key == "has" => {
                self.work(content.as_slice().len() / 16, pos)?;
                let field = self.text(args.first().unwrap_or(&Value::None), pos)?;
                match content.has(&field) {
                    Some(has) => Ok(Value::Bool(has)),
                    None => self.unknown("Method ", key, pos),
                }
            }
            Value::Element(element) if element.named.contains_key(key) => {
                let function = element.named.get(key).cloned().unwrap_or(Value::None);
                self.call(function, args, named, depth, pos)
            }
            _ => self.unknown("Method ", key, pos),
        }
    }

    fn dictionary_method(
        &mut self,
        items: &Dictionary<'a>,
        key: &str,
        args: &[Value<'a>],
        mut named: Scope<'a>,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        if key == "len" {
            return Ok(Value::Number(items.len() as f64, ""));
        }
        if key == "at" {
            let name = self.text(args.first().unwrap_or(&Value::None), pos)?;
            return Ok((items.get(name.as_str()).cloned())
                .or_else(|| named.remove("default"))
                .unwrap_or(Value::None));
        }
        if !weavon_ast::is_name!(key, "keys" | "values" | "pairs") {
            return self.unknown("Method ", key, pos);
        }
        self.spend(items.len().saturating_mul(64), pos)?;
        self.work(items.len().saturating_mul(items.len()) / 16, pos)?;
        let entries = items.order.iter().map(|name| {
            let value = items.get(name).cloned().unwrap_or(Value::None);
            match key {
                "keys" => Value::Text(name.clone()),
                "values" => value,
                _ => Value::array(vec![Value::Text(name.clone()), value]),
            }
        });
        Ok(Value::array(entries.collect()))
    }

    fn text_method(
        &mut self,
        text: &str,
        key: &str,
        args: &[Value<'a>],
        named: &Scope<'a>,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        self.work(text.len() / 256, pos)?;
        if weavon_ast::is_name!(key, "at" | "first" | "last") {
            let index = position(key, args);
            let mut chars = text.chars();
            let found = if index < 0 {
                chars.nth_back(index.unsigned_abs() - 1)
            } else {
                chars.nth(index.unsigned_abs())
            };
            if found.is_none() && key != "at" {
                return self.stop(pos, "empty string");
            }
            return Ok(Value::Text(
                found.map(String::from).unwrap_or_default().into(),
            ));
        }
        if !weavon_ast::is_name!(key, "len" | "contains" | "starts-with" | "ends-with") {
            self.spend(text.len(), pos)?;
        }
        let part = self.text(args.first().unwrap_or(&Value::None), pos)?;
        Ok(weavon_ast::match_name! { key,
            "rev" => Value::Text(text.chars().rev().collect::<String>().into()),
            "slice" => {
                let range = range(args, named, text.chars().count());
                let part = text.chars().skip(range.start).take(range.len());
                Value::Text(part.collect::<String>().into())
            },
            "clusters" | "codepoints" => {
                self.spend(text.len().saturating_mul(32), pos)?;
                let mut parts = Vec::new();
                for c in text.chars() {
                    parts.push(Value::Text(c.to_string().into()));
                }
                Value::array(parts)
            },
            "len" => Value::Number(text.chars().count() as f64, ""),
            "contains" => Value::Bool(text.contains(&part)),
            "starts-with" => Value::Bool(text.starts_with(&part)),
            "ends-with" => Value::Bool(text.ends_with(&part)),
            "replace" => {
                let to = self.text(args.get(1).unwrap_or(&Value::None), pos)?;
                let count = text.matches(&part).count();
                self.spend(count.saturating_mul(to.len()), pos)?;
                Value::Text(text.replace(&part, &to).into())
            },
            "display" => Value::Text(text.into()),
            "trim" => Value::Text(text.trim().into()),
            "split" => {
                let mut parts = Vec::new();
                let mut rest = text;
                while let Some((found, after)) = if part.is_empty() {
                    rest = rest.trim_start();
                    rest.split_once(char::is_whitespace)
                } else {
                    rest.split_once(&part)
                } {
                    self.spend(32, pos)?;
                    parts.push(Value::Text(found.into()));
                    rest = after;
                }
                if !part.is_empty() || !rest.is_empty() {
                    self.spend(32, pos)?;
                    parts.push(Value::Text(rest.into()));
                }
                Value::array(parts)
            },
            _ => return self.unknown("Method ", key, pos),
        })
    }

    fn array_method(
        &mut self,
        items: &[Value<'a>],
        key: &str,
        args: &[Value<'a>],
        mut named: Scope<'a>,
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        if !weavon_ast::is_name!(key, "len" | "at" | "first" | "last") {
            self.work(items.len() / 16, pos)?;
        }
        let first = args.first().unwrap_or(&Value::None);
        let mut result = Vec::new();
        weavon_ast::match_name! { key,
            "len" => return Ok(Value::Number(items.len() as f64, "")),
            "at" | "first" | "last" => {
                let index = position(key, args);
                let index = if index < 0 {
                    items.len().checked_sub(index.unsigned_abs())
                } else {
                    Some(index.unsigned_abs())
                };
                let found = (index.and_then(|i| items.get(i)).cloned())
                    .or_else(|| named.remove("default"));
                if found.is_none() && key != "at" {
                    return self.stop(pos, "empty array");
                }
                return Ok(found.unwrap_or(Value::None));
            },
            "map" | "filter" | "find" | "position" | "any" | "all" => {
                for (index, item) in items.iter().enumerate() {
                    let mapped =
                        self.call(first.clone(), vec![item.clone()], Scope::new(), depth, pos)?;
                    if key == "map" {
                        result.push(mapped);
                    } else if mapped.truth() != (key == "all") {
                        match key {
                            "filter" => result.push(item.clone()),
                            "find" => return Ok(item.clone()),
                            "position" => return Ok(Value::Number(index as f64, "")),
                            _ => return Ok(Value::Bool(key == "any")),
                        }
                    }
                }
                match key {
                    "map" | "filter" => {}
                    "any" | "all" => return Ok(Value::Bool(key == "all")),
                    _ => return Ok(Value::None),
                }
            },
            "pos" => result.extend_from_slice(items),
            "rev" => result.extend(items.iter().rev().cloned()),
            "slice" => {
                let range = range(args, &named, items.len());
                result.extend_from_slice(items.get(range).unwrap_or_default());
            },
            "contains" => {
                for item in items {
                    if self.same(item, first, true, pos)? {
                        return Ok(Value::Bool(true));
                    }
                }
                return Ok(Value::Bool(false));
            },
            "enumerate" => result.extend(items.iter().enumerate().map(|(index, item)| {
                Value::array(vec![Value::Number(index as f64, ""), item.clone()])
            })),
            "zip" => if let Value::Array(other) = first {
                result.extend(
                    (items.iter().zip(other.iter()))
                        .map(|(a, b)| Value::array(vec![a.clone(), b.clone()])),
                );
            },
            "flatten" => for item in items {
                if let Value::Array(items) = item {
                    self.spend(items.len().saturating_mul(32), pos)?;
                    result.extend_from_slice(items);
                } else {
                    result.push(item.clone());
                }
            },
            "sorted" => {
                let mut keys = Vec::new();
                for item in items {
                    keys.push((item.number(), self.text(item, pos)?, item));
                }
                keys.sort_cold_fn(|a, b| match (a.0, b.0) {
                    (Some(a), Some(b)) => a.total_cmp(&b),
                    (None, None) => a.1.cmp(&b.1),
                    (a, b) => b.is_some().cmp(&a.is_some()),
                });
                result.extend(keys.into_iter().map(|(_, _, item)| item.clone()));
            },
            "sum" | "product" | "fold" | "join" => {
                let (total, rest) = match (key, items.split_first()) {
                    ("fold", _) => (first.clone(), items),
                    (_, Some((total, rest))) => (total.clone(), rest),
                    _ => (named.remove("default").unwrap_or(Value::None), items),
                };
                let mut total = total;
                for (index, item) in rest.iter().enumerate() {
                    self.step(pos, depth)?;
                    let item = item.clone();
                    if key == "fold" {
                        let function = args.get(1).cloned().unwrap_or(Value::None);
                        total = self.call(function, vec![total, item], Scope::new(), depth, pos)?;
                        continue;
                    }
                    let op = match key {
                        "sum" => "+",
                        "product" => "*",
                        _ => "join",
                    };
                    let last = named.get("last").filter(|_| index + 1 == rest.len());
                    let separator = last.unwrap_or(first);
                    if op == "join" && !separator.is_none() {
                        total = self.binary(op, total, separator.clone(), depth, pos)?;
                    }
                    total = self.binary(op, total, item, depth, pos)?;
                }
                return Ok(total);
            },
            _ => return self.unknown("Method ", key, pos),
        }
        self.spend(result.len().saturating_mul(32), pos)?;
        Ok(Value::array(result))
    }

    pub(super) fn call_builtin(
        &mut self,
        name: &str,
        values: Vec<Value<'a>>,
        named: Scope<'a>,
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        let name = name.strip_prefix("std.").unwrap_or(name);
        let first = values.first().cloned().unwrap_or(Value::None);
        if let Some(function) = name.strip_prefix("calc.") {
            return match calc(function, &values, &named) {
                Some(value) => Ok(value),
                None => self.stop(
                    pos,
                    &weavon_data::concat3("The arguments of ", name, " are not valid."),
                ),
            };
        }
        Ok(weavon_ast::match_name! { name,
            "regex" | "json" | "csv" | "yaml" | "toml" | "xml" => return self.stop(
                pos,
                &weavon_data::concat3("The Typst function ", name, " is not supported."),
            ),
            "panic" => {
                let message = self.text(&first, pos)?;
                return self.stop(pos, &message);
            },
            "assert" | "assert.eq" | "assert.ne" => {
                let holds = if name == "assert" {
                    first
                } else {
                    let second = values.get(1).cloned().unwrap_or(Value::None);
                    let op = if name == "assert.eq" { "==" } else { "!=" };
                    self.binary(op, first, second, depth, pos)?
                };
                if !holds.truth() {
                    return self.stop(pos, "Typst assertion failed.");
                }
                Value::None
            },
            "type" => Value::Text(first.type_name().into()),
            "repr" => Value::Text(self.shown(&first, pos)?.into()),
            "str" | "symbol" => Value::Text(self.text(&first, pos)?.into()),
            "int" | "float" => {
                let number = match first.number() {
                    Some(number) => number,
                    None => self.text(&first, pos)?.parse().unwrap_or(0.),
                };
                if name == "float" {
                    Value::Float(number)
                } else {
                    Value::Number(number.trunc(), "")
                }
            },
            "range" => self.builtin_range(&values, first, &named, pos)?,
            "datetime" => {
                let mut out = String::new();
                for (key, width) in [("year", 4), ("month", 2), ("day", 2)] {
                    if key != "year" {
                        out.push('-');
                    }
                    let number = named.get(key).and_then(Value::number).unwrap_or(0.);
                    weavon_data::push_i64_padded(&mut out, number as i64, width);
                }
                Value::Text(out.into())
            },
            "label" => Value::Label(self.text(&first, pos)?.into()),
            "heading.where" => Value::Builtin(if let Some(level) = named.get("level") {
                weavon_data::concat2("heading:", &(self.text(level, pos)?))
            } else {
                "heading".into()
            }),
            "raw.where" => Value::Builtin("raw".into()),
            "rgb" | "luma" | "cmyk" => Value::Builtin(name.into()),
            "style" => self.transform(first, Value::None, depth, pos)?,
            "measure" => Value::dict(
                [
                    ("width".into(), Value::Number(0., "pt")),
                    ("height".into(), Value::Number(0., "pt")),
                ]
                .into(),
                vec!["width".into(), "height".into()],
            ),
            "h" => self.builtin_h(first, pos)?,
            "v" | "hide" | "outline" | "metadata" | "counter" | "state" | "set" => Value::None,
            "read" => self.builtin_read(first, pos)?,
            "str.trim" => Value::Text(self.text(&first, pos)?.trim().into()),
            "str.from-unicode" => {
                let code = first.number().and_then(|n| char::from_u32(n as u32));
                Value::Text(code.map(String::from).unwrap_or_default().into())
            },
            "str.to-unicode" => {
                let code = self.text(&first, pos)?.chars().next();
                Value::Number(code.map_or(0., |c| u32::from(c).into()), "")
            },
            "lorem" => {
                let n = first.number().unwrap_or(0.).max(0.) as usize;
                self.spend(n.saturating_mul(16), pos)?;
                const WORDS: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua.";
                let mut out = String::new();
                for word in WORDS.split(' ').cycle().take(n) {
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(word);
                }
                Value::Text(out.into())
            },
            _ => {
                if name
                    .strip_suffix(".where")
                    .is_some_and(|element| builtin(element.split('.').next().unwrap_or("")))
                {
                    return Ok(Value::Builtin(name.into()));
                }
                if !builtin(name) {
                    return self.unknown("Function ", name, pos);
                }
                let element = Value::element(name, pos, values, named);
                if let Some(rule) = self.rule(pos, 1, |rule| {
                    matches!(&rule.selector, Selector::Element(sel) if sel.as_ref() == name)
                        && matches!(rule.transform, Value::Builtin(_))
                })? {
                    self.transform(rule.transform, element, depth, pos)?
                } else {
                    element
                }
            },
        })
    }

    fn builtin_range(
        &mut self,
        values: &[Value<'a>],
        first: Value<'a>,
        named: &Scope<'a>,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        let (start, end) = match values {
            [a, b, ..] => (
                a.number().unwrap_or(0.) as i64,
                b.number().unwrap_or(0.) as i64,
            ),
            _ => (0, first.number().unwrap_or(0.) as i64),
        };
        let step = named.get("step").and_then(Value::number).unwrap_or(1.) as i64;
        if step == 0 {
            return self.stop(pos, cold!("Range step cannot be zero."));
        }
        let count = if (step > 0) == (end > start) {
            start.abs_diff(end).div_ceil(step.unsigned_abs())
        } else {
            0
        };
        let count = usize::try_from(count).unwrap_or(usize::MAX);
        self.spend(count.saturating_mul(32), pos)?;
        let mut next = start;
        let mut numbers = Vec::with_capacity(count);
        for _ in 0..count {
            numbers.push(Value::Number(next as f64, ""));
            next = next.saturating_add(step);
        }
        Ok(Value::array(numbers))
    }

    fn builtin_h(&mut self, first: Value<'a>, pos: usize) -> EvalResult<'a, Value<'a>> {
        let (n, unit) = match first {
            Value::Number(n, unit) => (n, unit),
            _ => (0., ""),
        };
        let em = weavon_ast::match_name! { unit,
            "em" => n,
            "fr" => 1.,
            "pt" => n / 12.,
            "" => 0.,
            // Pandoc gives one width to each other unit.
            _ => if n == 0. && unit != "%" { 0. } else { 1. / 3. },
        };
        self.spend((em as usize).saturating_mul(3), pos)?;
        Ok(Value::Text(space_characters(em).into()))
    }

    fn builtin_read(&mut self, first: Value<'a>, pos: usize) -> EvalResult<'a, Value<'a>> {
        let path = self.text(&first, pos)?;
        Ok(Value::Text(self.read_text(&path, pos)?.into()))
    }
}

/// The space characters for a width in em.
fn space_characters(em: f64) -> String {
    if em <= 0. {
        return "\u{200b}".into();
    }
    let mut text = String::new();
    let mut part = em.fract() * 18.;
    if part > 9. {
        text.push('\u{2000}');
        part -= 9.;
    }
    // The largest width of each character, in eighteenths of an em.
    const WIDTHS: [(u8, char); 6] = [
        (2, '\u{200a}'),
        (3, '\u{2006}'),
        (4, '\u{a0}'),
        (5, '\u{2005}'),
        (7, '\u{2004}'),
        (9, '\u{2000}'),
    ];
    if part > 1e-9 {
        let fits = |&&(width, _): &&(u8, char)| part <= f64::from(width) + 1e-9;
        text.extend(WIDTHS.iter().find(fits).map(|&(_, space)| space));
    }
    text.push_str(&"\u{2001}".repeat(em as usize));
    text
}

/// The index that `at`, `first` or `last` gives. A negative index starts from the end.
pub(super) fn position(key: &str, args: &[Value<'_>]) -> isize {
    match key {
        "first" => 0,
        "last" => -1,
        _ => args.first().and_then(Value::number).unwrap_or(0.) as isize,
    }
}

/// The items that `slice` gives, for a value with `len` items.
fn range(args: &[Value<'_>], named: &Scope<'_>, len: usize) -> Range<usize> {
    let index = |value: f64| {
        let distance = value.abs().min(len as f64) as usize;
        if value < 0. { len - distance } else { distance }
    };
    let start = args.first().and_then(Value::number).map_or(0, index);
    let count = named.get("count").and_then(Value::number);
    let end = (args.get(1).and_then(Value::number))
        .or_else(|| Some(start as f64 + count?.max(0.)))
        .map_or(len, index);
    start..end
}

pub(super) fn builtin(name: &str) -> bool {
    static NAMES: std::sync::OnceLock<Vec<&str>> = std::sync::OnceLock::new();
    NAMES
        .get_or_init(|| {
            let table = weavon_data::cold::get(weavon_data::cold::TYPST_BUILTINS);
            let mut names: Vec<_> = table.lines().collect();
            names.sort_cold();
            names
        })
        .binary_search(&name)
        .is_ok()
        || weavon_ast::is_name!(
            name,
            "type" | "bool" | "array" | "dictionary" | "content" | "length" | "symbol"
        )
}
