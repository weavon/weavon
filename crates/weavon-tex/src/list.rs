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

#[derive(Debug, Clone, Copy)]
pub(crate) struct List {
    pub(crate) mode: Mode,
    pub(crate) innermost_vertical: Mode,
    pub(crate) in_alignment: bool,
    pub(crate) space_factor: i32,
    pub(crate) prev_depth: i32,
    pub(crate) accent: bool,
}

impl List {
    pub(crate) fn main() -> Self {
        List {
            mode: Mode::Vertical,
            innermost_vertical: Mode::Vertical,
            in_alignment: false,
            space_factor: 1000,
            prev_depth: Self::NO_DEPTH,
            accent: false,
        }
    }

    pub(crate) fn start(&self, mode: Mode) -> Self {
        let innermost_vertical = match mode {
            Mode::Vertical | Mode::InternalVertical => mode,
            _ => self.innermost_vertical,
        };
        List {
            mode,
            innermost_vertical,
            in_alignment: self.in_alignment,
            ..Self::main()
        }
    }

    /// The depth that turns off the glue between lines, `-1000pt`.
    const NO_DEPTH: i32 = -65_536_000;

    pub(crate) fn is_vertical(&self) -> bool {
        matches!(self.mode, Mode::Vertical | Mode::InternalVertical)
    }

    pub(crate) fn is_horizontal(&self) -> bool {
        matches!(self.mode, Mode::Horizontal | Mode::RestrictedHorizontal)
    }

    pub(crate) fn is_math(&self) -> bool {
        matches!(self.mode, Mode::Math | Mode::DisplayMath)
    }

    /// Records a character whose `\sfcode` is `code`, as the TeXbook tells in
    /// chapter 12.
    pub(crate) fn add_character(&mut self, code: i32) {
        self.space_factor = match code {
            _ if std::mem::take(&mut self.accent) => 1000,
            0 => return,
            1001.. if self.space_factor < 1000 => 1000,
            _ => code,
        };
    }

    pub(crate) fn add_accent(&mut self) {
        self.space_factor = 1000;
        self.accent = true;
    }

    pub(crate) fn add_box(&mut self, depth: i32) {
        self.space_factor = 1000;
        self.prev_depth = depth;
    }

    pub(crate) fn add_rule(&mut self) {
        self.add_box(Self::NO_DEPTH);
    }
}

/// The kind of a group. The number is the value of the e-TeX command
/// `\currentgrouptype`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupKind {
    /// A group with a left and a right brace.
    Simple = 1,
    /// `\hbox`.
    HBox = 2,
    /// `\vbox`.
    VBox = 4,
    /// `\vtop`.
    VTop = 5,
    /// `\halign` or `\valign`.
    Align = 6,
    /// `\noalign`.
    NoAlign = 7,
    /// A group with braces in a formula.
    Math = 9,
    /// One of the 3 texts of `\discretionary`.
    Discretionary = 10,
    /// `\insert` or `\vadjust`.
    Insert = 11,
    /// `\vcenter`.
    VCenter = 12,
    /// One of the 4 texts of `\mathchoice`.
    MathChoice = 13,
    /// `\begingroup` and `\endgroup`.
    SemiSimple = 14,
    /// A formula between math shift characters.
    MathShift = 15,
    /// `\left` and `\right`.
    MathLeft = 16,
}

impl GroupKind {
    pub(crate) fn has_own_list(self) -> bool {
        !matches!(self, GroupKind::Simple | GroupKind::SemiSimple)
    }

    pub(crate) fn adds_box(self) -> bool {
        self.has_own_list()
            && !matches!(
                self,
                GroupKind::Insert | GroupKind::NoAlign | GroupKind::Discretionary
            )
    }

    pub(crate) fn has_braces(self) -> bool {
        !matches!(
            self,
            GroupKind::SemiSimple | GroupKind::MathShift | GroupKind::MathLeft
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoxUse {
    Append,
    Register { register: u32, global: bool },
    ShipOut,
    Leaders,
}

#[derive(Debug)]
pub(crate) struct Group {
    pub(crate) kind: GroupKind,
    pub(crate) outer_list: List,
    pub(crate) after_group_start: usize,
    pub(crate) box_use: BoxUse,
    pub(crate) more_texts: u8,
}
