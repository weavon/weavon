//! The numbers, the positions and the object references of Pikchr.
//!
//! One function reads numbers and positions together, because `(` can start
//! each of them. So the parser never goes back and reads a part again.

use super::Parser;
use super::lex::{Parsed, Tok};
use super::shape::{Class, Edge, Object, Point, add, between, heading, sub};

const MAX_VALUE_DEPTH: usize = 64;

/// The color of a text or a border when the source sets no color.
pub(super) const DEFAULT_INK: f64 = 33_554_432.0;
/// The first number for a color name. The smaller numbers are RGB values.
const FIRST_NAMED_COLOR: usize = 1 << 24;

/// Words that are both a variable and an attribute. As in a statement
/// `box thickness 2*(thickness)`, the variable needs parentheses.
const SHARED_WORDS: &str = "color fill thickness";

const FUNCTIONS: &str = "abs cos dist int max min sin sqrt";

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Value {
    Number(f64),
    Position(Point),
}

fn color_number(name: &str) -> Option<f64> {
    let name = name.to_ascii_lowercase();
    if name == "none" || name == "off" {
        return Some(-1.0);
    }
    let index = crate::diagrams::style::color_names().position(|known| known == name)?;
    Some((FIRST_NAMED_COLOR + index) as f64)
}

/// The SVG form of a color, or `None` when there is no color.
pub(super) fn color_text(value: f64, ink: &str) -> Option<String> {
    if value < 0.0 {
        return None;
    }
    if value == DEFAULT_INK {
        return Some(ink.to_owned());
    }
    let number = value as usize;
    match number.checked_sub(FIRST_NAMED_COLOR) {
        None => Some(format!("#{number:06x}")),
        Some(index) => Some(
            crate::diagrams::style::color_names()
                .nth(index)
                .unwrap_or(ink)
                .to_owned(),
        ),
    }
}

impl Parser<'_> {
    pub(super) fn number(&mut self) -> Parsed<f64> {
        match self.sum()? {
            Value::Number(value) => Ok(value),
            Value::Position(_) => self.fail("a number is expected and not a position"),
        }
    }

    /// Reads a number, or a percentage of `base`.
    pub(super) fn length(&mut self, base: f64) -> Parsed<f64> {
        let value = self.number()?;
        if self.take_symbol("%") {
            self.finite(base * value / 100.0)
        } else {
            Ok(value)
        }
    }

    /// Reads a length when the next token can start one.
    pub(super) fn optional_length(&mut self, base: f64) -> Parsed<Option<f64>> {
        let starts = match self.peek() {
            Tok::Number(_) | Tok::Label(_) | Tok::Nth(_) | Tok::Symbol("(" | "-" | "+") => true,
            Tok::Word(word) => {
                let word = word.as_str();
                Edge::parse(word).is_none()
                    && !SHARED_WORDS.split(' ').any(|shared| shared == word)
                    && (self.variables.contains_key(word)
                        || FUNCTIONS.split(' ').any(|name| name == word)
                        || matches!(word, "last" | "this"))
            }
            _ => false,
        };
        if starts {
            self.length(base).map(Some)
        } else {
            Ok(None)
        }
    }

    pub(super) fn position(&mut self) -> Parsed<Point> {
        match self.value()? {
            Value::Position(point) => Ok(point),
            Value::Number(x) => {
                self.expect_symbol(",", "a position is expected")?;
                Ok((x, self.number()?))
            }
        }
    }

    /// Reads a number or a position. A position without parentheses of the
    /// form `x, y` gives only its first number.
    pub(super) fn value(&mut self) -> Parsed<Value> {
        let value = self.sum()?;
        let Value::Number(part) = value else {
            return Ok(value);
        };
        let value = self.nested(|parser| {
            if parser.take_symbol("<") {
                let from = parser.position()?;
                parser.expect_symbol(",", "'A<B,C>' must have a comma")?;
                let to = parser.position()?;
                parser.expect_symbol(">", "'A<B,C>' must have a '>'")?;
                return Ok(Value::Position(between(part, from, to)));
            }
            let Tok::Word(word) = parser.peek() else {
                return Ok(value);
            };
            let offset = match word.as_str() {
                "between" | "way" | "of" => {
                    if parser.take_word("of") {
                        parser.expect_word("the")?;
                        parser.expect_word("way")?;
                    } else {
                        parser.take_word("way");
                    }
                    parser.expect_word("between")?;
                    let from = parser.position()?;
                    parser.expect_word("and")?;
                    let to = parser.position()?;
                    return Ok(Value::Position(between(part, from, to)));
                }
                "above" | "below" => {
                    let sign = if word == "above" { part } else { -part };
                    parser.next();
                    (0.0, sign)
                }
                "heading" => {
                    parser.next();
                    let angle = parser.number()?;
                    parser.expect_word("from")?;
                    heading(angle, part)
                }
                word => {
                    let Some(angle) = Edge::parse(word).and_then(Edge::angle) else {
                        return Ok(value);
                    };
                    parser.next();
                    if !parser.take_word("from") {
                        parser.expect_word("of")?;
                    }
                    heading(angle, part)
                }
            };
            let from = parser.position()?;
            Ok(Value::Position(add(from, offset)))
        })?;
        self.checked(value)
    }

    fn sum(&mut self) -> Parsed<Value> {
        let mut value = self.product()?;
        loop {
            let sign = if self.take_symbol("+") {
                1.0
            } else if self.take_symbol("-") {
                -1.0
            } else {
                return Ok(value);
            };
            let sum = match (value, self.product()?) {
                (Value::Number(a), Value::Number(b)) => Value::Number(a + sign * b),
                (Value::Position(a), Value::Position(b)) => {
                    Value::Position(add(a, (sign * b.0, sign * b.1)))
                }
                (Value::Position(a), Value::Number(x)) => {
                    self.expect_symbol(",", "an offset must have two numbers")?;
                    let Value::Number(y) = self.product()? else {
                        return self.fail("an offset must have two numbers");
                    };
                    Value::Position(add(a, (sign * x, sign * y)))
                }
                (Value::Number(_), Value::Position(_)) => {
                    return self.fail("a number and a position have no sum");
                }
            };
            value = self.checked(sum)?;
        }
    }

    fn product(&mut self) -> Parsed<Value> {
        let mut value = self.primary()?;
        loop {
            let divide = match self.peek() {
                Tok::Symbol("*") => false,
                Tok::Symbol("/") => true,
                _ => return Ok(value),
            };
            self.next();
            let (Value::Number(a), Value::Number(b)) = (value, self.primary()?) else {
                return self.fail("a position is not a factor");
            };
            if divide && b == 0.0 {
                return self.fail("a division by zero is not possible");
            }
            value = Value::Number(self.finite(if divide { a / b } else { a * b })?);
        }
    }

    pub(super) fn finite(&self, value: f64) -> Parsed<f64> {
        if value.is_finite() {
            Ok(value)
        } else {
            self.fail("a number is too large")
        }
    }

    fn checked(&self, value: Value) -> Parsed<Value> {
        let (x, y) = match value {
            Value::Number(number) => (number, 0.0),
            Value::Position(point) => point,
        };
        self.finite(x)?;
        self.finite(y)?;
        Ok(value)
    }

    /// Runs `read` one level deeper.
    fn nested<T>(&mut self, read: impl FnOnce(&mut Self) -> Parsed<T>) -> Parsed<T> {
        self.enter()?;
        let result = read(self);
        self.depth -= 1;
        result
    }

    fn enter(&mut self) -> Parsed<()> {
        if self.depth >= MAX_VALUE_DEPTH {
            return self.fail(&weavon_ast::join_text!(
                "more than ",
                MAX_VALUE_DEPTH,
                " values are inside each other (the nesting limit)"
            ));
        }
        self.depth += 1;
        Ok(())
    }

    fn primary(&mut self) -> Parsed<Value> {
        let value = self.nested(Self::primary_inner)?;
        self.checked(value)
    }

    fn primary_inner(&mut self) -> Parsed<Value> {
        match self.peek().clone() {
            Tok::Number(value) => {
                self.next();
                Ok(Value::Number(value))
            }
            Tok::Symbol("-") => {
                self.next();
                Ok(match self.primary()? {
                    Value::Number(value) => Value::Number(-value),
                    Value::Position((x, y)) => Value::Position((-x, -y)),
                })
            }
            Tok::Symbol("+") => {
                self.next();
                self.primary()
            }
            Tok::Symbol("(") => {
                self.next();
                let value = self.parentheses()?;
                self.expect_symbol(")", "a closing parenthesis is missing")?;
                match value {
                    Value::Position(point) => self.coordinate(point),
                    Value::Number(_) => Ok(value),
                }
            }
            Tok::Word(word) if FUNCTIONS.split(' ').any(|name| name == word) => {
                self.next();
                self.function(&word)
            }
            Tok::Word(word) if self.names_object(&word) => self.place(),
            Tok::Word(word) => {
                let value = self
                    .variables
                    .get(&word)
                    .copied()
                    .or_else(|| color_number(&word));
                let Some(value) = value else {
                    return self.fail(&weavon_ast::join_text!(
                        "the name '",
                        word,
                        "' has no value"
                    ));
                };
                self.next();
                Ok(Value::Number(value))
            }
            Tok::Label(name) => {
                if self.find_label(&name).is_none()
                    && let Some(color) = color_number(&name)
                {
                    self.next();
                    return Ok(Value::Number(color));
                }
                self.place()
            }
            Tok::Nth(_) | Tok::Symbol("[") => self.place(),
            _ => self.fail("a number or a position is expected"),
        }
    }

    /// Reads the text between two parentheses. `(A, B)` has the x value of
    /// `A` and the y value of `B`.
    fn parentheses(&mut self) -> Parsed<Value> {
        let first = self.value()?;
        if !self.take_symbol(",") {
            return Ok(first);
        }
        match (first, self.value()?) {
            (Value::Number(x), Value::Number(y)) => Ok(Value::Position((x, y))),
            (Value::Position((x, _)), Value::Position((_, y))) => Ok(Value::Position((x, y))),
            _ => self.fail("the two parts of a position must have the same kind"),
        }
    }

    fn function(&mut self, name: &str) -> Parsed<Value> {
        self.expect_symbol("(", "a function must have its values in parentheses")?;
        let value = if name == "dist" {
            let from = self.position()?;
            self.expect_symbol(",", "'dist' must have two positions")?;
            let way = sub(self.position()?, from);
            way.0.hypot(way.1)
        } else {
            let first = self.number()?;
            match name {
                "abs" => first.abs(),
                "cos" => first.cos(),
                "sin" => first.sin(),
                "int" => first.trunc(),
                "sqrt" if first < 0.0 => {
                    return self.fail("a negative number has no square root");
                }
                "sqrt" => first.sqrt(),
                _ => {
                    self.expect_symbol(",", "'max' and 'min' must have two numbers")?;
                    let second = self.number()?;
                    if name == "max" {
                        first.max(second)
                    } else {
                        first.min(second)
                    }
                }
            }
        };
        self.expect_symbol(")", "a closing parenthesis is missing")?;
        Ok(Value::Number(value))
    }

    /// Whether a word starts an object reference or `EDGE of OBJECT`.
    fn names_object(&self, word: &str) -> bool {
        matches!(word, "last" | "this")
            || Edge::parse(word).is_some() && self.peek_at(1) == &Tok::Word("of".to_owned())
    }

    /// Reads an object with an edge, a vertex, a coordinate or a property.
    fn place(&mut self) -> Parsed<Value> {
        if let Tok::Word(word) = self.peek()
            && let Some(edge) = Edge::parse(word)
        {
            self.next();
            self.expect_word("of")?;
            let object = self.object()?;
            let point = self.objects[object].anchor(edge);
            return self.coordinate(point);
        }
        if let (&Tok::Nth(nth), Tok::Word(word)) = (self.peek(), self.peek_at(1))
            && word == "vertex"
        {
            self.next();
            self.next();
            self.expect_word("of")?;
            let object = self.object()?;
            let point = nth
                .checked_sub(1)
                .and_then(|index| self.objects[object].path.get(index).copied());
            let Some(point) = point else {
                return self.fail("the object does not have this vertex");
            };
            return self.coordinate(point);
        }
        let index = self.object()?;
        let object = &self.objects[index];
        if self.peek() != &Tok::Symbol(".") {
            return Ok(Value::Position(object.center));
        }
        let Tok::Word(word) = self.peek_at(1) else {
            return self.fail("an edge or a property is expected after the dot");
        };
        if let Some(edge) = Edge::parse(word) {
            let point = object.anchor(edge);
            self.next();
            self.next();
            return self.coordinate(point);
        }
        if let Some(value) = property(object, word) {
            self.next();
            self.next();
            return Ok(Value::Number(value));
        }
        self.coordinate(object.center)
    }

    /// Reads `.x` or `.y` after a position.
    fn coordinate(&mut self, point: Point) -> Parsed<Value> {
        if self.peek() != &Tok::Symbol(".") {
            return Ok(Value::Position(point));
        }
        let value = match self.peek_at(1) {
            Tok::Word(word) if word == "x" => point.0,
            Tok::Word(word) if word == "y" => point.1,
            _ => return self.fail("this edge or property is not known"),
        };
        self.next();
        self.next();
        Ok(Value::Number(value))
    }

    /// Reads a reference to an object and returns its index.
    pub(super) fn object(&mut self) -> Parsed<usize> {
        let mut object = match self.peek().clone() {
            Tok::Label(name) => {
                let Some(object) = self.find_label(&name) else {
                    return self.fail(&weavon_ast::join_text!(
                        "no object has the name '",
                        name,
                        "'"
                    ));
                };
                self.next();
                object
            }
            Tok::Word(word) if word == "this" => {
                let Some(object) = self.current else {
                    return self.fail("'this' has a meaning only in an object");
                };
                self.next();
                object
            }
            _ => {
                let (nth, from_end) = self.ordinal()?;
                let class = self.class_name();
                if class.is_none() && (nth, from_end) != (1, true) {
                    return self.fail("an object class is expected");
                }
                let container = if self.take_word("of") || self.take_word("in") {
                    Some(self.nested(Self::object)?)
                } else {
                    None
                };
                let Some(object) = self.find_nth(nth, from_end, class, container) else {
                    return self.fail("there is no such object before this place");
                };
                object
            }
        };
        while self.peek() == &Tok::Symbol(".")
            && let Tok::Label(name) = self.peek_at(1).clone()
        {
            let Some(child) = find_in(&self.objects, &self.objects[object].children, &name) else {
                return self.fail(&weavon_ast::join_text!(
                    "the block has no object '",
                    name,
                    "'"
                ));
            };
            self.next();
            self.next();
            object = child;
        }
        Ok(object)
    }

    /// Reads `2nd`, `last` or `2nd last`.
    fn ordinal(&mut self) -> Parsed<(usize, bool)> {
        let nth = match self.peek() {
            Tok::Nth(nth) => Some(*nth),
            _ => None,
        };
        if nth.is_some() {
            self.next();
        }
        match (nth, self.take_word("last")) {
            (None, false) => self.fail("an object is expected"),
            (nth, from_end) => Ok((nth.unwrap_or(1), from_end)),
        }
    }

    fn class_name(&mut self) -> Option<Class> {
        let class = match self.peek() {
            Tok::Symbol("[") if self.peek_at(1) == &Tok::Symbol("]") => {
                self.next();
                Some(Class::Block)
            }
            Tok::Word(word) => Class::parse(word),
            _ => None,
        };
        if class.is_some() {
            self.next();
        }
        class
    }

    fn find_label(&self, name: &str) -> Option<usize> {
        find_in(&self.objects, self.scopes.last()?, name)
    }

    pub(super) fn find_nth(
        &self,
        nth: usize,
        from_end: bool,
        class: Option<Class>,
        container: Option<usize>,
    ) -> Option<usize> {
        let list = match container {
            Some(index) => &self.objects[index].children,
            None => self.scopes.last()?,
        };
        let mut matches = list.iter().copied().filter(|&index| {
            let found = self.objects[index].class;
            found != Class::Place && class.is_none_or(|class| class == found)
        });
        let index = nth.checked_sub(1)?;
        if from_end {
            matches.rev().nth(index)
        } else {
            matches.nth(index)
        }
    }
}

/// Finds the last object with a label, or else the last object that has the
/// label as its text.
fn find_in(objects: &[Object], list: &[usize], name: &str) -> Option<usize> {
    let mut objects = list.iter().rev().map(|&index| (index, &objects[index]));
    objects
        .clone()
        .find(|(_, object)| object.name.as_deref() == Some(name))
        .or_else(|| {
            objects.find(|(_, object)| object.labels.iter().any(|label| label.text == name))
        })
        .map(|(index, _)| index)
}

fn property(object: &Object, name: &str) -> Option<f64> {
    Some(weavon_ast::match_name! { name,
        "wid" | "width" => object.width,
        "ht" | "height" => object.height,
        "rad" | "radius" => object.radius,
        "diameter" => object.radius * 2.0,
        "thickness" => object.thickness,
        "color" => object.color,
        "fill" => object.fill,
        "dashed" => object.dashed,
        "dotted" => object.dotted,
        _ => return None,
    })
}
