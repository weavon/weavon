use crate::budget::Meter;
use crate::error::Halt;
use crate::node::{BoxNode, Field, Fraction, Held, Language, LeaderKind, List, Noad, Node, Nodes};
use crate::pack::BoxSpec;
use crate::scaled::Scaled;

/// The mode of the list that a command adds to, from the TeXbook, chapter 13.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The main vertical list.
    Vertical,
    /// The vertical list of a box.
    InternalVertical,
    /// The horizontal list of a paragraph.
    Horizontal,
    /// The horizontal list of a box.
    RestrictedHorizontal,
    /// A formula in a paragraph.
    Math,
    /// A displayed formula.
    DisplayMath,
    /// The text of a `\write`, which has no list.
    Write,
}

impl Mode {
    pub(crate) fn is_vertical(self) -> bool {
        matches!(self, Mode::Vertical | Mode::InternalVertical)
    }

    pub(crate) fn is_horizontal(self) -> bool {
        matches!(self, Mode::Horizontal | Mode::RestrictedHorizontal)
    }

    pub(crate) fn is_math(self) -> bool {
        matches!(self, Mode::Math | Mode::DisplayMath)
    }
}

/// The depth that turns off the glue between lines, `-1000pt`.
pub(crate) const NO_DEPTH: Scaled = Scaled(-65_536_000);

/// A list that commands add to, with the values that belong to its mode.
#[derive(Debug)]
pub(crate) struct Level {
    pub(crate) mode: Mode,
    pub(crate) nodes: Nodes,
    pub(crate) space_factor: i32,
    pub(crate) prev_depth: Scaled,
    pub(crate) prev_graf: i32,
    /// The language at the start of a paragraph, and of its next character.
    pub(crate) first_language: Language,
    pub(crate) language: Language,
    /// The input line at the start of the list.
    pub(crate) line: u32,
    /// A `\over` or a similar command waits for its denominator.
    pub(crate) fraction: Option<Fraction>,
    /// The index after the last `\left` or `\middle` of the list.
    pub(crate) formula_start: usize,
}

impl Level {
    pub(crate) fn new(mode: Mode, meter: &Meter) -> Self {
        Level {
            mode,
            nodes: Nodes::new(meter),
            space_factor: 1000,
            prev_depth: NO_DEPTH,
            prev_graf: 0,
            first_language: Language::DEFAULT,
            language: Language::DEFAULT,
            line: 0,
            fraction: None,
            formula_start: 0,
        }
    }

    /// Records a character whose `\sfcode` is `code`, as the TeXbook tells in
    /// chapter 12.
    pub(crate) fn add_character(&mut self, code: i32) {
        self.space_factor = match code {
            0 => return,
            1001.. if self.space_factor < 1000 => 1000,
            _ => code,
        };
    }

    /// Changes the last atom of a formula.
    pub(crate) fn edit_noad(&mut self, change: impl FnOnce(&mut Noad)) -> Result<(), Halt> {
        if let Some(Node::Noad(mut noad)) = self.nodes.pop() {
            if let Some(noad) = Held::get_mut(&mut noad) {
                change(noad);
            }
            self.nodes.push(Node::Noad(noad))?;
        }
        Ok(())
    }
}

/// The kind of a group. The number is the value of the e-TeX command
/// `\currentgrouptype`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GroupKind {
    /// A group with a left and a right brace.
    Simple = 1,
    HBox = 2,
    /// An `\hbox` in a vertical list, which moves its inserts out.
    AdjustedHBox = 3,
    VBox = 4,
    VTop = 5,
    Align = 6,
    NoAlign = 7,
    Output = 8,
    /// A group with braces in a formula.
    Math = 9,
    Discretionary = 10,
    /// `\insert` or `\vadjust`.
    Insert = 11,
    VCenter = 12,
    MathChoice = 13,
    /// `\begingroup` and `\endgroup`.
    SemiSimple = 14,
    MathShift = 15,
    /// `\left` and `\right`.
    MathLeft = 16,
}

/// What happens to a box when it is complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoxUse {
    /// The box goes into the current list, with this shift.
    Append(Scaled),
    Register {
        register: u32,
        global: bool,
    },
    ShipOut,
    Leaders(LeaderKind),
}

/// The part of the last atom that a group in a formula gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Nucleus,
    Superscript,
    Subscript,
}

impl Noad {
    pub(crate) fn part_mut(&mut self, part: Part) -> &mut Field {
        match part {
            Part::Nucleus => &mut self.nucleus,
            Part::Superscript => &mut self.sup,
            Part::Subscript => &mut self.sub,
        }
    }
}

/// The values that the end of a group needs.
#[derive(Debug)]
pub(crate) enum GroupData {
    None,
    Box(BoxUse, BoxSpec),
    /// The size of an alignment or of a `\vcenter`.
    Spec(BoxSpec),
    /// The class of an insert, or `None` for `\vadjust`.
    Insert(Option<u8>),
    Part(Part),
    /// The complete parts of a `\discretionary` or of a `\mathchoice`.
    Parts(Vec<List>),
    /// The box of `\eqno` or `\leqno`, and `true` for `\leqno`.
    EquationNumber(bool),
}

#[derive(Debug)]
pub(crate) struct Group {
    pub(crate) kind: GroupKind,
    pub(crate) after_group_start: usize,
    pub(crate) data: GroupData,
}

/// The equation number of a display.
#[derive(Debug)]
pub(crate) struct EquationNumber {
    pub(crate) boxed: BoxNode,
    pub(crate) on_left: bool,
}
