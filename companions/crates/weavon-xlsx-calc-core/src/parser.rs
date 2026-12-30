use std::rc::Rc;

use crate::address::CellPos;
use crate::ast::{Ast, Binary, Coord, Node, NodeId, Reference, SheetSel, Unary};
use crate::grid::Grid;
use crate::lexer::{Lexeme, SheetPrefix, Token, tokenize};
use crate::refusal::{Budget, CalcRefusal};
use crate::registry;
use crate::value::{ExcelError, Value};

/// The names that a formula can use.
pub(crate) trait Names {
    fn sheet(&self, name: &str) -> Option<u32>;
    /// Finds a defined name, first in the scope of a sheet and then in the workbook.
    fn defined(&self, scope: Option<u32>, name: &str) -> Option<u32>;
}

const MAX_FORMULA: usize = 8_192;
const MAX_ARGUMENTS: usize = 255;

/// How strongly an operator holds its operands. Excel applies a sign before `^`.
mod power {
    pub(super) const COMPARE: u8 = 1;
    pub(super) const CONCAT: u8 = 2;
    pub(super) const SUM: u8 = 3;
    pub(super) const PRODUCT: u8 = 4;
    pub(super) const POWER: u8 = 5;
    pub(super) const PERCENT: u8 = 6;
    pub(super) const SIGN: u8 = 7;
    pub(super) const UNION: u8 = 8;
    pub(super) const INTERSECT: u8 = 9;
    pub(super) const RANGE: u8 = 10;
}

fn binary_operator(symbol: &str) -> Option<(Binary, u8)> {
    Some(match symbol {
        "=" => (Binary::Equal, power::COMPARE),
        "<>" => (Binary::NotEqual, power::COMPARE),
        "<" => (Binary::Less, power::COMPARE),
        "<=" => (Binary::LessEqual, power::COMPARE),
        ">" => (Binary::Greater, power::COMPARE),
        ">=" => (Binary::GreaterEqual, power::COMPARE),
        "&" => (Binary::Concat, power::CONCAT),
        "+" => (Binary::Add, power::SUM),
        "-" => (Binary::Subtract, power::SUM),
        "*" => (Binary::Multiply, power::PRODUCT),
        "/" => (Binary::Divide, power::PRODUCT),
        "^" => (Binary::Power, power::POWER),
        "," => (Binary::Union, power::UNION),
        ":" => (Binary::Range, power::RANGE),
        _ => return None,
    })
}

/// Parses the text of a formula that stands in `base` on the sheet `scope`.
pub(crate) fn parse(
    source: &str,
    base: CellPos,
    scope: Option<u32>,
    names: &dyn Names,
    max_depth: u32,
) -> Result<Ast, CalcRefusal> {
    let trimmed = source.trim_start();
    let body = trimmed.strip_prefix('=').unwrap_or(trimmed);
    let source_offset = source.len() - body.len();
    if body.len() > MAX_FORMULA {
        let mut units = 0;
        for (at, symbol) in body.char_indices() {
            units += symbol.len_utf16();
            if units > MAX_FORMULA {
                return Err(CalcRefusal::Malformed {
                    offset: source_offset + at,
                });
            }
        }
    }
    let lexemes = tokenize(body).map_err(|offset| CalcRefusal::Malformed {
        offset: offset + source_offset,
    })?;
    let mut parser = Parser {
        lexemes,
        at: 0,
        base,
        scope,
        names,
        ast: Ast::default(),
        parenthesized: None,
        depth: 0,
        max_depth,
        source_offset,
    };
    let root = parser.expression(0, true)?;
    if *parser.peek() != Token::End {
        return Err(parser.malformed());
    }
    parser.ast.root = root;
    let additive = Node::is_additive(parser.ast.node(root));
    parser.ast.snaps = additive && parser.parenthesized != Some(root);
    Ok(parser.ast)
}

struct Parser<'n> {
    lexemes: Vec<Lexeme>,
    at: usize,
    base: CellPos,
    scope: Option<u32>,
    names: &'n dyn Names,
    ast: Ast,
    /// The node of the last pair of parentheses.
    parenthesized: Option<NodeId>,
    depth: u32,
    max_depth: u32,
    source_offset: usize,
}

type Parsed = Result<NodeId, CalcRefusal>;

impl Parser<'_> {
    fn peek(&self) -> &Token {
        self.lexemes
            .get(self.at)
            .map_or(&Token::End, |lexeme| &lexeme.token)
    }

    fn advance(&mut self) -> Token {
        let token = self.peek().clone();
        self.at += 1;
        token
    }

    fn at_symbol(&self, symbol: &str) -> bool {
        matches!(self.peek(), Token::Symbol(found) if *found == symbol)
    }

    fn eat(&mut self, symbol: &str) -> bool {
        let found = self.at_symbol(symbol);
        self.at += usize::from(found);
        found
    }

    fn require_symbol(&mut self, symbol: &str) -> Result<(), CalcRefusal> {
        if self.eat(symbol) {
            Ok(())
        } else {
            Err(self.malformed())
        }
    }

    fn malformed(&self) -> CalcRefusal {
        let last = self.lexemes.last();
        let offset = self.lexemes.get(self.at).or(last);
        CalcRefusal::Malformed {
            offset: offset.map_or(0, |lexeme| lexeme.offset) + self.source_offset,
        }
    }

    fn push(&mut self, node: Node) -> Parsed {
        self.ast.nodes.push(node);
        Ok(self.ast.nodes.len() as NodeId - 1)
    }

    fn refused(&mut self, refusal: CalcRefusal) -> Parsed {
        self.push(Node::Refused(Rc::new(refusal)))
    }

    /// Parses operators that hold their operands at least as strongly as `minimum`.
    fn expression(&mut self, minimum: u8, unions: bool) -> Parsed {
        self.depth += 1;
        if self.depth > self.max_depth {
            return Err(CalcRefusal::BudgetExhausted(Budget::Depth));
        }
        let mut left = self.prefix(unions)?;
        loop {
            if self.eat("#") {
                left = self.refused(CalcRefusal::UnsupportedFunction {
                    name: "ANCHORARRAY".into(),
                })?;
                continue;
            }
            if self.at_symbol("%") {
                if minimum > power::PERCENT {
                    break;
                }
                self.at += 1;
                left = self.push(Node::Unary(Unary::Percent, left))?;
                continue;
            }
            let (operator, strength, length) = match self.peek() {
                Token::Symbol(",") if !unions => break,
                Token::Symbol(symbol) => match binary_operator(symbol) {
                    Some((operator, strength)) => (operator, strength, 1),
                    None if self.starts_intersection() => (Binary::Intersect, power::INTERSECT, 0),
                    None => break,
                },
                _ if self.starts_intersection() => (Binary::Intersect, power::INTERSECT, 0),
                _ => break,
            };
            if strength < minimum {
                break;
            }
            self.at += length;
            let right = self.expression(strength + 1, unions)?;
            left = self.combine(operator, left, right)?;
        }
        self.depth -= 1;
        Ok(left)
    }

    /// A space between two references is an operator.
    fn starts_intersection(&self) -> bool {
        self.lexemes.get(self.at).is_some_and(|lexeme| {
            lexeme.space_before
                && matches!(
                    lexeme.token,
                    Token::Range(..)
                        | Token::Sheet(_)
                        | Token::Name(_)
                        | Token::Function(_)
                        | Token::Structured { .. }
                        | Token::Symbol("(")
                )
        })
    }

    /// Joins `A1` and `B2` into one reference. Other operators become a node.
    fn combine(&mut self, operator: Binary, left: NodeId, right: NodeId) -> Parsed {
        if operator == Binary::Range
            && let (Node::Reference(first), Node::Reference(last)) =
                (self.ast.node(left), self.ast.node(right))
        {
            let joined = Reference {
                sheet: first.sheet,
                first: first.first,
                last: last.first,
            };
            let plain = matches!(last.sheet, SheetSel::Own);
            if plain && self.is_corner(left) && self.is_corner(right) {
                return self.push(Node::Reference(joined));
            }
        }
        self.push(Node::Binary(operator, left, right))
    }

    /// Whether the token before the node was a single cell.
    fn is_corner(&self, id: NodeId) -> bool {
        match self.ast.node(id) {
            Node::Reference(reference) => {
                reference.first.resolve(self.base) == reference.last.resolve(self.base)
            }
            _ => false,
        }
    }

    fn prefix(&mut self, unions: bool) -> Parsed {
        let sign = match self.peek() {
            Token::Symbol("+") => Unary::Plus,
            Token::Symbol("-") => Unary::Minus,
            Token::Symbol("@") => {
                self.at += 1;
                self.expression(power::SIGN, unions)?;
                return self.refused(CalcRefusal::UnsupportedFunction {
                    name: "SINGLE".into(),
                });
            }
            _ => return self.primary(),
        };
        let arithmetic =
            |token: &Token| matches!(token, Token::Symbol("+" | "-" | "*" | "/" | "^"));
        let after_arithmetic = self.at > 0 && arithmetic(&self.lexemes[self.at - 1].token);
        self.at += 1;
        let operand = self.expression(power::SIGN, unions)?;
        if sign == Unary::Plus {
            if after_arithmetic || arithmetic(self.peek()) || self.at_symbol("%") {
                return Ok(operand);
            }
            if self.may_return_text(operand) {
                return self.refused(CalcRefusal::UnaryPlusOnText);
            }
        }
        self.push(Node::Unary(sign, operand))
    }

    /// A single cell needs a value check at evaluation. The adapter refuses
    /// other possible text sources even when a branch returns a number.
    fn may_return_text(&self, id: NodeId) -> bool {
        match self.ast.node(id) {
            Node::Text(_) | Node::Name(_) => true,
            Node::Reference(_) => !self.is_corner(id),
            Node::Binary(
                Binary::Concat | Binary::Range | Binary::Union | Binary::Intersect,
                ..,
            ) => true,
            Node::Call {
                function,
                first,
                count,
            } => {
                let Some(function) = registry::get(*function) else {
                    return false;
                };
                let arguments = self.ast.call_arguments(*first, *count);
                let from = match function.name {
                    "CHOOSE" | "IF" | "SWITCH" => 1,
                    "IFERROR" | "IFNA" | "IFS" => 0,
                    "ADDRESS" | "CELL" | "CHAR" | "CLEAN" | "CONCAT" | "CONCATENATE" | "FILTER"
                    | "FIXED" | "FORMULATEXT" | "HLOOKUP" | "HYPERLINK" | "INDEX" | "LEFT"
                    | "LEFTB" | "LOOKUP" | "LOWER" | "MID" | "MIDB" | "PROPER" | "REPLACE"
                    | "REPLACEB" | "REPT" | "RIGHT" | "RIGHTB" | "SUBSTITUTE" | "T" | "TEXT"
                    | "TEXTAFTER" | "TEXTBEFORE" | "TEXTJOIN" | "TRANSPOSE" | "TRIM" | "UPPER"
                    | "VLOOKUP" | "XLOOKUP" => return true,
                    _ => return false,
                };
                arguments
                    .iter()
                    .skip(from)
                    .any(|arg| self.may_return_text(*arg))
            }
            _ => false,
        }
    }

    fn primary(&mut self) -> Parsed {
        let malformed = self.malformed();
        match self.advance() {
            Token::Number(number) => self.push(Node::Number(number)),
            Token::Text(text) => self.push(Node::Text(text.into())),
            Token::Error(error) => self.error(error),
            Token::Range(first, last) => self.push(Node::Reference(Reference {
                sheet: SheetSel::Own,
                first: Coord::new(first, self.base),
                last: Coord::new(last, self.base),
            })),
            Token::Name(name) => self.name(name),
            Token::Sheet(prefix) => self.sheet_reference(prefix),
            Token::Structured { table, specifier } => {
                let text = format!("{table}[{specifier}]");
                self.refused(CalcRefusal::StructuredReference { text })
            }
            Token::Function(name) => self.call(&name),
            Token::Symbol("(") => {
                let inner = self.expression(0, true)?;
                self.require_symbol(")")?;
                self.parenthesized = Some(inner);
                Ok(inner)
            }
            Token::Symbol("{") => self.array(),
            Token::Symbol(_) | Token::End => Err(malformed),
        }
    }

    /// A deleted reference such as `#REF!$A$1` differs from the error value `#REF!`.
    fn error(&mut self, error: ExcelError) -> Parsed {
        if error == ExcelError::Ref {
            let joined = self.lexemes.get(self.at).is_some_and(|lexeme| {
                !lexeme.space_before && matches!(lexeme.token, Token::Range(..) | Token::Name(_))
            });
            if joined {
                self.at += 1;
                return self.refused(CalcRefusal::SheetQualifiedError);
            }
        }
        self.push(Node::Error(error))
    }

    fn name(&mut self, name: String) -> Parsed {
        if name.eq_ignore_ascii_case("TRUE") || name.eq_ignore_ascii_case("FALSE") {
            return self.push(Node::Bool(name.len() == 4));
        }
        if self.at_symbol(":")
            && let Some(Token::Sheet(SheetPrefix::One(last))) =
                self.lexemes.get(self.at + 1).map(|lexeme| &lexeme.token)
        {
            let prefix = SheetPrefix::Span(name, last.clone());
            self.at += 2;
            return self.sheet_reference(prefix);
        }
        self.defined_name(self.scope, &name)
    }

    fn defined_name(&mut self, scope: Option<u32>, name: &str) -> Parsed {
        self.push(Node::Name(self.names.defined(scope, name)))
    }

    fn sheet_reference(&mut self, prefix: SheetPrefix) -> Parsed {
        let sheets = match &prefix {
            SheetPrefix::External => None,
            SheetPrefix::One(name) => self.names.sheet(name).map(|id| (id, id)),
            SheetPrefix::Span(first, last) => self
                .names
                .sheet(first)
                .zip(self.names.sheet(last))
                .map(|(a, b)| (a.min(b), a.max(b))),
        };
        let malformed = self.malformed();
        let target = self.advance();
        if !matches!(target, Token::Range(..) | Token::Name(_) | Token::Error(_)) {
            return Err(malformed);
        }
        if prefix == SheetPrefix::External {
            return self.refused(CalcRefusal::ExternalReference);
        }
        match (target, sheets) {
            (Token::Error(ExcelError::Ref), _) => self.refused(CalcRefusal::SheetQualifiedError),
            (_, None) => self.push(Node::Error(ExcelError::Ref)),
            (Token::Range(first, last), Some((from, to))) => {
                self.push(Node::Reference(Reference {
                    sheet: SheetSel::Span(from, to),
                    first: Coord::new(first, self.base),
                    last: Coord::new(last, self.base),
                }))
            }
            (Token::Name(name), Some((sheet, _))) => self.defined_name(Some(sheet), &name),
            _ => Err(malformed),
        }
    }

    fn call(&mut self, written: &str) -> Parsed {
        let offset = self.at - 1;
        let mut arguments = Vec::new();
        if !self.eat(")") {
            loop {
                arguments.push(if self.at_symbol(",") || self.at_symbol(")") {
                    self.push(Node::Missing)?
                } else {
                    self.expression(0, false)?
                });
                if self.eat(")") {
                    break;
                }
                self.require_symbol(",")?;
            }
        }
        let name = registry::plain_name(written).to_ascii_uppercase();
        let Some((function, definition)) = registry::find(&name) else {
            return self.refused(CalcRefusal::UnsupportedFunction { name });
        };
        let accepted = usize::from(definition.min)..=usize::from(definition.max);
        if !accepted.contains(&arguments.len()) || arguments.len() > MAX_ARGUMENTS {
            self.at = offset;
            return Err(self.malformed());
        }
        if definition.name == "INDIRECT"
            && let Some(reason) = self.indirect_refusal(&arguments)
        {
            return self.refused(reason);
        }
        self.ast.subtotal |= matches!(definition.name, "SUBTOTAL" | "AGGREGATE");
        let first = self.ast.arguments.len() as u32;
        self.ast.arguments.extend_from_slice(&arguments);
        self.push(Node::Call {
            function,
            first,
            count: arguments.len() as u16,
        })
    }

    fn indirect_refusal(&self, arguments: &[NodeId]) -> Option<CalcRefusal> {
        if let Some(style) = arguments.get(1) {
            let a1 = match self.ast.node(*style) {
                Node::Bool(value) => *value,
                Node::Number(value) => *value != 0.0,
                Node::Call { function, .. } => {
                    registry::get(*function).is_some_and(|f| f.name == "TRUE")
                }
                _ => false,
            };
            if !a1 {
                return Some(CalcRefusal::R1c1Reference);
            }
        }
        let Node::Text(text) = self.ast.node(*arguments.first()?) else {
            return None;
        };
        tokenize(text)
            .ok()?
            .into_iter()
            .find_map(|part| match part.token {
                Token::Sheet(SheetPrefix::External) => Some(CalcRefusal::ExternalReference),
                Token::Structured { table, specifier } => Some(CalcRefusal::StructuredReference {
                    text: format!("{table}[{specifier}]"),
                }),
                _ => None,
            })
    }

    fn array(&mut self) -> Parsed {
        let mut rows = vec![Vec::new()];
        loop {
            let value = self.array_item()?;
            if let Some(row) = rows.last_mut() {
                row.push(value);
            }
            match self.advance() {
                Token::Symbol(",") => {}
                Token::Symbol(";") => rows.push(Vec::new()),
                Token::Symbol("}") => break,
                _ => {
                    self.at -= 1;
                    return Err(self.malformed());
                }
            }
        }
        match Grid::from_rows(rows) {
            Some(grid) => self.push(Node::Array(Rc::new(grid))),
            None => Err(self.malformed()),
        }
    }

    fn array_item(&mut self) -> Result<Value, CalcRefusal> {
        let negative = self.at_symbol("-");
        if negative || self.at_symbol("+") {
            self.at += 1;
            if !matches!(self.peek(), Token::Number(_)) {
                return Err(self.malformed());
            }
        }
        let malformed = self.malformed();
        Ok(match self.advance() {
            Token::Number(number) => Value::Number(if negative { -number } else { number }),
            Token::Text(text) => Value::Text(text),
            Token::Error(error) => Value::Error(error),
            Token::Name(name) if name.eq_ignore_ascii_case("TRUE") => Value::Bool(true),
            Token::Name(name) if name.eq_ignore_ascii_case("FALSE") => Value::Bool(false),
            _ => return Err(malformed),
        })
    }
}
