//! Finds each construct of a formula that the engine must not evaluate.

use crate::cell::stored_form;
use crate::functions::{Returns, returns};
use crate::lexer::{Kind, Malformed, Scope, Token, tokens};
use crate::position::{CellPos, Reference};
use crate::refusal::UnevaluatedCause;

/// The deepest level of parentheses that [`classify`] reads. Excel permits 64
/// levels of functions.
const MAX_DEPTH: usize = 128;

/// What the text of a formula says about its evaluation.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Classification {
    /// The constructs that stop the evaluation, in reading order.
    pub causes: Vec<UnevaluatedCause>,
    /// Each unary `+` that stops the evaluation when one of its cells holds
    /// text.
    pub unary_plus: Vec<UnaryPlus>,
    /// The cells that the formula reads.
    pub precedents: Precedents,
}

/// A unary `+` before a reference, where the result does not go to arithmetic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnaryPlus {
    /// The text, for example `+A3`.
    pub operand: String,
    /// The cells that can give the value.
    pub cells: Vec<Reference>,
}

/// The cells that a formula reads.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Precedents {
    /// The ranges that the formula reads, including implicit ranges.
    pub references: Vec<Reference>,
    /// The formula can read cells outside the known ranges. For example,
    /// a defined name or a function can supply a range.
    pub open: bool,
}

impl Classification {
    /// Returns the first reason not to evaluate the formula. `holds_text`
    /// reports whether a cell can hold text.
    pub fn first_cause(&self, holds_text: impl Fn(&Reference) -> bool) -> Option<UnevaluatedCause> {
        self.causes.first().cloned().or_else(|| {
            let plus = self
                .unary_plus
                .iter()
                .find(|plus| plus.cells.iter().any(&holds_text))?;
            Some(UnevaluatedCause::UnaryPlusOnText {
                operand: plus.operand.clone(),
            })
        })
    }
}

/// Reads a formula, with or without its leading `=`.
///
/// ```
/// use weavon_xlsx_adapter::{UnevaluatedCause, classify};
///
/// assert_eq!(classify("=SUM(B2:B9)/COUNT(B2:B9)").causes, []);
/// assert_eq!(
///     classify("=SUM(Sales[Amount])").causes,
///     [UnevaluatedCause::StructuredReference { text: "Sales[Amount]".into() }],
/// );
/// ```
pub fn classify(formula: &str) -> Classification {
    let source = stored_form(formula);
    let mut parser = Parser {
        source,
        tokens: Vec::new(),
        next: 0,
        depth: 0,
        found: Classification::default(),
    };
    if let Err(Malformed { at_byte }) = parser.formula() {
        let before = source.get(..at_byte).unwrap_or(source);
        parser.cause(UnevaluatedCause::Malformed {
            character: before.chars().count() + 2,
        });
    }
    parser.found
}

#[derive(Default)]
struct TextSources {
    may_be_text: bool,
    cells: Vec<Reference>,
}

impl TextSources {
    fn never() -> Self {
        Self::default()
    }

    fn possible() -> Self {
        Self {
            may_be_text: true,
            cells: Vec::new(),
        }
    }

    fn join(sources: impl IntoIterator<Item = Self>) -> Self {
        sources.into_iter().fold(Self::never(), |mut all, one| {
            all.may_be_text |= one.may_be_text;
            all.cells.extend(one.cells);
            all
        })
    }
}

struct Argument {
    sources: TextSources,
    kind: ArgumentKind,
}

enum ArgumentKind {
    Missing,
    True,
    Text(String),
    Reference(usize),
    Other,
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    next: usize,
    depth: usize,
    found: Classification,
}

type Parsed<T> = Result<T, Malformed>;

impl Parser<'_> {
    fn formula(&mut self) -> Parsed<()> {
        self.tokens = tokens(self.source)?;
        self.expression()?;
        match self.peek() {
            None => Ok(()),
            Some(_) => Err(self.unexpected()),
        }
    }

    fn peek(&self) -> Option<&Kind> {
        self.tokens.get(self.next).map(|token| &token.kind)
    }

    fn peek_adjacent(&self) -> Option<&Kind> {
        self.tokens
            .get(self.next)
            .filter(|token| !token.after_space)
            .map(|token| &token.kind)
    }

    fn eat(&mut self, kind: &Kind) -> bool {
        let found = self.peek() == Some(kind);
        self.next += usize::from(found);
        found
    }

    fn unexpected(&self) -> Malformed {
        let token = self.tokens.get(self.next);
        Malformed {
            at_byte: token.map_or(self.source.len(), |token| token.start),
        }
    }

    fn text_from(&self, first: usize) -> String {
        let start = self.tokens.get(first).map(|token| token.start);
        let end = self.tokens.get(self.next - 1).map(|token| token.end);
        start
            .zip(end)
            .and_then(|(start, end)| self.source.get(start..end))
            .unwrap_or_default()
            .to_owned()
    }

    fn cause(&mut self, cause: UnevaluatedCause) {
        self.cause_at(self.found.causes.len(), cause);
    }

    fn cause_at(&mut self, index: usize, cause: UnevaluatedCause) {
        if !self.found.causes.contains(&cause) {
            self.found.causes.insert(index, cause);
        }
    }

    fn nested<T>(&mut self, read: impl FnOnce(&mut Self) -> Parsed<T>) -> Parsed<T> {
        if self.depth == MAX_DEPTH {
            return Err(self.unexpected());
        }
        self.depth += 1;
        let result = read(self);
        self.depth -= 1;
        result
    }

    /// Arithmetic binds tighter than `&` and the comparisons. So a unary `+`
    /// with an arithmetic operator on either side gives its result to
    /// arithmetic, which converts text in the same way with or without the `+`.
    #[inline(never)]
    fn expression(&mut self) -> Parsed<TextSources> {
        let mut after_arithmetic = false;
        let (mut concats, mut compares, mut calculates) = (false, false, false);
        loop {
            let first = self.next;
            let (mut plus, mut minus) = (false, false);
            loop {
                if self.eat(&Kind::Plus) {
                    plus = true;
                } else if self.eat(&Kind::Minus) {
                    minus = true;
                } else {
                    break;
                }
            }
            let sources = self.operand()?;
            let percent = self.peek() == Some(&Kind::Percent);
            while self.eat(&Kind::Percent) {}
            let before_arithmetic = matches!(
                self.peek(),
                Some(Kind::Plus | Kind::Minus | Kind::Arithmetic)
            );
            let to_arithmetic = minus || percent || after_arithmetic || before_arithmetic;
            if plus && !to_arithmetic {
                self.unary_plus(first, &sources);
            }
            calculates |= to_arithmetic;
            match self.peek() {
                Some(Kind::Plus | Kind::Minus | Kind::Arithmetic) => {}
                Some(Kind::Concat) => concats = true,
                Some(Kind::Compare) => compares = true,
                _ => {
                    return Ok(if compares {
                        TextSources::never()
                    } else if concats {
                        TextSources::possible()
                    } else if calculates {
                        TextSources::never()
                    } else {
                        sources
                    });
                }
            }
            after_arithmetic = before_arithmetic;
            self.next += 1;
        }
    }

    #[inline(never)]
    fn unary_plus(&mut self, first: usize, sources: &TextSources) {
        let operand = self.text_from(first);
        let is_range = |cell: &Reference| cell.single_cell().is_none();
        if sources.may_be_text || sources.cells.iter().any(is_range) {
            self.cause(UnevaluatedCause::UnaryPlusOnText { operand });
        } else if !sources.cells.is_empty() {
            self.found.unary_plus.push(UnaryPlus {
                operand,
                cells: sources.cells.clone(),
            });
        }
    }

    fn operand(&mut self) -> Parsed<TextSources> {
        let mut sources = self.atom()?;
        loop {
            if self.eat(&Kind::Colon) {
                self.atom()?;
                self.found.precedents.open = true;
            } else if self.peek_adjacent() == Some(&Kind::Spill) {
                self.next += 1;
                self.unsupported("ANCHORARRAY");
                continue;
            } else if self.starts_operand() && self.peek_adjacent().is_none() {
                self.atom()?;
            } else {
                return Ok(sources);
            }
            sources = TextSources::possible();
        }
    }

    fn starts_operand(&self) -> bool {
        matches!(
            self.peek(),
            Some(
                Kind::RefError
                    | Kind::Area(..)
                    | Kind::Scope(_)
                    | Kind::Structured
                    | Kind::Name
                    | Kind::Function(_)
                    | Kind::Open
            )
        )
    }

    fn unsupported(&mut self, name: &str) {
        self.cause(UnevaluatedCause::UnsupportedFunction { name: name.into() });
    }

    #[inline(never)]
    fn atom(&mut self) -> Parsed<TextSources> {
        while self.eat(&Kind::At) {
            self.unsupported("SINGLE");
        }
        let first = self.next;
        let Some(kind) = self.peek().cloned() else {
            return Err(self.unexpected());
        };
        self.next += 1;
        Ok(match kind {
            Kind::Number { .. } | Kind::Bool(_) | Kind::Error => TextSources::never(),
            Kind::Text(_) => TextSources::possible(),
            Kind::RefError => {
                if matches!(self.peek_adjacent(), Some(Kind::Area(..) | Kind::Name)) {
                    self.next += 1;
                    self.sheet_error(first);
                }
                TextSources::never()
            }
            Kind::Area(from, to) => self.reference(None, from, to),
            Kind::Scope(scope) => self.scoped(first, scope)?,
            Kind::Structured => self.structured(first),
            Kind::Name => self.name(),
            Kind::Function(name) => self.nested(|parser| parser.call(name))?,
            Kind::Open => self.nested(Self::group_or_union)?,
            Kind::OpenBrace => self.array_constant()?,
            _ => {
                self.next = first;
                return Err(self.unexpected());
            }
        })
    }

    fn reference(&mut self, sheet: Option<String>, first: CellPos, last: CellPos) -> TextSources {
        let reference = Reference { sheet, first, last };
        self.found.precedents.references.push(reference.clone());
        TextSources {
            may_be_text: false,
            cells: vec![reference],
        }
    }

    fn name(&mut self) -> TextSources {
        self.found.precedents.open = true;
        TextSources::possible()
    }

    fn structured(&mut self, first: usize) -> TextSources {
        let text = self.text_from(first);
        self.cause(UnevaluatedCause::StructuredReference { text });
        TextSources::never()
    }

    fn sheet_error(&mut self, first: usize) {
        let text = self.text_from(first);
        self.cause(UnevaluatedCause::SheetQualifiedError { text });
    }

    #[inline(never)]
    fn scoped(&mut self, first: usize, scope: Scope) -> Parsed<TextSources> {
        let Some(target) = self.peek_adjacent().cloned() else {
            return Err(self.unexpected());
        };
        let external = scope == Scope::OtherWorkbook;
        if external {
            self.cause(UnevaluatedCause::ExternalWorkbookLink);
        }
        if let Kind::Function(name) = target {
            self.unsupported(&name);
            return self.atom();
        }
        self.next += 1;
        let sources = match (target, scope) {
            (Kind::RefError, _) => {
                self.sheet_error(first);
                TextSources::never()
            }
            (Kind::Structured, _) => self.structured(first),
            (Kind::Area(from, to), Scope::Sheet(sheet)) => self.reference(Some(sheet), from, to),
            (Kind::Area(..) | Kind::Name, _) => self.name(),
            _ => {
                self.next -= 1;
                return Err(self.unexpected());
            }
        };
        Ok(if external {
            TextSources::never()
        } else {
            sources
        })
    }

    #[inline(never)]
    fn group_or_union(&mut self) -> Parsed<TextSources> {
        let mut sources = self.expression()?;
        while self.eat(&Kind::Comma) {
            self.expression()?;
            sources = TextSources::possible();
        }
        if self.eat(&Kind::Close) {
            Ok(sources)
        } else {
            Err(self.unexpected())
        }
    }

    #[inline(never)]
    fn array_constant(&mut self) -> Parsed<TextSources> {
        let mut sources = TextSources::never();
        let mut width = None;
        let mut columns = 0_usize;
        loop {
            let _ = self.eat(&Kind::Plus) || self.eat(&Kind::Minus);
            match self.peek() {
                Some(Kind::Text(_)) => sources = TextSources::possible(),
                Some(Kind::Number { .. } | Kind::Bool(_) | Kind::Error | Kind::RefError) => {}
                _ => return Err(self.unexpected()),
            }
            self.next += 1;
            columns += 1;
            if self.eat(&Kind::Comma) {
                continue;
            }
            if *width.get_or_insert(columns) != columns {
                return Err(self.unexpected());
            }
            if self.eat(&Kind::CloseBrace) {
                return Ok(sources);
            }
            if !self.eat(&Kind::Semicolon) {
                return Err(self.unexpected());
            }
            columns = 0;
        }
    }

    fn conditional_range(&mut self, arguments: &[Argument]) {
        let [criteria, _, values] = arguments else {
            return;
        };
        if matches!(values.kind, ArgumentKind::Missing) {
            return;
        }
        let precedents = &mut self.found.precedents;
        let (ArgumentKind::Reference(first), ArgumentKind::Reference(third)) =
            (&criteria.kind, &values.kind)
        else {
            precedents.open = true;
            return;
        };
        let range = &precedents.references[*first];
        let rows = range.last.row() - range.first.row();
        let columns = range.last.column() - range.first.column();
        let values = &mut precedents.references[*third];
        if let Some(last) = CellPos::new(values.first.row() + rows, values.first.column() + columns)
        {
            values.last = last;
        }
    }

    fn indirect(&mut self, arguments: &[Argument], cause_index: usize) {
        if arguments
            .get(1)
            .is_some_and(|style| !matches!(style.kind, ArgumentKind::True))
        {
            self.cause_at(cause_index, UnevaluatedCause::R1c1Indirect);
        }
        let Some(ArgumentKind::Text(text)) = arguments.first().map(|arg| &arg.kind) else {
            return;
        };
        let Ok(parts) = tokens(text) else { return };
        for part in parts {
            match part.kind {
                Kind::Scope(Scope::OtherWorkbook) => {
                    self.cause(UnevaluatedCause::ExternalWorkbookLink)
                }
                Kind::Structured => self.cause(UnevaluatedCause::StructuredReference {
                    text: text[part.start..part.end].to_owned(),
                }),
                _ => {}
            }
        }
    }

    #[inline(never)]
    fn call(&mut self, name: String) -> Parsed<TextSources> {
        let cause_index = self.found.causes.len();
        let arguments = self.arguments()?;
        match name.as_str() {
            "SUMIF" | "AVERAGEIF" => self.conditional_range(&arguments),
            "INDIRECT" => {
                self.found.precedents.open = true;
                self.indirect(&arguments, cause_index);
            }
            "OFFSET" => self.found.precedents.open = true,
            "CELL"
                if matches!(
                    arguments.get(1).map(|arg| &arg.kind),
                    None | Some(ArgumentKind::Missing)
                ) =>
            {
                self.cause_at(cause_index, UnevaluatedCause::VolatileUnresolved);
            }
            _ => {}
        }
        Ok(match returns(&name) {
            None => {
                let cause = UnevaluatedCause::UnsupportedFunction { name };
                self.cause_at(cause_index, cause);
                TextSources::never()
            }
            Some(Returns::Volatile) => {
                self.cause(UnevaluatedCause::VolatileUnresolved);
                TextSources::never()
            }
            Some(Returns::NotText) => TextSources::never(),
            Some(Returns::Text | Returns::MaybeText) => TextSources::possible(),
            Some(Returns::Argument { from }) => TextSources::join(
                arguments
                    .into_iter()
                    .skip(from)
                    .map(|argument| argument.sources),
            ),
        })
    }

    fn arguments(&mut self) -> Parsed<Vec<Argument>> {
        if !self.eat(&Kind::Open) {
            return Err(self.unexpected());
        }
        let mut arguments = Vec::new();
        if self.eat(&Kind::Close) {
            return Ok(arguments);
        }
        loop {
            arguments.push(self.argument()?);
            if self.eat(&Kind::Close) {
                return Ok(arguments);
            }
            if !self.eat(&Kind::Comma) {
                return Err(self.unexpected());
            }
        }
    }

    fn argument(&mut self) -> Parsed<Argument> {
        if matches!(self.peek(), Some(Kind::Comma | Kind::Close)) {
            return Ok(Argument {
                sources: TextSources::never(),
                kind: ArgumentKind::Missing,
            });
        }
        let first = self.next;
        let reference = self.found.precedents.references.len();
        let sources = self.expression()?;
        let mut read = &self.tokens[first..self.next];
        while let [left, inner @ .., right] = read {
            if left.kind != Kind::Open || right.kind != Kind::Close {
                break;
            }
            read = inner;
        }
        let kind = match read {
            [one] => match &one.kind {
                Kind::Bool(true) | Kind::Number { zero: false } => ArgumentKind::True,
                Kind::Text(text) => ArgumentKind::Text(text.clone()),
                Kind::Area(..) => ArgumentKind::Reference(reference),
                _ => ArgumentKind::Other,
            },
            [scope, area]
                if matches!(scope.kind, Kind::Scope(Scope::Sheet(_)))
                    && matches!(area.kind, Kind::Area(..)) =>
            {
                ArgumentKind::Reference(reference)
            }
            [function, _, _] if matches!(&function.kind, Kind::Function(name) if name == "TRUE") => {
                ArgumentKind::True
            }
            _ => ArgumentKind::Other,
        };
        Ok(Argument { sources, kind })
    }
}
