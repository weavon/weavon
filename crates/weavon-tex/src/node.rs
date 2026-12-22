use std::ops::Deref;
use std::rc::Rc;

use crate::budget::{Lease, Meter, MeteredVec};
use crate::error::Halt;
use crate::primitives::GlueParam;
use crate::scaled::{Glue, Order, Scaled};
use crate::token::{Shared, TokenList};

/// A shared value that counts for [`Limits::live_bytes`](crate::Limits).
#[derive(Debug)]
pub(crate) struct Held<T>(Rc<Owned<T>>);

#[derive(Debug)]
struct Owned<T> {
    value: T,
    _lease: Lease,
}

const COUNTS: usize = 2 * size_of::<usize>();

impl<T> Held<T> {
    pub(crate) fn new(value: T, meter: &Meter) -> Result<Self, Halt> {
        let lease = meter.lease(size_of::<Owned<T>>() + COUNTS)?;
        Ok(Held(Rc::new(Owned {
            value,
            _lease: lease,
        })))
    }

    /// Returns `None` for a value with a second owner.
    pub(crate) fn get_mut(held: &mut Self) -> Option<&mut T> {
        Rc::get_mut(&mut held.0).map(|owned| &mut owned.value)
    }
}

impl<T: Clone> Held<T> {
    pub(crate) fn take(self) -> T {
        match Rc::try_unwrap(self.0) {
            Ok(owned) => owned.value,
            Err(shared) => shared.value.clone(),
        }
    }
}

impl<T> Clone for Held<T> {
    fn clone(&self) -> Self {
        Held(self.0.clone())
    }
}

impl<T> Deref for Held<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0.value
    }
}

/// A list that can still grow. `level` is the number of lists in each other
/// that its nodes have, and it is never too small.
#[derive(Debug)]
pub(crate) struct Nodes {
    items: MeteredVec<Node>,
    level: usize,
}

impl Nodes {
    pub(crate) fn new(meter: &Meter) -> Self {
        Nodes {
            items: MeteredVec::new(meter),
            level: 0,
        }
    }

    pub(crate) fn push(&mut self, node: Node) -> Result<(), Halt> {
        self.level = self.level.max(node.level());
        self.items.push(node)
    }

    pub(crate) fn insert(&mut self, index: usize, node: Node) -> Result<(), Halt> {
        self.push(node)?;
        self.items[index..].rotate_right(1);
        Ok(())
    }

    pub(crate) fn pop(&mut self) -> Option<Node> {
        self.items.pop()
    }

    pub(crate) fn last_mut(&mut self) -> Option<&mut Node> {
        self.items.last_mut()
    }

    pub(crate) fn node_mut(&mut self, index: usize) -> Option<&mut Node> {
        self.items.get_mut(index)
    }

    pub(crate) fn truncate(&mut self, len: usize) {
        self.items.truncate(len);
    }

    pub(crate) fn reverse(&mut self) {
        self.items.reverse();
    }

    pub(crate) fn drain(
        &mut self,
        range: impl std::ops::RangeBounds<usize>,
    ) -> std::vec::Drain<'_, Node> {
        self.items.drain(range)
    }

    pub(crate) fn extend(&mut self, nodes: impl IntoIterator<Item = Node>) -> Result<(), Halt> {
        nodes.into_iter().try_for_each(|node| self.push(node))
    }

    pub(crate) fn level(&self) -> usize {
        self.level
    }
}

impl Deref for Nodes {
    type Target = [Node];

    fn deref(&self) -> &[Node] {
        &self.items
    }
}

/// A complete list. Only [`Engine::freeze`](crate::Engine) makes one, and it
/// limits the level, so a recursive walk over a list is safe on the stack.
#[derive(Debug, Clone, Default)]
pub(crate) struct List(Option<Held<Nodes>>);

impl List {
    pub(crate) fn of(mut nodes: Nodes, meter: &Meter) -> Result<List, Halt> {
        if nodes.is_empty() {
            return Ok(List(None));
        }
        nodes.level += 1;
        nodes.items.shrink()?;
        Held::new(nodes, meter).map(|nodes| List(Some(nodes)))
    }

    pub(crate) fn nodes(&self) -> &[Node] {
        self.0.as_ref().map_or(&[], |nodes| nodes)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    pub(crate) fn level(&self) -> usize {
        self.0.as_ref().map_or(0, |nodes| nodes.level)
    }

    /// Gives a list that can grow. Only a list with a second owner needs a
    /// copy of its nodes.
    pub(crate) fn thaw(self, meter: &Meter) -> Result<Nodes, Halt> {
        let Some(held) = self.0 else {
            return Ok(Nodes::new(meter));
        };
        let mut nodes = match Rc::try_unwrap(held.0) {
            Ok(owned) => owned.value,
            Err(shared) => {
                let mut copy = Nodes::new(meter);
                copy.items.reserve(shared.value.len())?;
                copy.extend(shared.value.iter().cloned())?;
                copy
            }
        };
        nodes.level = nodes.level.saturating_sub(1);
        Ok(nodes)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Glyph {
    pub(crate) font: u16,
    pub(crate) code: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KernKind {
    /// A kern of a font, which is not a legal breakpoint.
    Font,
    Explicit,
    Accent,
    /// `\mkern`.
    Mu,
    /// The kern that moves an edge of a line into its margin.
    Margin(Margin),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Margin {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GlueKind {
    Normal,
    Param(GlueParam),
    /// `\nonscript`.
    NonScript,
    /// `\mskip`.
    Mu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeaderKind {
    Aligned,
    Centered,
    Expanded,
}

#[derive(Debug, Clone)]
pub(crate) struct Leaders {
    pub(crate) kind: LeaderKind,
    pub(crate) glue: Glue,
    pub(crate) item: LeaderItem,
}

#[derive(Debug, Clone)]
pub(crate) enum LeaderItem {
    Box(BoxRef),
    Rule(Rule),
}

/// A size of a rule that the box around it gives.
pub(crate) const RUNNING: Scaled = Scaled(-(1 << 30));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rule {
    pub(crate) width: Scaled,
    pub(crate) height: Scaled,
    pub(crate) depth: Scaled,
}

/// A ligature with the characters that it replaces.
#[derive(Debug, Clone)]
pub(crate) struct Ligature {
    pub(crate) glyph: Glyph,
    pub(crate) original: Shared<u8>,
    pub(crate) left_boundary: bool,
    pub(crate) right_boundary: bool,
}

/// The nodes after a discretionary, `replace` of them, are the text without a
/// break.
#[derive(Debug, Clone)]
pub(crate) struct Discretionary {
    pub(crate) pre: List,
    pub(crate) post: List,
    pub(crate) replace: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoxKind {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) enum GlueSet {
    #[default]
    Natural,
    Stretch(Order, f64),
    Shrink(Order, f64),
}

#[derive(Debug, Clone)]
pub(crate) struct BoxNode {
    pub(crate) kind: BoxKind,
    pub(crate) width: Scaled,
    pub(crate) height: Scaled,
    pub(crate) depth: Scaled,
    /// The move down in a horizontal list, or to the right in a vertical list.
    pub(crate) shift: Scaled,
    pub(crate) glue: GlueSet,
    /// The box is a line of a display.
    pub(crate) is_display: bool,
    pub(crate) list: List,
}

impl BoxNode {
    pub(crate) fn empty(kind: BoxKind) -> Self {
        BoxNode {
            kind,
            width: Scaled::ZERO,
            height: Scaled::ZERO,
            depth: Scaled::ZERO,
            shift: Scaled::ZERO,
            glue: GlueSet::Natural,
            is_display: false,
            list: List::default(),
        }
    }
}

pub(crate) type BoxRef = Held<BoxNode>;

/// A cell or a row of an alignment whose size is not final.
#[derive(Debug, Clone)]
pub(crate) struct Unset {
    pub(crate) width: Scaled,
    pub(crate) height: Scaled,
    pub(crate) depth: Scaled,
    /// The number of columns that the cell has more than one.
    pub(crate) spans: usize,
    pub(crate) stretch: (Scaled, Order),
    pub(crate) shrink: (Scaled, Order),
    pub(crate) list: List,
}

#[derive(Debug, Clone)]
pub(crate) struct Mark {
    pub(crate) class: u32,
    pub(crate) text: TokenList,
}

#[derive(Debug, Clone)]
pub(crate) struct Insert {
    pub(crate) class: u8,
    pub(crate) size: Scaled,
    pub(crate) max_depth: Scaled,
    pub(crate) split_top: Glue,
    pub(crate) cost: i32,
    pub(crate) list: List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Language {
    pub(crate) number: u8,
    pub(crate) left_min: u8,
    pub(crate) right_min: u8,
}

impl Language {
    pub(crate) const DEFAULT: Language = Language {
        number: 0,
        left_min: 1,
        right_min: 1,
    };
}

#[derive(Debug, Clone)]
pub(crate) enum Whatsit {
    Special(TokenList),
    Write(i32, TokenList),
    OpenOut(i32, Shared<u8>),
    CloseOut(i32),
    Language(Language),
    /// `\pdfsavepos`.
    SavePosition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MathEdge {
    On,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum StyleSize {
    Display,
    Text,
    Script,
    ScriptScript,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Style {
    pub(crate) size: StyleSize,
    pub(crate) cramped: bool,
}

impl Style {
    pub(crate) fn new(size: StyleSize) -> Self {
        Style {
            size,
            cramped: false,
        }
    }

    pub(crate) fn cramped(self) -> Self {
        Style {
            cramped: true,
            ..self
        }
    }

    /// The style of a superscript.
    pub(crate) fn superscript(self) -> Self {
        let size = match self.size {
            StyleSize::Display | StyleSize::Text => StyleSize::Script,
            _ => StyleSize::ScriptScript,
        };
        Style { size, ..self }
    }

    pub(crate) fn subscript(self) -> Self {
        self.superscript().cramped()
    }

    pub(crate) fn numerator(self) -> Self {
        let size = match self.size {
            StyleSize::Display => StyleSize::Text,
            StyleSize::Text => StyleSize::Script,
            _ => StyleSize::ScriptScript,
        };
        Style { size, ..self }
    }

    pub(crate) fn denominator(self) -> Self {
        self.numerator().cramped()
    }

    pub(crate) fn is_display(self) -> bool {
        self.size == StyleSize::Display
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct MathChar {
    pub(crate) family: u8,
    pub(crate) code: u8,
}

/// A delimiter code. A part with zeros has no character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Delimiter {
    pub(crate) small: MathChar,
    pub(crate) large: MathChar,
}

impl Delimiter {
    pub(crate) fn from_code(code: i32) -> Self {
        let part = |shift: i32| MathChar {
            family: (code >> (shift + 8) & 15) as u8,
            code: (code >> shift & 255) as u8,
        };
        Delimiter {
            small: part(12),
            large: part(0),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) enum Field {
    #[default]
    Empty,
    Char(MathChar),
    /// A character whose italic correction is not a part of its box.
    Text(MathChar),
    Box(BoxRef),
    List(List),
}

impl Field {
    pub(crate) fn is_empty(&self) -> bool {
        matches!(self, Field::Empty)
    }

    fn level(&self) -> usize {
        match self {
            Field::Box(boxed) => boxed.list.level(),
            Field::List(list) => list.level(),
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpLimits {
    Display,
    Always,
    Never,
}

#[derive(Debug, Clone)]
pub(crate) enum Atom {
    Ord,
    Op(OpLimits),
    Bin,
    Rel,
    Open,
    Close,
    Punct,
    Inner,
    Under,
    Over,
    VCenter,
    Radical(Delimiter),
    Accent(MathChar),
    Fraction(Fraction),
    Left(Delimiter),
    Middle(Delimiter),
    Right(Delimiter),
}

#[derive(Debug, Clone)]
pub(crate) struct Fraction {
    /// `None` is the default thickness of the font.
    pub(crate) thickness: Option<Scaled>,
    pub(crate) left: Delimiter,
    pub(crate) right: Delimiter,
    pub(crate) numerator: List,
    pub(crate) denominator: List,
}

#[derive(Debug, Clone)]
pub(crate) struct Noad {
    pub(crate) atom: Atom,
    pub(crate) nucleus: Field,
    pub(crate) sup: Field,
    pub(crate) sub: Field,
}

impl Noad {
    pub(crate) fn new(atom: Atom) -> Self {
        Noad {
            atom,
            nucleus: Field::Empty,
            sup: Field::Empty,
            sub: Field::Empty,
        }
    }

    fn level(&self) -> usize {
        let fields = [&self.nucleus, &self.sup, &self.sub].map(Field::level);
        let own = match &self.atom {
            Atom::Fraction(fraction) => {
                fraction.numerator.level().max(fraction.denominator.level())
            }
            _ => 0,
        };
        fields.into_iter().fold(own, usize::max)
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Node {
    Char(Glyph),
    Ligature(Held<Ligature>),
    Kern(Scaled, KernKind),
    Glue(Glue, GlueKind),
    Leaders(Held<Leaders>),
    Penalty(i32),
    Rule(Rule),
    Box(BoxRef),
    Unset(Held<Unset>),
    Discretionary(Held<Discretionary>),
    Mark(Held<Mark>),
    Insert(Held<Insert>),
    Adjust(List),
    Whatsit(Held<Whatsit>),
    Math(MathEdge, Scaled),
    Noad(Held<Noad>),
    Style(Style),
    Choice(Held<[List; 4]>),
}

const _: () = assert!(size_of::<Node>() <= 24, "a list has many nodes");

impl Node {
    pub(crate) fn param(glue: Glue, param: GlueParam) -> Node {
        Node::Glue(glue, GlueKind::Param(param))
    }

    fn level(&self) -> usize {
        match self {
            Node::Leaders(leaders) => match &leaders.item {
                LeaderItem::Box(boxed) => boxed.list.level(),
                LeaderItem::Rule(_) => 0,
            },
            Node::Box(boxed) => boxed.list.level(),
            Node::Unset(unset) => unset.list.level(),
            Node::Discretionary(parts) => parts.pre.level().max(parts.post.level()),
            Node::Insert(insert) => insert.list.level(),
            Node::Adjust(list) => list.level(),
            Node::Noad(noad) => noad.level(),
            Node::Choice(lists) => lists.iter().map(List::level).fold(0, usize::max),
            Node::Char(_)
            | Node::Ligature(_)
            | Node::Kern(..)
            | Node::Glue(..)
            | Node::Penalty(_)
            | Node::Rule(_)
            | Node::Mark(_)
            | Node::Whatsit(_)
            | Node::Math(..)
            | Node::Style(_) => 0,
        }
    }

    /// The glue of a glue node or of leaders.
    pub(crate) fn glue(&self) -> Option<Glue> {
        match self {
            Node::Glue(glue, _) => Some(*glue),
            Node::Leaders(leaders) => Some(leaders.glue),
            _ => None,
        }
    }

    /// Glue after such a node is a legal breakpoint. The node also stays at the
    /// start of a line and of a page.
    pub(crate) fn is_solid(&self) -> bool {
        !matches!(
            self,
            Node::Math(..)
                | Node::Glue(..)
                | Node::Leaders(_)
                | Node::Kern(..)
                | Node::Penalty(_)
                | Node::Unset(_)
        )
    }

    /// The number of the e-TeX command `\lastnodetype`.
    pub(crate) fn type_number(&self) -> i32 {
        match self {
            Node::Char(_) => 0,
            Node::Box(boxed) => match boxed.kind {
                BoxKind::Horizontal => 1,
                BoxKind::Vertical => 2,
            },
            Node::Rule(_) => 3,
            Node::Insert(_) => 4,
            Node::Mark(_) => 5,
            Node::Adjust(_) => 6,
            Node::Ligature(_) => 7,
            Node::Discretionary(_) => 8,
            Node::Whatsit(_) => 9,
            Node::Math(..) => 10,
            Node::Glue(..) | Node::Leaders(_) => 11,
            Node::Kern(..) => 12,
            Node::Penalty(_) => 13,
            Node::Unset(_) => 14,
            Node::Noad(_) | Node::Style(_) | Node::Choice(_) => 15,
        }
    }
}
