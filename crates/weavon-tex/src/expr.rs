use crate::conditional::Branch;
use crate::engine::{Engine, Run};
use crate::error::Problem;
use crate::list::Mode;
use crate::node::{GlueKind, Node};
use crate::page::LastNode;
use crate::primitives::{Query, Shape};
use crate::scaled::{Glue, MAX_DIMEN, rounded_quotient, within};
use crate::store::{Kind, Value};
use crate::tfm::CharInfo;
use crate::token::Token;

const OPERATORS: [Token; 4] = [
    Token::other('+'),
    Token::other('-'),
    Token::other('*'),
    Token::other('/'),
];
const LEFT: Token = Token::other('(');
const RIGHT: Token = Token::other(')');

const ETEX_VERSION: i32 = 2;

/// The pdfTeX version whose expansion commands the engine has. The LaTeX
/// kernel reads it to select its engine code.
const PDFTEX_VERSION: i32 = 140;

fn glue_part(query: Query, glue: Glue) -> Value {
    match query {
        Query::GlueStretch => Value::Dimen(glue.stretch.0),
        Query::GlueShrink => Value::Dimen(glue.shrink.0),
        Query::GlueStretchOrder => Value::Int(glue.stretch_order as i32),
        Query::GlueShrinkOrder => Value::Int(glue.shrink_order as i32),
        Query::GlueToMu => Value::MuGlue(glue),
        _ => Value::Glue(glue),
    }
}

impl Engine<'_> {
    pub(crate) fn scan_query(&mut self, query: Query) -> Run<Value> {
        Ok(match query {
            Query::InputLineNo => {
                Value::Int(self.top_source()?.map_or(0, |source| source.number as i32))
            }
            Query::Badness => Value::Int(self.last_badness),
            Query::LastPenalty => Value::Int(match self.last_node() {
                LastNode::Penalty(penalty) => penalty,
                _ => 0,
            }),
            Query::LastNodeType => Value::Int(self.last_node().type_number()),
            Query::LastKern => Value::Dimen(match self.last_node() {
                LastNode::Kern(size) => size.0,
                _ => 0,
            }),
            Query::LastSkip => match (self.last_node(), self.list.nodes.last()) {
                (LastNode::Glue(glue), Some(Node::Glue(_, GlueKind::Mu))) => Value::MuGlue(glue),
                (LastNode::Glue(glue), _) => Value::Glue(glue),
                _ => Value::Glue(Glue::default()),
            },
            Query::Version => Value::Int(ETEX_VERSION),
            Query::PdfTexVersion => Value::Int(PDFTEX_VERSION),
            Query::ShellEscape => Value::Int(0),
            Query::LastObject
            | Query::LastForm
            | Query::LastImage
            | Query::LastImagePages
            | Query::LastImageDepth
            | Query::LastAnnotation
            | Query::LastLink
            | Query::ReturnValue
            | Query::RandomSeed
            | Query::ElapsedTime => Value::Int(self.pdf_query(query)),
            Query::LastXPosition => Value::Int(self.last_position.x.0),
            Query::LastYPosition => Value::Int(self.last_position.y.0),
            Query::GroupLevel => Value::Int(self.groups.len() as i32),
            Query::GroupType => Value::Int(self.groups.last().map_or(0, |group| group.kind as i32)),
            Query::IfLevel => Value::Int(self.conds.len() as i32),
            Query::IfType => Value::Int(self.conds.last().map_or(0, |cond| {
                let number = cond.test as i32 + 1;
                if cond.negated { -number } else { number }
            })),
            Query::IfBranch => Value::Int(self.conds.last().map_or(0, |cond| match cond.branch {
                Branch::Test => 0,
                Branch::Then | Branch::Case => 1,
                Branch::Else => -1,
            })),
            Query::GlueStretch
            | Query::GlueShrink
            | Query::GlueStretchOrder
            | Query::GlueShrinkOrder
            | Query::GlueToMu
            | Query::MuToGlue => glue_part(query, self.scan_glue(query == Query::MuToGlue)?),
            Query::NumExpr => Value::Int(self.scan_expression(Kind::Int)?.width.0),
            Query::DimExpr => Value::Dimen(self.scan_expression(Kind::Dimen)?.width.0),
            Query::GlueExpr => Value::Glue(self.scan_expression(Kind::Glue)?),
            Query::MuExpr => Value::MuGlue(self.scan_expression(Kind::MuGlue)?),
            Query::ParShapeLength | Query::ParShapeIndent | Query::ParShapeDimen => {
                self.scan_par_shape(query)?
            }
            Query::FontCharWidth
            | Query::FontCharHeight
            | Query::FontCharDepth
            | Query::FontCharItalic => {
                let info = self.scan_font_char()?.unwrap_or(CharInfo::NONE);
                let size = match query {
                    Query::FontCharWidth => info.width,
                    Query::FontCharHeight => info.height,
                    Query::FontCharDepth => info.depth,
                    _ => info.italic,
                };
                Value::Dimen(size.0)
            }
        })
    }

    /// The last node of the current list. In the main vertical list, a node
    /// that went to the page counts too.
    fn last_node(&self) -> LastNode {
        match self.list.nodes.last() {
            _ if self.list.mode == Mode::Write => LastNode::None,
            Some(node) => LastNode::of(node),
            None if self.list.mode == Mode::Vertical => self.page.last,
            None => LastNode::None,
        }
    }

    pub(crate) fn scan_font_char(&mut self) -> Run<Option<CharInfo>> {
        let font = self.scan_font()?;
        let code = u8::try_from(self.scan_char_code()? as u32).ok();
        Ok(code.and_then(|code| self.fonts[font as usize].metrics.char(code)))
    }

    /// Reads a line number of `\parshape`. The last line applies to each line
    /// after it.
    fn scan_par_shape(&mut self, query: Query) -> Run<Value> {
        let number = self.scan_int()?;
        let shape = self.shape(Shape::ParShape);
        let shape = shape.items();
        let lines = shape.len() / 2;
        let Some(number) = usize::try_from(number).ok().filter(|number| *number > 0) else {
            return Ok(Value::Dimen(0));
        };
        // `\parshapedimen` counts the indents and the lengths in one list.
        let (line, length) = match query {
            Query::ParShapeLength => (number, true),
            Query::ParShapeIndent => (number, false),
            _ => (number.div_ceil(2), number.is_multiple_of(2)),
        };
        let index = line.min(lines).checked_sub(1);
        let value = index.and_then(|line| shape.get(2 * line + usize::from(length)));
        Ok(Value::Dimen(value.copied().unwrap_or(0)))
    }

    fn scan_expression(&mut self, kind: Kind) -> Run<Glue> {
        let (sum, end) = self.scan_sum(kind)?;
        if let Some(end) = end
            && !self.is_relax(end)
        {
            self.back(end)?;
        }
        let sum = match sum {
            Some(sum) => sum,
            None => {
                self.report(Problem::ArithmeticOverflow, "")?;
                Glue::default()
            }
        };
        Ok(sum)
    }

    fn scan_sum(&mut self, kind: Kind) -> Run<(Option<Glue>, Option<Token>)> {
        self.nested(|engine| {
            let max = largest(kind);
            let (mut sum, mut operator) = engine.scan_term(kind)?;
            loop {
                let negative = match operator {
                    Some(token) if token == Token::other('+') => false,
                    Some(token) if token == Token::other('-') => true,
                    end => return Ok((sum, end)),
                };
                let (term, next) = engine.scan_term(kind)?;
                sum = sum
                    .zip(term)
                    .and_then(|(sum, term)| Some(sum.plus(term, negative, max)?.normalized()));
                operator = next;
            }
        })
    }

    /// Reads factors with `*` and `/` between them. A product with a division
    /// after it keeps the full precision.
    fn scan_term(&mut self, kind: Kind) -> Run<(Option<Glue>, Option<Token>)> {
        let max = largest(kind);
        let mut term = self.scan_factor(kind)?;
        let mut operator = self.next_nonblank()?;
        if operator.is_some_and(|token| OPERATORS.contains(&token)) {
            term = term.map(Glue::normalized);
        }
        loop {
            match operator {
                Some(token) if token == Token::other('*') => {
                    let factor = self.scan_integer_factor()?;
                    operator = self.next_nonblank()?;
                    let divisor = if operator == Some(Token::other('/')) {
                        let divisor = self.scan_integer_factor()?;
                        operator = self.next_nonblank()?;
                        divisor
                    } else {
                        Some(1)
                    };
                    term = scale(term, factor, divisor, max);
                }
                Some(token) if token == Token::other('/') => {
                    let divisor = self.scan_integer_factor()?;
                    operator = self.next_nonblank()?;
                    term = scale(term, Some(1), divisor, max);
                }
                end => return Ok((term, end)),
            }
        }
    }

    fn scan_integer_factor(&mut self) -> Run<Option<i32>> {
        Ok(self.scan_factor(Kind::Int)?.map(|factor| factor.width.0))
    }

    fn scan_factor(&mut self, kind: Kind) -> Run<Option<Glue>> {
        let token = self.next_nonblank()?;
        if token == Some(LEFT) {
            let (sum, end) = self.scan_sum(kind)?;
            if end != Some(RIGHT) {
                self.report_token(Problem::MissingParenthesis, end)?;
                self.back_some(end)?;
            }
            return Ok(sum);
        }
        self.back_some(token)?;
        let factor = match self.scan_value(kind)? {
            Value::Glue(glue) | Value::MuGlue(glue) => glue,
            value => Glue::rigid(value.coerced_int()),
        };
        Ok(factor.try_map(|size| within(i64::from(size), largest(kind))))
    }
}

fn largest(kind: Kind) -> i32 {
    if kind == Kind::Int {
        i32::MAX
    } else {
        MAX_DIMEN
    }
}

fn scale(term: Option<Glue>, factor: Option<i32>, divisor: Option<i32>, max: i32) -> Option<Glue> {
    let (factor, divisor) = (i64::from(factor?), i64::from(divisor?));
    term?.try_map(|size| within(rounded_quotient(i64::from(size) * factor, divisor)?, max))
}
