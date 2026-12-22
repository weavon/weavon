use crate::budget::{Meter, MeteredVec};
use crate::error::Halt;
use crate::primitives::{BoxSize, CodeTable, DimenParam, GlueParam, IntParam, ToksParam};
use crate::scaled::Glue;
use crate::token::{Cat, TokenList};

const PAGE: usize = 256;

#[derive(Debug)]
struct Slot<T> {
    value: T,
    /// The number of open groups at the last assignment. An assignment with
    /// `\global` sets zero.
    level: usize,
}

#[derive(Debug)]
struct Saved<T> {
    table: usize,
    index: usize,
    slot: Slot<T>,
}

type Page<T> = Box<[Slot<T>]>;

/// Tables of values with the group rule of TeX: the end of a group gives each
/// value back that a local assignment of the group changed.
#[derive(Debug)]
pub(crate) struct Store<T> {
    tables: Vec<MeteredVec<Option<Page<T>>>>,
    initial: fn(usize, usize) -> T,
    saved: MeteredVec<Saved<T>>,
    marks: Vec<usize>,
    meters: Meters,
}

/// The two limits of each [`Store`]. All stores of an engine share them.
#[derive(Debug, Clone)]
pub(crate) struct Meters {
    pub(crate) bytes: Meter,
    pub(crate) saved_values: Meter,
}

impl<T: Clone> Store<T> {
    pub(crate) fn new(tables: usize, initial: fn(usize, usize) -> T, meters: &Meters) -> Self {
        Store {
            tables: std::iter::repeat_with(|| MeteredVec::new(&meters.bytes))
                .take(tables)
                .collect(),
            initial,
            saved: MeteredVec::new(&meters.bytes),
            marks: Vec::new(),
            meters: meters.clone(),
        }
    }

    /// Returns `None` when the slot has its initial value.
    pub(crate) fn assigned(&self, table: usize, index: usize) -> Option<&T> {
        let page = self.tables[table].get(index / PAGE)?.as_deref()?;
        Some(&page[index % PAGE].value)
    }

    pub(crate) fn get(&self, table: usize, index: usize) -> T {
        match self.assigned(table, index) {
            Some(value) => value.clone(),
            None => (self.initial)(table, index),
        }
    }

    fn slot(&mut self, table: usize, index: usize) -> Result<&mut Slot<T>, Halt> {
        let initial = self.initial;
        let pages = &mut self.tables[table];
        let number = index / PAGE;
        pages.grow(number + 1, || None)?;
        if pages[number].is_none() {
            self.meters.bytes.keep(PAGE * size_of::<Slot<T>>())?;
        }
        let page = pages[number].get_or_insert_with(|| {
            (number * PAGE..(number + 1) * PAGE)
                .map(|index| Slot {
                    value: initial(table, index),
                    level: 0,
                })
                .collect()
        });
        Ok(&mut page[index % PAGE])
    }

    pub(crate) fn set(
        &mut self,
        table: usize,
        index: usize,
        value: T,
        global: bool,
    ) -> Result<(), Halt> {
        let level = if global { 0 } else { self.marks.len() };
        let slot = self.slot(table, index)?;
        let old = std::mem::replace(slot, Slot { value, level });
        if level != 0 && old.level != level {
            self.meters.saved_values.keep(1)?;
            self.saved.push(Saved {
                table,
                index,
                slot: old,
            })?;
        }
        Ok(())
    }

    pub(crate) fn overwrite(&mut self, table: usize, index: usize, value: T) -> Result<(), Halt> {
        self.slot(table, index)?.value = value;
        Ok(())
    }

    pub(crate) fn enter(&mut self) {
        self.marks.push(self.saved.len());
    }

    pub(crate) fn leave(&mut self) {
        let mark = self.marks.pop().unwrap_or(0);
        while self.saved.len() > mark
            && let Some(Saved { table, index, slot }) = self.saved.pop()
        {
            self.meters.saved_values.release(1);
            if let Some(page) = &mut self.tables[table][index / PAGE]
                && page[index % PAGE].level != 0
            {
                page[index % PAGE] = slot;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scalars {
    IntParam,
    Count,
    CatCode,
    LowerCode,
    UpperCode,
    SpaceFactorCode,
    MathCode,
    DelimiterCode,
    MathFont,
    CurrentFont,
    BoxKind,
    DimenParam,
    Dimen,
    BoxWidth,
    BoxHeight,
    BoxDepth,
}

impl Scalars {
    const COUNT: usize = Scalars::BoxDepth as usize + 1;

    fn is_dimen(self) -> bool {
        self as usize >= Scalars::DimenParam as usize
    }
}

impl From<CodeTable> for Scalars {
    fn from(table: CodeTable) -> Self {
        match table {
            CodeTable::Cat => Scalars::CatCode,
            CodeTable::Lower => Scalars::LowerCode,
            CodeTable::Upper => Scalars::UpperCode,
            CodeTable::SpaceFactor => Scalars::SpaceFactorCode,
            CodeTable::Math => Scalars::MathCode,
            CodeTable::Delimiter => Scalars::DelimiterCode,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Glues {
    Param,
    Skip,
    MuSkip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lists {
    Param,
    Toks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Var {
    Scalar(Scalars, u32),
    Glue(Glues, u32),
    Toks(Lists, u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Int,
    Dimen,
    Glue,
    MuGlue,
    Toks,
}

impl Var {
    pub(crate) fn kind(self) -> Kind {
        match self {
            Var::Scalar(table, _) if table.is_dimen() => Kind::Dimen,
            Var::Scalar(..) => Kind::Int,
            Var::Glue(Glues::Param, index) if index < GlueParam::ThinMuSkip as u32 => Kind::Glue,
            Var::Glue(Glues::Skip, _) => Kind::Glue,
            Var::Glue(..) => Kind::MuGlue,
            Var::Toks(..) => Kind::Toks,
        }
    }
}

impl From<IntParam> for Var {
    fn from(param: IntParam) -> Self {
        Var::Scalar(Scalars::IntParam, param as u32)
    }
}

impl From<DimenParam> for Var {
    fn from(param: DimenParam) -> Self {
        Var::Scalar(Scalars::DimenParam, param as u32)
    }
}

impl From<GlueParam> for Var {
    fn from(param: GlueParam) -> Self {
        Var::Glue(Glues::Param, param as u32)
    }
}

impl From<ToksParam> for Var {
    fn from(param: ToksParam) -> Self {
        Var::Toks(Lists::Param, param as u32)
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Value {
    Int(i32),
    Dimen(i32),
    Glue(Glue),
    MuGlue(Glue),
    Toks(TokenList),
    Font(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoxKind {
    Void,
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Boxed {
    pub(crate) kind: BoxKind,
    width: i32,
    height: i32,
    pub(crate) depth: i32,
}

impl Boxed {
    pub(crate) const fn new(kind: BoxKind) -> Self {
        Boxed {
            kind,
            width: 0,
            height: 0,
            depth: 0,
        }
    }

    fn values(self) -> [(Scalars, i32); 4] {
        [
            (Scalars::BoxKind, self.kind as i32),
            (Scalars::BoxWidth, self.width),
            (Scalars::BoxHeight, self.height),
            (Scalars::BoxDepth, self.depth),
        ]
    }
}

#[derive(Debug)]
pub(crate) struct Vars {
    scalars: Store<i32>,
    glues: Store<Glue>,
    lists: Store<TokenList>,
}

impl Vars {
    pub(crate) fn new(meters: &Meters) -> Self {
        Vars {
            scalars: Store::new(Scalars::COUNT, initial_scalar, meters),
            glues: Store::new(3, |_, _| Glue::default(), meters),
            lists: Store::new(2, |_, _| TokenList::default(), meters),
        }
    }

    pub(crate) fn scalar(&self, table: Scalars, index: u32) -> i32 {
        self.scalars.get(table as usize, index as usize)
    }

    pub(crate) fn cat(&self, ch: char) -> Cat {
        Cat::from_bits(self.scalar(Scalars::CatCode, ch as u32) as u32)
    }

    pub(crate) fn int(&self, param: IntParam) -> i32 {
        self.scalar(Scalars::IntParam, param as u32)
    }

    pub(crate) fn dimen(&self, param: DimenParam) -> i32 {
        self.scalar(Scalars::DimenParam, param as u32)
    }

    pub(crate) fn toks(&self, param: ToksParam) -> TokenList {
        self.lists.get(Lists::Param as usize, param as usize)
    }

    pub(crate) fn get(&self, var: Var) -> Value {
        match (var, var.kind()) {
            (Var::Scalar(table, index), Kind::Dimen) => Value::Dimen(self.scalar(table, index)),
            (Var::Scalar(table, index), _) => Value::Int(self.scalar(table, index)),
            (Var::Glue(table, index), kind) => {
                let glue = self.glues.get(table as usize, index as usize);
                if kind == Kind::Glue {
                    Value::Glue(glue)
                } else {
                    Value::MuGlue(glue)
                }
            }
            (Var::Toks(table, index), _) => {
                Value::Toks(self.lists.get(table as usize, index as usize))
            }
        }
    }

    pub(crate) fn set(&mut self, var: Var, value: Value, global: bool) -> Result<(), Halt> {
        match (var, value) {
            (Var::Scalar(table, index), Value::Int(value) | Value::Dimen(value)) => {
                self.set_scalar(table, index, value, global)
            }
            (Var::Glue(table, index), Value::Glue(glue) | Value::MuGlue(glue)) => {
                let glue = if glue.is_zero() {
                    Glue::default()
                } else {
                    glue
                };
                self.glues.set(table as usize, index as usize, glue, global)
            }
            (Var::Toks(table, index), Value::Toks(list)) => {
                self.lists.set(table as usize, index as usize, list, global)
            }
            _ => {
                debug_assert!(false, "the variable has a different kind than the value");
                Ok(())
            }
        }
    }

    pub(crate) fn set_scalar(
        &mut self,
        table: Scalars,
        index: u32,
        value: i32,
        global: bool,
    ) -> Result<(), Halt> {
        self.scalars
            .set(table as usize, index as usize, value, global)
    }

    pub(crate) fn box_size(size: BoxSize) -> Scalars {
        match size {
            BoxSize::Width => Scalars::BoxWidth,
            BoxSize::Height => Scalars::BoxHeight,
            BoxSize::Depth => Scalars::BoxDepth,
        }
    }

    /// Sets a size of the box in a register, when it has a box. The size
    /// belongs to the box, so no group restores it.
    pub(crate) fn set_box_size(
        &mut self,
        size: BoxSize,
        index: u32,
        value: i32,
    ) -> Result<(), Halt> {
        if self.box_kind(index) == BoxKind::Void {
            return Ok(());
        }
        self.scalars
            .overwrite(Vars::box_size(size) as usize, index as usize, value)
    }

    pub(crate) fn box_kind(&self, index: u32) -> BoxKind {
        match self.scalar(Scalars::BoxKind, index) {
            0 => BoxKind::Void,
            1 => BoxKind::Horizontal,
            _ => BoxKind::Vertical,
        }
    }

    pub(crate) fn boxed(&self, register: u32) -> Boxed {
        Boxed {
            kind: self.box_kind(register),
            width: self.scalar(Scalars::BoxWidth, register),
            height: self.scalar(Scalars::BoxHeight, register),
            depth: self.scalar(Scalars::BoxDepth, register),
        }
    }

    pub(crate) fn set_box(
        &mut self,
        register: u32,
        value: Boxed,
        global: bool,
    ) -> Result<(), Halt> {
        value
            .values()
            .into_iter()
            .try_for_each(|(table, value)| self.set_scalar(table, register, value, global))
    }

    /// Removes the box of a register. No group restores the box.
    pub(crate) fn empty_box(&mut self, register: u32) -> Result<(), Halt> {
        Boxed::new(BoxKind::Void)
            .values()
            .into_iter()
            .try_for_each(|(table, value)| {
                self.scalars
                    .overwrite(table as usize, register as usize, value)
            })
    }

    pub(crate) fn enter(&mut self) {
        self.scalars.enter();
        self.glues.enter();
        self.lists.enter();
    }

    pub(crate) fn leave(&mut self) {
        self.scalars.leave();
        self.glues.leave();
        self.lists.leave();
    }
}

const BIG_POINT: i32 = 65_782;

/// The values that a TeX with no format has, from the TeXbook, chapter 7 and
/// appendix B. The size of a pixel is the value of pdfTeX.
fn initial_scalar(table: usize, index: usize) -> i32 {
    let code = index as i32;
    let ascii = u8::try_from(index).unwrap_or(0);
    if table == Scalars::CatCode as usize {
        let cat = match ascii {
            b'a'..=b'z' | b'A'..=b'Z' => Cat::Letter,
            b'\\' => Cat::Escape,
            b'%' => Cat::Comment,
            b' ' => Cat::Space,
            b'\r' => Cat::EndOfLine,
            0x7f => Cat::Invalid,
            0 if index == 0 => Cat::Ignored,
            _ => Cat::Other,
        };
        cat as i32
    } else if table == Scalars::LowerCode as usize {
        match ascii {
            b'a'..=b'z' | b'A'..=b'Z' => i32::from(ascii.to_ascii_lowercase()),
            _ => 0,
        }
    } else if table == Scalars::UpperCode as usize {
        match ascii {
            b'a'..=b'z' | b'A'..=b'Z' => i32::from(ascii.to_ascii_uppercase()),
            _ => 0,
        }
    } else if table == Scalars::SpaceFactorCode as usize {
        if ascii.is_ascii_uppercase() {
            999
        } else {
            1000
        }
    } else if table == Scalars::MathCode as usize {
        match ascii {
            b'0'..=b'9' => code + 0x7000,
            b'a'..=b'z' | b'A'..=b'Z' => code + 0x7100,
            _ if index < 256 => code,
            _ => 0,
        }
    } else if table == Scalars::DelimiterCode as usize {
        if ascii == b'.' { 0 } else { -1 }
    } else if table == Scalars::IntParam as usize {
        const MAG: usize = IntParam::Mag as usize;
        const TOLERANCE: usize = IntParam::Tolerance as usize;
        const HANG_AFTER: usize = IntParam::HangAfter as usize;
        const DEAD_CYCLES: usize = IntParam::MaxDeadCycles as usize;
        const ESCAPE: usize = IntParam::EscapeChar as usize;
        const END_LINE: usize = IntParam::EndLineChar as usize;
        match index {
            MAG => 1000,
            TOLERANCE => 10_000,
            HANG_AFTER => 1,
            DEAD_CYCLES => 25,
            ESCAPE => i32::from(b'\\'),
            END_LINE => i32::from(b'\r'),
            _ => 0,
        }
    } else if table == Scalars::DimenParam as usize && index == DimenParam::PdfPxDimen as usize {
        BIG_POINT
    } else {
        0
    }
}
