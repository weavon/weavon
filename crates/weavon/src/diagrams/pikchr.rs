//! The renderer of Pikchr, a small language for line drawings.
//!
//! The source is a list of statements. Each statement reads the objects
//! before it, so one pass over the tokens gives the place of each object.
//! `lex` reads the tokens and expands the macros, `value` reads the numbers
//! and the positions, `attribute` reads the parts of one object and gives it
//! a place, `shape` has the sizes and the anchor points of the objects, and
//! `draw` writes the SVG.

mod attribute;
mod draw;
mod lex;
mod shape;
mod value;

use std::collections::HashMap;

use super::budget::Budget;
use super::error::ParseError;
use super::graph::Limits;
use super::theme::Theme;
use attribute::{MAX_THICKNESS, Path, Place};
use lex::{Parsed, Tok, Token};
use shape::{Class, Direction, Metrics, Object, Point, add, sub};
use value::{DEFAULT_INK, Value};

const MAX_BLOCK_DEPTH: usize = 16;
/// The largest number of points in all paths.
const MAX_POINTS: usize = 1 << 16;
/// The largest difference of two equal numbers in an `assert`.
const EQUAL: f64 = 1e-5;

/// The radius of the corners of a spline without a radius.
const SPLINE_RADIUS: f64 = 1000.0;

/// The variables that have a value at the start.
const VARIABLES: [(&str, f64); 41] = [
    ("arcrad", 0.25),
    ("arrowht", 0.08),
    ("arrowwid", 0.06),
    ("bottommargin", 0.0),
    ("boxht", 0.5),
    ("boxrad", 0.0),
    ("boxwid", 0.75),
    ("charht", CHAR_HEIGHT),
    ("charwid", CHAR_WIDTH),
    ("circlerad", 0.25),
    ("color", DEFAULT_INK),
    ("cylht", 0.5),
    ("cylrad", 0.075),
    ("cylwid", 0.75),
    ("dashwid", 0.05),
    ("diamondht", 0.75),
    ("diamondwid", 1.0),
    ("dotrad", 0.015),
    ("ellipseht", 0.5),
    ("ellipsewid", 0.75),
    ("fileht", 0.75),
    ("filerad", 0.15),
    ("filewid", 0.5),
    ("fill", -1.0),
    ("fontscale", 1.0),
    ("leftmargin", 0.0),
    ("lineht", 0.5),
    ("linerad", 0.0),
    ("linewid", 0.5),
    ("margin", 0.0),
    ("moveht", 0.5),
    ("movewid", 0.5),
    ("ovalht", 0.5),
    ("ovalwid", 1.0),
    ("rightmargin", 0.0),
    ("scale", 1.0),
    ("textht", 0.5),
    ("textwid", 0.75),
    ("thickness", 0.015),
    ("topmargin", 0.0),
    ("arrowhead", 2.0),
];
/// The default of the variable `charht`.
const CHAR_HEIGHT: f64 = 0.14;
/// The default of the variable `charwid`.
const CHAR_WIDTH: f64 = 0.08;

pub(super) fn render_pikchr(
    source: &str,
    limits: Limits,
    ids: &str,
    theme: &Theme,
    budget: &Budget,
) -> crate::StrResult<String> {
    let mut parser = Parser {
        tokens: lex::tokens(source, budget)?,
        at: 0,
        variables: VARIABLES
            .iter()
            .map(|&(name, value)| (name.to_owned(), value))
            .collect(),
        objects: Vec::new(),
        scopes: vec![Vec::new()],
        direction: Direction::Right,
        current: None,
        depth: 0,
        counts: (0, 0),
        points: 0,
        limits,
        budget,
    };
    parser.statements()?;
    draw::draw(&parser, ids, *theme)
}

struct Parser<'a> {
    tokens: Vec<Token>,
    at: usize,
    variables: HashMap<String, f64>,
    /// All objects, with the objects of a block before the block.
    objects: Vec<Object>,
    /// The objects of the drawing and of each open block.
    scopes: Vec<Vec<usize>>,
    direction: Direction,
    /// The object of the statement that the parser reads.
    current: Option<usize>,
    /// The number of open values.
    depth: usize,
    /// The number of block objects and of line objects.
    counts: (usize, usize),
    /// The number of points in the paths that the parser made or copied.
    points: usize,
    limits: Limits,
    budget: &'a Budget,
}

impl Parser<'_> {
    fn peek(&self) -> &Tok {
        self.peek_at(0)
    }

    fn peek_at(&self, offset: usize) -> &Tok {
        self.tokens
            .get(self.at + offset)
            .map_or(&Tok::End, |token| &token.tok)
    }

    fn next(&mut self) {
        self.at += 1;
    }

    fn take(&mut self, tok: &Tok) -> bool {
        let found = self.peek() == tok;
        if found {
            self.next();
        }
        found
    }

    fn take_symbol(&mut self, symbol: &str) -> bool {
        let found = matches!(self.peek(), Tok::Symbol(found) if *found == symbol);
        if found {
            self.next();
        }
        found
    }

    fn take_word(&mut self, word: &str) -> bool {
        let found = matches!(self.peek(), Tok::Word(found) if found == word);
        if found {
            self.next();
        }
        found
    }

    fn expect_symbol(&mut self, symbol: &str, message: &str) -> Parsed<()> {
        if self.take_symbol(symbol) {
            Ok(())
        } else {
            self.fail(message)
        }
    }

    fn expect_word(&mut self, word: &str) -> Parsed<()> {
        if self.take_word(word) {
            Ok(())
        } else {
            self.fail(&weavon_ast::join_text!("the word '", word, "' is expected"))
        }
    }

    /// An error at the line of the next token.
    fn fail<T>(&self, message: &str) -> Parsed<T> {
        let line = self
            .tokens
            .get(self.at)
            .or(self.tokens.last())
            .map_or(1, |token| token.line);
        Err(ParseError::syntax(line, message))
    }

    fn variable(&self, name: &str) -> f64 {
        self.variables.get(name).copied().unwrap_or(0.0)
    }

    fn metrics(&self) -> Metrics {
        Metrics {
            pixels: shape::PIXELS * self.variable("scale").max(1e-6),
            font: self.variable("fontscale").clamp(0.1, 10.0),
            wide: self.variable("charwid").max(0.0) / CHAR_WIDTH,
            high: self.variable("charht").max(0.0) / CHAR_HEIGHT,
        }
    }

    /// Reads statements up to the end of the source or of the block.
    fn statements(&mut self) -> Parsed<()> {
        while self.at < self.tokens.len() {
            self.budget.step()?;
            if self.take(&Tok::End) {
                continue;
            }
            if self.peek() == &Tok::Symbol("]") {
                if self.scopes.len() > 1 {
                    return Ok(());
                }
                return self.fail("a ']' has no '['");
            }
            self.statement()?;
            if !matches!(self.peek(), Tok::End | Tok::Symbol("]")) {
                return self.fail("this attribute is not known or not possible here");
            }
        }
        if self.scopes.len() > 1 {
            return self.fail("a '[' has no ']'");
        }
        Ok(())
    }

    fn statement(&mut self) -> Parsed<()> {
        if let Tok::Label(name) = self.peek().clone() {
            self.next();
            self.expect_symbol(":", "a label must have a colon after it")?;
            return self.labelled(name);
        }
        if let Tok::Word(word) = self.peek().clone() {
            if let Tok::Symbol(operator @ ("=" | "+=" | "-=" | "*=" | "/=")) = *self.peek_at(1) {
                self.next();
                self.next();
                return self.assignment(word, operator);
            }
            match word.as_str() {
                "print" => return self.print(),
                "assert" => return self.assertion(),
                _ => {}
            }
            if let Some(direction) = Direction::parse(&word) {
                self.next();
                self.turn(direction);
                return Ok(());
            }
        }
        self.definition(None)
    }

    /// Changes the direction of the next objects.
    fn turn(&mut self, direction: Direction) {
        self.direction = direction;
        if let Some(last) = self.last_object()
            && !self.objects[last].class.is_line()
        {
            self.objects[last].exit = direction;
        }
    }

    /// The object before the statement.
    fn last_object(&self) -> Option<usize> {
        let mut objects = self.scopes.last()?.iter().rev().copied();
        objects.find(|&index| self.objects[index].class != Class::Place)
    }

    fn labelled(&mut self, name: String) -> Parsed<()> {
        let starts_object = match self.peek() {
            Tok::Word(word) => Class::parse(word).is_some(),
            Tok::Text(_) | Tok::Symbol("[") => true,
            _ => false,
        };
        if starts_object {
            return self.definition(Some(name));
        }
        let mut place = Object::new(Class::Place, self.direction);
        place.center = self.position()?;
        place.name = Some(name);
        self.count(Class::Dot)?;
        self.keep(self.objects.len());
        self.objects.push(place);
        Ok(())
    }

    fn assignment(&mut self, name: String, operator: &str) -> Parsed<()> {
        let value = self.number()?;
        let old = self.variables.get(&name).copied();
        let Some(old) = old.or((operator == "=").then_some(0.0)) else {
            return self.fail(&weavon_ast::join_text!(
                "the name '",
                name,
                "' has no value"
            ));
        };
        let value = match operator {
            "=" => value,
            "+=" => old + value,
            "-=" => old - value,
            "*=" => old * value,
            _ if value == 0.0 => return self.fail("a division by zero is not possible"),
            _ => old / value,
        };
        let value = self.finite(value)?;
        self.variables.insert(name, value);
        Ok(())
    }

    /// Reads a `print` statement. A drawing has no place for its text.
    fn print(&mut self) -> Parsed<()> {
        self.next();
        loop {
            if matches!(self.peek(), Tok::Text(_)) {
                self.next();
            } else {
                self.value()?;
            }
            if !self.take_symbol(",") {
                return Ok(());
            }
        }
    }

    fn assertion(&mut self) -> Parsed<()> {
        self.next();
        self.expect_symbol("(", "'assert' must have its values in parentheses")?;
        let first = self.value()?;
        self.expect_symbol("==", "'assert' must have a '=='")?;
        let second = self.value()?;
        let near = |a: f64, b: f64| (a - b).abs() <= EQUAL;
        let equal = match (first, second) {
            (Value::Number(a), Value::Number(b)) => near(a, b),
            (Value::Position(a), Value::Position(b)) => near(a.0, b.0) && near(a.1, b.1),
            _ => false,
        };
        if !equal {
            return self.fail("the two values of the 'assert' are not equal");
        }
        self.expect_symbol(")", "a closing parenthesis is missing")
    }

    fn count(&mut self, class: Class) -> Parsed<()> {
        let (count, limit, name) = if class.is_line() {
            self.counts.1 += 1;
            (
                self.counts.1,
                self.limits.max_edges,
                "lines (the edge limit)",
            )
        } else {
            self.counts.0 += 1;
            (
                self.counts.0,
                self.limits.max_nodes,
                "objects (the node limit)",
            )
        };
        if count > limit {
            return self.fail(&weavon_ast::join_text!(
                "the drawing has more than ",
                limit,
                " ",
                name
            ));
        }
        Ok(())
    }

    fn count_points(&mut self, count: usize) -> Parsed<()> {
        self.points += count;
        if self.points > MAX_POINTS {
            return self.fail(&weavon_ast::join_text!(
                "the lines have more than ",
                MAX_POINTS,
                " points (the point limit)"
            ));
        }
        Ok(())
    }

    /// Adds an object to the open block.
    fn keep(&mut self, index: usize) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.push(index);
        }
    }

    /// Reads one object with its attributes and gives it a place.
    fn definition(&mut self, name: Option<String>) -> Parsed<()> {
        let mut object = match self.peek().clone() {
            Tok::Text(_) => self.new_object(Class::Text),
            Tok::Symbol("[") => {
                self.next();
                self.block()?
            }
            Tok::Word(word) => {
                let Some(class) = Class::parse(&word) else {
                    return self.fail(&weavon_ast::join_text!(
                        "the object '",
                        word,
                        "' is not known"
                    ));
                };
                self.next();
                self.new_object(class)
            }
            _ => return self.fail("an object is expected"),
        };
        self.count(object.class)?;
        object.name = name;
        let before = self.last_object();
        let index = self.objects.len();
        self.objects.push(object);
        self.current = Some(index);
        let mut path = Path::default();
        let mut place: Option<Place> = None;
        while !matches!(self.peek(), Tok::End | Tok::Symbol("]")) {
            self.budget.step()?;
            if !self.attribute(index, &mut path, &mut place)? {
                return self.fail("this attribute is not known or not possible here");
            }
        }
        self.current = None;
        if self.objects[index].class.is_line() {
            self.finish_line(index, path, before)?;
        } else {
            self.finish_block(index, place, before);
        }
        self.keep(index);
        Ok(())
    }

    /// Reads the statements of a block and gives the box around them.
    fn block(&mut self) -> Parsed<Object> {
        if self.scopes.len() > MAX_BLOCK_DEPTH {
            return self.fail(&weavon_ast::join_text!(
                "more than ",
                MAX_BLOCK_DEPTH,
                " blocks are inside each other (the nesting limit)"
            ));
        }
        let enter = self.direction;
        self.scopes.push(Vec::new());
        self.statements()?;
        self.expect_symbol("]", "a '[' has no ']'")?;
        let children = self.scopes.pop().unwrap_or_default();
        let mut block = Object::new(Class::Block, enter);
        block.exit = self.direction;
        let (low, high) = self.bounds(&children);
        block.center = shape::between(0.5, low, high);
        (block.width, block.height) = sub(high, low);
        block.children = children;
        Ok(block)
    }

    fn bounds(&self, objects: &[usize]) -> (Point, Point) {
        let mut bounds: Option<(Point, Point)> = None;
        for &index in objects {
            let object = &self.objects[index];
            if object.class == Class::Place {
                continue;
            }
            let half = (object.width / 2.0, object.height / 2.0);
            let (low, high) = (sub(object.center, half), add(object.center, half));
            bounds = Some(match bounds {
                None => (low, high),
                Some((a, b)) => (
                    (a.0.min(low.0), a.1.min(low.1)),
                    (b.0.max(high.0), b.1.max(high.1)),
                ),
            });
        }
        bounds.unwrap_or_default()
    }

    /// An object with the default values of its class. A negative size counts
    /// as zero.
    fn new_object(&self, class: Class) -> Object {
        let value = |name| self.variable(name);
        let mut object = Object::new(class, self.direction);
        let (width, height, radius) = match class {
            Class::Arrow | Class::Line => (value("linewid"), value("lineht"), value("linerad")),
            // The radius of an arc without a radius comes from its ends, and
            // a spline has the largest radius that each corner permits.
            Class::Arc => (value("linewid"), value("lineht"), 0.0),
            Class::Spline => (value("linewid"), value("lineht"), SPLINE_RADIUS),
            Class::Move => (value("movewid"), value("moveht"), 0.0),
            Class::Box => (value("boxwid"), value("boxht"), value("boxrad")),
            Class::Circle => {
                let radius = value("circlerad");
                (2.0 * radius, 2.0 * radius, radius)
            }
            Class::Dot => {
                let radius = value("dotrad");
                (2.0 * radius, 2.0 * radius, radius)
            }
            Class::Cylinder => (value("cylwid"), value("cylht"), value("cylrad")),
            Class::Diamond => (value("diamondwid"), value("diamondht"), 0.0),
            Class::Ellipse => (value("ellipsewid"), value("ellipseht"), 0.0),
            Class::File => (value("filewid"), value("fileht"), value("filerad")),
            Class::Oval => (value("ovalwid"), value("ovalht"), 0.0),
            Class::Text | Class::Block | Class::Place => (0.0, 0.0, 0.0),
        };
        (object.width, object.height) = (width.max(0.0), height.max(0.0));
        object.radius = radius.max(0.0);
        if class.is_line() {
            object.step = (object.width, object.height);
        }
        object.thickness = value("thickness").clamp(0.0, MAX_THICKNESS);
        object.color = value("color");
        object.fill = value("fill");
        object.invisible = class == Class::Move;
        object
    }
}
