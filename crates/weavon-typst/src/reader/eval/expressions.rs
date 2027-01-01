use std::rc::Rc;

use super::super::lower::{Flow, Item};
use super::super::parser::{Arg, Expr, Kind};
use super::super::{Block, Inline, limit_error};
use super::builtins::{builtin, position};
use super::{
    Args, Bindings, Control, EvalResult, EvaluationScope, Evaluator, Function, Interrupt, Place,
    Rule, Scope, Selector, Value,
};

impl<'a> Evaluator<'a, '_> {
    pub(super) fn eval_expression(
        &mut self,
        kind: &'a Kind<'a>,
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        Ok(match kind {
            Kind::Literal(text) => self.literal(text, pos)?,
            Kind::Name(name) => {
                if let Some(value) = self.lookup(name, pos)? {
                    value
                } else {
                    match *name {
                        "none" => Value::None,
                        "true" => Value::Bool(true),
                        "false" => Value::Bool(false),
                        _ if builtin(name) => Value::Builtin((*name).into()),
                        _ => {
                            return self.unknown("Identifier ", name, pos);
                        }
                    }
                }
            }
            Kind::Field(base, fields) => self.fields(base, fields, depth, pos)?,
            Kind::Args(args) => {
                let mut order = Vec::new();
                let (values, named) = self.args(args, depth, Some(&mut order))?;
                let empty_dictionary = args.is_empty()
                    && weavon_core::shared::str_from(self.source, pos)
                        .trim_start_matches(|c: char| c == '(' || c.is_whitespace())
                        .starts_with(':');
                if named.is_empty() && !empty_dictionary {
                    Value::array(values)
                } else {
                    Value::dict(named, order)
                }
            }
            Kind::Raw(lang, code, block) => {
                let raw = self.raw(lang, code, *block, pos)?;
                self.new_content(Flow::from([raw]), pos)?
            }
            Kind::Math(source) => {
                let equation = self.equation(source, depth, pos)?;
                self.new_content(Flow::from([equation]), pos)?
            }
            Kind::Let(binding, value) => self.eval_let(binding, value.as_deref(), depth)?,
            Kind::Closure(params, body) => Value::Function(Rc::new(Function {
                params,
                body,
                scope: self.scopes.clone(),
                name: None,
                source: self.source,
                path: self.path,
            })),
            Kind::Unary(op, target) => {
                let value = self.eval(target, depth)?;
                match (*op, value) {
                    ("not", value) => Value::Bool(!value.truth()),
                    ("-", Value::Number(n, unit)) => Value::Number(-n, unit),
                    ("-", Value::Float(n)) => Value::Float(-n),
                    (_, value) => value,
                }
            }
            Kind::Break => {
                return Err(Interrupt::ControlEmpty(Control::Break, pos));
            }
            Kind::Continue => {
                return Err(Interrupt::ControlEmpty(Control::Continue, pos));
            }
            Kind::Return(expr) => {
                return Err(if let Some(expr) = expr {
                    Interrupt::return_value(self.eval(expr, depth)?, pos)
                } else {
                    Interrupt::ControlEmpty(Control::Return, pos)
                });
            }
            Kind::Set(rule, condition) => self.eval_set(rule, condition.as_deref(), depth, pos)?,
            Kind::Show(Some(selector), transform) => {
                let value = self.eval(selector, depth)?;
                let selector = match &value {
                    Value::Builtin(name) => {
                        self.text(&value, pos)?;
                        (!name.is_empty()).then(|| Selector::Element(Rc::from(name.as_str())))
                    }
                    Value::Text(_) => {
                        let text = self.text(&value, pos)?;
                        (!text.is_empty()).then(|| Selector::Text(text.into()))
                    }
                    _ => None,
                };
                let transform = self.eval(transform, depth)?;
                if let Some(selector) = selector
                    && !matches!(transform, Value::None)
                {
                    self.rules.push(Rule {
                        selector,
                        transform,
                    });
                }
                Value::None
            }
            Kind::Show(None, _)
            | Kind::Call(..)
            | Kind::Content(_)
            | Kind::Binary(..)
            | Kind::If(..)
            | Kind::Block(_)
            | Kind::While(..)
            | Kind::For(..) => Value::None,
            Kind::Include(path) => {
                let path = self.eval(path, depth)?;
                let path = self.text(&path, pos)?;
                let (flow, _) = self.include(&path, depth, pos)?;
                self.new_content(flow, pos)?
            }
            Kind::Import(source, alias, names) => {
                let source = self.eval(source, depth)?;
                self.import(source, *alias, names, depth, pos)?
            }
        })
    }

    pub(super) fn eval_if(
        &mut self,
        condition: &'a Expr<'a>,
        then: &'a Expr<'a>,
        otherwise: Option<&'a Expr<'a>>,
        depth: usize,
    ) -> EvalResult<'a, Value<'a>> {
        if self.eval(condition, depth)?.truth() {
            self.eval(then, depth)
        } else if let Some(otherwise) = otherwise {
            self.eval(otherwise, depth)
        } else {
            Ok(Value::None)
        }
    }

    pub(super) fn eval_while(
        &mut self,
        cond: &'a Expr<'a>,
        body: &'a Expr<'a>,
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        let mut out = Joined::default();
        while self.eval(cond, depth)?.truth() {
            self.step(pos, depth)?;
            if !self.loop_body(body, &mut out, depth, pos)? {
                break;
            }
        }
        Ok(out.into_value())
    }

    fn eval_set(
        &mut self,
        rule: &'a Expr<'a>,
        condition: Option<&'a Expr<'a>>,
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        if condition.map_or(Ok(true), |condition| {
            self.eval(condition, depth).map(|v| v.truth())
        })? && let Kind::Call(callee, args) = &rule.kind
        {
            let value = self.eval(callee, depth)?;
            let name = self.text(&value, pos)?;
            let (_, named) = self.args(args, depth, None)?;
            if name == "document" {
                self.document(&named, depth, pos)?;
            } else {
                self.set(name, named, pos)?;
            }
        }
        Ok(Value::None)
    }

    pub(super) fn eval_for(
        &mut self,
        pattern: &'a Expr<'a>,
        items: &'a Expr<'a>,
        body: &'a Expr<'a>,
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        let items = self.eval(items, depth)?;
        let values: Box<dyn Iterator<Item = Value<'a>>> = match &items {
            Value::Array(values) => Box::new(values.iter().cloned()),
            Value::Text(text) => Box::new(text.chars().map(|c| {
                let mut bytes = [0; 4];
                Value::Text(Rc::from(&*c.encode_utf8(&mut bytes)))
            })),
            Value::Dict(dict) => Box::new(dict.order.iter().filter_map(|key| {
                Some(Value::array(vec![
                    Value::Text(key.clone()),
                    dict.get(key)?.clone(),
                ]))
            })),
            _ => {
                return self.stop(pos, cold!("For expression requires an Array or Dictionary"));
            }
        };
        self.scopes.push(Bindings::default());
        let mut out = Joined::default();
        let result = (|| {
            for value in values {
                self.step(pos, depth)?;
                self.bind(pattern, value, None)?;
                if !self.loop_body(body, &mut out, depth, pos)? {
                    break;
                }
            }
            Ok(out.into_value())
        })();
        self.scopes.pop();
        result
    }

    pub(super) fn scoped<T>(&mut self, evaluate: impl FnOnce(&mut Self) -> T) -> T {
        let scope = EvaluationScope {
            settings: self.settings.clone(),
            rule_count: self.rules.len(),
            scope_count: self.scopes.len(),
            evaluator: self,
        };
        scope.evaluator.scopes.push(Bindings::default());
        evaluate(scope.evaluator)
    }

    pub(super) fn eval_block(
        &mut self,
        exprs: &'a [Expr<'a>],
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        self.scoped(|eval| eval.sequence(exprs, depth, pos))
    }

    fn eval_let(
        &mut self,
        binding: &'a Expr<'a>,
        value: Option<&'a Expr<'a>>,
        depth: usize,
    ) -> EvalResult<'a, Value<'a>> {
        if let Kind::Call(callee, _) = &binding.kind
            && let Kind::Name(name) = callee.kind
            && let Some(body) = value
        {
            let function = Function {
                params: binding,
                body,
                scope: self.scopes.clone(),
                name: Some(name),
                source: self.source,
                path: self.path,
            };
            let value = Value::Function(Rc::new(function));
            self.define(name, value, binding.pos)?;
        } else {
            let value = value
                .as_ref()
                .map_or(Ok(Value::None), |value| self.eval(value, depth))?;
            self.bind(binding, value, None)?;
        }
        Ok(Value::None)
    }

    pub(super) fn eval_call(
        &mut self,
        callee: &'a Expr<'a>,
        args: &'a [Arg<'a>],
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        let (values, named) = self.args(args, depth, None)?;
        if let Kind::Field(base, fields) = &callee.kind
            && let Some((key, fields)) = fields.split_last()
        {
            let place: Place<'a> = (base, fields);
            let base = self.fields(base, fields, depth, pos)?;
            let changes = match &base {
                Value::Array(_) => weavon_ast::is_name!(*key, "push" | "pop" | "insert" | "remove"),
                Value::Dict(_) => weavon_ast::is_name!(*key, "insert" | "remove"),
                _ => false,
            };
            if changes {
                return self.change(place, key, values, depth, pos);
            }
            if let Value::Builtin(module) = base {
                self.call_builtin(
                    &weavon_data::concat3(&module, ".", key),
                    values,
                    named,
                    depth,
                    pos,
                )
            } else {
                self.method(base, key, values, named, depth, pos)
            }
        } else {
            let function = self.eval(callee, depth)?;
            self.call(function, values, named, depth, pos)
        }
    }

    /// Finds the variable of `base` and the keys from the variable to the place.
    fn place(
        &mut self,
        (base, fields): Place<'a>,
        path: &mut Vec<Value<'a>>,
        depth: usize,
    ) -> EvalResult<'a, &'a Expr<'a>> {
        self.step(base.pos, depth)?;
        let root = match &base.kind {
            Kind::Name(_) => base,
            Kind::Field(inner, names) => self.place((inner, names), path, depth - 1)?,
            Kind::Call(callee, args) => {
                if let Kind::Field(inner, names) = &callee.kind
                    && let Some((key, names)) = names.split_last()
                    && weavon_ast::is_name!(*key, "at" | "first" | "last")
                {
                    let root = self.place((inner, names), path, depth - 1)?;
                    let (values, _) = self.args(args, depth, None)?;
                    path.push(match values.into_iter().next() {
                        Some(value) if *key == "at" => value,
                        _ => Value::Number(position(key, &[]) as f64, ""),
                    });
                    root
                } else {
                    return self.stop(base.pos, cold!("Cannot update expression"));
                }
            }
            _ => return self.stop(base.pos, cold!("Cannot update expression")),
        };
        path.extend(fields.iter().map(|name| Value::Text((*name).into())));
        Ok(root)
    }

    /// Applies `push`, `pop`, `insert` or `remove` to the value at a place.
    /// An empty `key` puts a new value there.
    fn change(
        &mut self,
        place: Place<'a>,
        key: &str,
        values: Vec<Value<'a>>,
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        let mut path = Vec::new();
        let root = self.place(place, &mut path, depth)?;
        let Kind::Name(name) = root.kind else {
            return Ok(Value::None);
        };
        let Some(value) = self.lookup(name, pos)? else {
            return self.unknown("Identifier ", name, pos);
        };
        let (value, result) = self.changed(value, &path, key, values, pos)?;
        if value.depth() > self.max_depth {
            return Err(limit_error(pos, self.source).into());
        }
        if let Some(index) = self.scopes.iter().rposition(|s| s.get(name).is_some()) {
            self.write(index, name, value, pos)?;
        }
        Ok(result)
    }

    /// Gives the new form of `value`, and the item that `pop` or `remove` takes out.
    fn changed(
        &mut self,
        mut value: Value<'a>,
        path: &[Value<'a>],
        key: &str,
        args: Vec<Value<'a>>,
        pos: usize,
    ) -> EvalResult<'a, (Value<'a>, Value<'a>)> {
        let mut result = Value::None;
        if let Some((step, path)) = path.split_first() {
            let slot = match &mut value {
                Value::Array(items) => {
                    self.copy(items.len() / 16, pos)?;
                    let index = index(step, items.len());
                    Rc::make_mut(items).data.get_mut(index)
                }
                Value::Dict(items) => {
                    self.copy(items.len() / 8, pos)?;
                    let name = self.text(step, pos)?;
                    let items = &mut Rc::make_mut(items).data;
                    if key.is_empty() && path.is_empty() && !items.contains_key(name.as_str()) {
                        items.insert(&name, Value::None);
                    }
                    items.items.get_mut(&name)
                }
                _ => return self.stop(pos, cold!("Cannot update expression")),
            };
            let Some(slot) = slot else {
                return self.stop(
                    pos,
                    cold!("The array or dictionary does not contain the item."),
                );
            };
            let old = std::mem::replace(slot, Value::None);
            (*slot, result) = self.changed(old, path, key, args, pos)?;
        } else {
            let mut args = args.into_iter();
            let first = args.next().unwrap_or(Value::None);
            if key.is_empty() {
                return Ok((first, result));
            }
            if first.is_none() && weavon_ast::is_name!(key, "insert" | "remove") {
                return self.stop(pos, cold!("Expected an index or a key."));
            }
            match &mut value {
                Value::Array(items) => {
                    self.copy(items.len() / 16, pos)?;
                    let items = &mut Rc::make_mut(items).data;
                    let index = if key == "pop" {
                        items.len().wrapping_sub(1)
                    } else {
                        index(&first, items.len())
                    };
                    if key == "push" {
                        items.push(first);
                    } else if index >= items.len() {
                        return self.stop(pos, cold!("The array does not contain the item."));
                    } else if key == "insert" {
                        items.insert(index, args.next().unwrap_or(Value::None));
                    } else {
                        result = items.remove(index);
                    }
                }
                Value::Dict(items) => {
                    self.copy(items.len() / 8, pos)?;
                    let name = self.text(&first, pos)?;
                    let items = &mut Rc::make_mut(items).data;
                    if key == "insert" {
                        items.insert(&name, args.next().unwrap_or(Value::None));
                    } else if let Some(value) = items.items.remove(name.as_str()) {
                        items.order.retain(|key| **key != *name);
                        result = value;
                    }
                }
                _ => {}
            }
        }
        value.measure();
        Ok((value, result))
    }

    fn literal(&mut self, text: &'a str, pos: usize) -> EvalResult<'a, Value<'a>> {
        if text.starts_with('"') {
            self.spend_markup(text.len(), pos)?;
            self.work(text.len() / 64, pos)?;
            return Ok(Value::Text(decode_string(text).into()));
        }
        if let Some(id) = text.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
            return Ok(Value::Label(Rc::from(id)));
        }
        if let Ok(number) = text.parse() {
            return Ok(if text.contains(['.', 'e']) {
                Value::Float(number)
            } else {
                Value::Number(number, "")
            });
        }
        for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
            if let Some(text) = text.strip_prefix(prefix) {
                let end = text
                    .find(|c: char| !c.is_digit(radix))
                    .unwrap_or(text.len());
                let number = u64::from_str_radix(weavon_core::shared::str_to(text, end), radix)
                    .map_err(|_| self.fail(pos, "Invalid Typst integer."))?;
                return Ok(Value::Number(
                    number as f64,
                    weavon_core::shared::str_from(text, end),
                ));
            }
        }
        let end = text
            .find(|c: char| c.is_ascii_alphabetic() || c == '%')
            .unwrap_or(text.len());
        let number = weavon_core::shared::str_to(text, end).parse().unwrap_or(0.);
        Ok(Value::Number(
            number,
            weavon_core::shared::str_from(text, end),
        ))
    }

    fn fields(
        &mut self,
        base: &'a Expr<'a>,
        fields: &[&str],
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        let mut value = self.eval(base, depth)?;
        for key in fields {
            self.step(pos, depth)?;
            value = self.field(value, key, pos)?;
        }
        Ok(value)
    }

    pub(super) fn field(
        &mut self,
        value: Value<'a>,
        key: &str,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        Ok(match value {
            Value::Dict(dict) => match dict.get(key) {
                Some(value) => value.clone(),
                None => return self.unknown("Field ", key, pos),
            },
            Value::Builtin(module) if module == "sys" && key == "inputs" => {
                self.work(self.options.typst_inputs.len(), pos)?;
                let mut items = Scope::new();
                let mut order = Vec::with_capacity(self.options.typst_inputs.len());
                for (key, value) in &self.options.typst_inputs {
                    let k: Rc<str> = Rc::from(key.as_str());
                    items.insert(Rc::clone(&k), Value::Text(Rc::from(value.as_str())));
                    order.push(k);
                }
                Value::dict(items, order)
            }
            Value::Element(element) if element.named.contains_key(key) => {
                element.named.get(key).cloned().unwrap_or(Value::None)
            }
            Value::Builtin(module) if module == "calc" && matches!(key, "pi" | "tau" | "e") => {
                Value::Float(match key {
                    "pi" => std::f64::consts::PI,
                    "tau" => std::f64::consts::TAU,
                    _ => std::f64::consts::E,
                })
            }
            Value::Builtin(name) => {
                let len = name.len().saturating_add(key.len()).saturating_add(1);
                self.spend(len, pos)?;
                Value::Builtin(weavon_data::concat3(&name, ".", key))
            }
            Value::Content(content) if key == "body" => match content.as_slice() {
                [Item::Block(Block::Header(b))] => {
                    let (_, _, xs) = &**b;
                    self.spend_markup(content.weight(), pos)?;
                    let flow = xs.iter().cloned().map(Item::Inline).collect();
                    self.new_content(flow, pos)?
                }
                _ => {
                    self.spend(content.weight(), pos)?;
                    let flow = Rc::unwrap_or_clone(content).into_innermost();
                    self.new_content(flow, pos)?
                }
            },
            Value::Content(content) if key == "text" => match content.as_slice() {
                [Item::Inline(Inline::Code(code))] => {
                    self.spend(content.weight(), pos)?;
                    Value::Text((*code.1).into())
                }
                _ => return self.unknown("Field ", key, pos),
            },
            _ if matches!(key, "height" | "width") => Value::Number(0., "pt"),
            _ => {
                return self.unknown("Field ", key, pos);
            }
        })
    }

    pub(super) fn chain(
        &mut self,
        left: &'a Expr<'a>,
        operators: &'a [(&'a str, Expr<'a>)],
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        if let [("=", right)] = operators {
            let value = self.eval(right, depth)?;
            self.bind(left, value, Some(depth))?;
            return Ok(Value::None);
        }
        let mut value = self.eval(left, depth)?;
        for (op, right) in operators {
            self.step(pos, depth)?;
            if *op == "and" && !value.truth() || *op == "or" && value.truth() {
                continue;
            }
            let rhs = self.eval(right, depth)?;
            if let Some(op) = op
                .strip_suffix('=')
                .filter(|op| weavon_ast::is_name!(*op, "+" | "-" | "*" | "/"))
            {
                let assigned = self.binary(op, value, rhs, depth, pos)?;
                self.bind(left, assigned, Some(depth))?;
                value = Value::None;
            } else {
                value = self.binary(op, value, rhs, depth, pos)?;
            }
        }
        Ok(value)
    }

    pub(super) fn join(
        &mut self,
        a: Value<'a>,
        b: Value<'a>,
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        match (&a, &b) {
            (Value::None, _) => Ok(b),
            (_, Value::None) => Ok(a),
            _ => self.binary("join", a, b, depth, pos),
        }
    }

    fn sequence(
        &mut self,
        exprs: &'a [Expr<'a>],
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        let mut result = Value::None;
        for expr in exprs {
            match self.eval(expr, depth) {
                Ok(next) => result = self.join(result, next, depth, pos)?,
                Err(interrupt) => match interrupt {
                    Interrupt::ControlEmpty(control, at) if matches!(result, Value::None) => {
                        return Err(Interrupt::ControlEmpty(control, at));
                    }
                    Interrupt::ControlEmptyContent(control, at)
                        if matches!(result, Value::None) =>
                    {
                        return Err(Interrupt::ControlEmptyContent(control, at));
                    }
                    Interrupt::ControlEmpty(control, at)
                    | Interrupt::ControlEmptyContent(control, at)
                        if matches!(&result, Value::Content(flow) if flow.is_empty()) =>
                    {
                        return Err(Interrupt::ControlEmptyContent(control, at));
                    }
                    other => match other.into_control() {
                        Ok((control, value, at)) => {
                            let value = self.join(result, value, depth, pos)?;
                            return Err(Interrupt::control(control, value, at));
                        }
                        Err(other) => return Err(other),
                    },
                },
            }
        }
        Ok(result)
    }

    fn loop_body(
        &mut self,
        body: &'a Expr<'a>,
        out: &mut Joined<'a>,
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, bool> {
        let (value, keep_going) = match self.eval(body, depth) {
            Ok(value) => (value, true),
            Err(interrupt) => match interrupt {
                Interrupt::ControlEmpty(Control::Continue, _) => return Ok(true),
                Interrupt::ControlEmpty(Control::Break, _) => return Ok(false),
                other => match other.into_control() {
                    Ok((Control::Continue, value, _)) => (value, true),
                    Ok((Control::Break, value, _)) => (value, false),
                    Ok((Control::Return, value, at)) => {
                        self.gather(out, value, depth, pos)?;
                        let value = std::mem::take(out).into_value();
                        return Err(Interrupt::control(Control::Return, value, at));
                    }
                    Err(other) => return Err(other),
                },
            },
        };
        self.gather(out, value, depth, pos)?;
        Ok(keep_going)
    }

    fn gather(
        &mut self,
        out: &mut Joined<'a>,
        value: Value<'a>,
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, ()> {
        *out = match (std::mem::take(out), value) {
            (joined, Value::None) => joined,
            (Joined::Value(Value::None), Value::Text(text)) => {
                self.spend(text.len(), pos)?;
                Joined::Text(text.to_string())
            }
            (Joined::Text(mut joined), Value::Text(text)) => {
                self.spend(text.len(), pos)?;
                joined.push_str(&text);
                Joined::Text(joined)
            }
            (Joined::Value(Value::None), value) => Joined::Value(value),
            (Joined::Value(a @ Value::Array(_)), b @ Value::Array(_)) => {
                Joined::Value(self.join(a, b, depth, pos)?)
            }
            (joined, value) => {
                let mut flow = self.content(joined.into_value(), depth, pos)?;
                flow.follow(self.content(value, depth, pos)?, true);
                Joined::Value(Value::Content(Rc::new(flow)))
            }
        };
        Ok(())
    }

    fn args(
        &mut self,
        args: &'a [Arg<'a>],
        depth: usize,
        mut order: Option<&mut Vec<Rc<str>>>,
    ) -> EvalResult<'a, Args<'a>> {
        let mut values = Vec::new();
        let mut named = Scope::new();
        for arg in args {
            let value = self.eval(&arg.expr, depth)?;
            if let Some(name) = arg.name {
                let key: Rc<str> = if name.starts_with('"') {
                    decode_string(name).into()
                } else {
                    name.into()
                };
                if let Some(order) = order.as_mut()
                    && !named.contains_key(&key)
                {
                    order.push(key.clone());
                }
                named.insert(key, value);
            } else if arg.spread {
                self.spend(value.weight(), arg.expr.pos)?;
                match value {
                    Value::Array(items) => values.extend(items.iter().cloned()),
                    Value::Dict(items) => {
                        if let Some(order) = order.as_mut() {
                            order.extend(
                                items
                                    .order
                                    .iter()
                                    .filter(|key| !named.contains_key(key))
                                    .cloned(),
                            );
                        }
                        named.extend(
                            items
                                .iter()
                                .map(|(key, value)| (key.clone(), value.clone())),
                        );
                    }
                    _ => {
                        return self
                            .stop(arg.expr.pos, "Expected an array or dictionary to spread.");
                    }
                }
            } else {
                values.push(value);
            }
        }
        Ok((values, named))
    }

    /// Gives a value to a pattern. With `assign`, the names of the pattern exist
    /// and each part can also be an item of an array or a dictionary.
    fn bind(
        &mut self,
        pattern: &'a Expr<'a>,
        value: Value<'a>,
        assign: Option<usize>,
    ) -> EvalResult<'a, ()> {
        match (&pattern.kind, assign) {
            (Kind::Name("_"), _) => {}
            (Kind::Name(name), None) => self.define(name, value, pattern.pos)?,
            (Kind::Args(args), _) => match value {
                Value::Array(items) => {
                    for (pat, value) in args.iter().zip(items.iter()) {
                        self.bind(&pat.expr, value.clone(), assign)?;
                    }
                }
                Value::Dict(items) => {
                    for pat in args {
                        let key = pat.name.or({
                            if let Kind::Name(name) = pat.expr.kind {
                                Some(name)
                            } else {
                                None
                            }
                        });
                        if let Some(value) = key.and_then(|k| items.get(k)) {
                            self.bind(&pat.expr, value.clone(), assign)?;
                        }
                    }
                }
                _ => {}
            },
            (_, Some(depth)) => {
                self.change((pattern, &[]), "", vec![value], depth, pattern.pos)?;
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn transform(
        &mut self,
        function: Value<'a>,
        value: Value<'a>,
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        if matches!(function, Value::Function(_) | Value::Builtin(_)) {
            self.call(function, vec![value], Scope::new(), depth, pos)
        } else {
            Ok(function)
        }
    }

    pub(super) fn call(
        &mut self,
        function: Value<'a>,
        values: Vec<Value<'a>>,
        mut named: Scope<'a>,
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        self.step(pos, depth)?;
        match function {
            Value::Builtin(name) => self.call_builtin(&name, values, named, depth - 1, pos),
            Value::Function(function) => {
                let depth = depth - 1;
                let source = std::mem::replace(&mut self.source, function.source);
                let path = std::mem::replace(&mut self.path, function.path);
                let saved = std::mem::replace(&mut self.scopes, function.scope.clone());
                let result = (|| {
                    self.scopes.push(Bindings::default());
                    if let Some(name) = function.name {
                        self.define(name, Value::Function(function.clone()), pos)?;
                    }
                    self.scopes.push(Bindings::default());
                    let mut values = values.into_iter();
                    match &function.params.kind {
                        Kind::Args(args) | Kind::Call(_, args) => {
                            for arg in args {
                                let value = if arg.spread {
                                    Value::array(values.by_ref().collect())
                                } else if let Some(name) = arg.name {
                                    let value = match named.remove(name) {
                                        Some(value) => value,
                                        None => self.eval(&arg.expr, depth)?,
                                    };
                                    self.define(name, value, pos)?;
                                    continue;
                                } else {
                                    values.next().unwrap_or(Value::None)
                                };
                                self.bind(&arg.expr, value, None)?;
                            }
                        }
                        _ => {
                            self.bind(function.params, values.next().unwrap_or(Value::None), None)?
                        }
                    }
                    self.eval(function.body, depth)
                })();
                self.scopes = saved;
                self.source = source;
                self.path = path;
                match result {
                    Ok(value) => Ok(value),
                    Err(Interrupt::ControlEmpty(Control::Return, _)) => Ok(Value::None),
                    Err(Interrupt::ControlEmptyContent(Control::Return, _)) => {
                        Ok(Value::Content(Rc::new(Flow::default())))
                    }
                    Err(Interrupt::ReturnValue(boxed)) => Ok(boxed.0),
                    Err(Interrupt::ControlValue(boxed)) if matches!(boxed.0, Control::Return) => {
                        Ok(boxed.1)
                    }
                    Err(
                        Interrupt::ControlEmpty(_, pos) | Interrupt::ControlEmptyContent(_, pos),
                    ) => self.stop(pos, cold!("Unexpected Typst loop control statement.")),
                    Err(Interrupt::ControlValue(boxed)) => {
                        self.stop(boxed.2, cold!("Unexpected Typst loop control statement."))
                    }
                    Err(other) => Err(other),
                }
            }
            _ => self.stop(pos, cold!("Expected a Typst function.")),
        }
    }
}

/// The values of a loop so far. A text grows in place, because a join of two
/// text values copies both.
enum Joined<'a> {
    Value(Value<'a>),
    Text(String),
}

impl Default for Joined<'_> {
    fn default() -> Self {
        Self::Value(Value::None)
    }
}

impl<'a> Joined<'a> {
    fn into_value(self) -> Value<'a> {
        match self {
            Self::Value(value) => value,
            Self::Text(text) => Value::Text(text.into()),
        }
    }
}

/// The index that `value` names. A negative index starts from the end.
fn index(value: &Value<'_>, len: usize) -> usize {
    let index = position("at", std::slice::from_ref(value));
    if index < 0 {
        len.wrapping_sub(index.unsigned_abs())
    } else {
        index.unsigned_abs()
    }
}

pub(in crate::reader) fn decode_string(text: &str) -> String {
    let mut chars = text
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(text)
        .chars();
    let mut output = String::new();
    while let Some(c) = chars.next() {
        if c != '\\' {
            output.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => output.push('\n'),
            Some('r') => output.push('\r'),
            Some('t') => output.push('\t'),
            Some('u') if chars.as_str().starts_with('{') => {
                chars.next();
                let digits: String = chars.by_ref().take_while(|c| *c != '}').collect();
                if let Some(c) = u32::from_str_radix(&digits, 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    output.push(c);
                }
            }
            Some(c) => output.push(c),
            None => output.push('\\'),
        }
    }
    output
}
