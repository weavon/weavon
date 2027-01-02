use super::*;
use core::ops::Range;
mod context;
mod gap;
mod kern;
mod plan;
mod position;
mod substitute;
pub(crate) use plan::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
/// A positioned glyph in visual order. The cluster covers UTF-8 bytes
/// `start..end`. Offsets are relative to the pen in design units, positive up.
pub struct Glyph {
    pub id: u16,
    pub start: usize,
    pub end: usize,
    pub advance: i32,
    /// Always zero, because text is horizontal.
    pub y_advance: i32,
    pub x: i32,
    pub y: i32,
    /// The number of letters in a ligature.
    pub components: u16,
    /// One-based component index for an associated mark or expansion.
    pub component: u16,
    /// Local association ID shared by a ligature and its marks. Zero means none.
    pub ligature: usize,
    pub source: char,
    pub form: Tag,
    pub level: u8,
    pub(crate) state: State,
}

/// The GDEF classes of a glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Class {
    #[default]
    None,
    Base,
    Ligature,
    Mark,
    Component,
}

/// How lookups see a default ignorable character until a lookup replaces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Veil {
    #[default]
    Visible,
    Hidden,
    Joiner,
    NonJoiner,
    /// Tags and Mongolian selectors block substitutions.
    Selector,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Link {
    pub parent: usize,
    pub mark: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct State {
    pub mask: u32,
    pub syllable: u32,
    pub class: Class,
    pub veil: Veil,
    pub role: shape::Role,
    pub place: shape::Place,
    /// A variation selector chose the glyph, so it joins no accent.
    pub chosen: bool,
    pub ligated: bool,
    pub expanded: bool,
    /// The mark sits between two letters of a ligature.
    pub held: bool,
    pub link: Option<Link>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Options<'a> {
    /// OpenType LangSys tag, such as `*b"TRK "`.
    pub language: Option<Tag>,
    /// Zero disables a tag. Positive values select one-based alternates.
    pub features: &'a [(Tag, u16)],
    /// True forces RTL, false forces LTR, and None detects each paragraph.
    pub direction: Option<bool>,
    pub compress_cjk: bool,
    /// Pixels per em for device deltas, converted to design units.
    pub ppem: Option<u16>,
}

#[derive(Clone, Copy)]
struct Lookup<'a> {
    table: Table<'a>,
    kind: u16,
    flags: u16,
    set: u16,
}
impl<'a> Lookup<'a> {
    fn read(list: Table<'a>, index: usize) -> Result<Self> {
        let table = list.item(0, index)?;
        let flags = table.u(2)?;
        let set = if flags & 16 != 0 {
            table.u(6 + 2 * table.n(4)?)?
        } else {
            0
        };
        Ok(Self {
            kind: table.u(0)?,
            table,
            flags,
            set,
        })
    }
    fn part(self, i: usize, pos: bool) -> Result<(u16, Table<'a>)> {
        let t = self.table.item(4, i)?;
        let ext = if pos { 9 } else { 7 };
        if self.kind != ext {
            return Ok((self.kind, t));
        }
        if t.u(0)? != 1 || t.u(2)? == ext {
            return Err(Error::Invalid);
        }
        Ok((t.u(2)?, t.wide(4)?))
    }
    /// Report whether a lookup runs from the end of the text. A contextual rule
    /// cannot start such a lookup.
    fn reverse(self, pos: bool) -> Result<bool> {
        Ok(!pos && self.table.n(4)? > 0 && self.part(0, false)?.0 == 8)
    }
    /// The coverage table of the first glyph that a subtable matches.
    fn start(self, i: usize, pos: bool) -> Result<Table<'a>> {
        let (kind, t) = self.part(i, pos)?;
        let context = if pos { 7 } else { 5 };
        if t.u(0)? != 3 || kind != context && kind != context + 1 {
            t.sub(2)
        } else if kind == context {
            t.sub(6)
        } else {
            t.sub(6 + 2 * t.n(2)?)
        }
    }
}

pub(crate) struct Run<'a, 'b> {
    pub font: &'b Font<'a>,
    pub glyphs: Vec<Glyph>,
    /// The unused part of `glyphs`. It is empty except during a substitution.
    pub gap: Range<usize>,
    pub ligatures: usize,
    pub rtl: bool,
    pub ppem: Option<u16>,
    /// Matched positions of the contextual rules in progress.
    pub trail: Vec<usize>,
    /// For each subtable of the current lookup, the glyphs that it can match.
    pub starts: Vec<Glyphs>,
}

/// A set of glyphs by the low seven bits of their IDs. It can contain more
/// glyphs than the table it was made from, never fewer.
#[derive(Clone, Copy)]
pub(crate) struct Glyphs(u128);
impl Glyphs {
    const ALL: Self = Self(u128::MAX);
    fn contains(self, g: u16) -> bool {
        self.0 >> (g & 127) & 1 != 0
    }
    /// Read a coverage table with at most `limit` entries.
    fn read(t: Table<'_>, limit: usize, f: &mut Fuel) -> Result<Self> {
        let (kind, n) = (t.u(0)?, t.n(2)?);
        if n > limit || !matches!(kind, 1 | 2) {
            return Ok(Self::ALL);
        }
        f.step(1 + n / 8)?;
        let mut set = 0u128;
        for i in 0..n {
            let (first, last) = if kind == 1 {
                let g = t.u(4 + 2 * i)?;
                (g, g)
            } else {
                (t.u(4 + 6 * i)?, t.u(6 + 6 * i)?)
            };
            let more = u32::from(last.saturating_sub(first)).min(127);
            set |= (u128::MAX >> (127 - more)).rotate_left(u32::from(first & 127))
        }
        Ok(Self(set))
    }
}

/// The part of a rule that a glyph is matched against.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Input,
    Context,
}
#[derive(Clone, Copy)]
struct Step {
    at: usize,
    back: bool,
    phase: Phase,
}
impl Step {
    fn input(at: usize) -> Self {
        Self {
            at,
            back: false,
            phase: Phase::Input,
        }
    }
}

struct Vm<'a, 'b, 'c> {
    run: &'c mut Run<'a, 'b>,
    list: Table<'a>,
    pos: bool,
    active: Active,
}
impl<'a> Run<'a, '_> {
    /// Apply one planned lookup to every glyph that carries its mask.
    pub fn apply(
        &mut self,
        list: Table<'a>,
        pos: bool,
        active: Active,
        f: &mut Fuel,
    ) -> Result<()> {
        let lookup = Lookup::read(list, active.index.into())?;
        let reverse = lookup.reverse(pos)?;
        let count = lookup.table.n(4)?;
        let limit = self.glyphs.len();
        let mut any = Glyphs(0);
        self.starts.clear();
        grow(&mut self.starts, count, f)?;
        for i in 0..count {
            f.step(1)?;
            let start = lookup.start(i, pos);
            let set = start.and_then(|t| Glyphs::read(t, limit, f));
            let set = set.unwrap_or(Glyphs::ALL);
            any.0 |= set.0;
            self.starts.push(set)
        }
        let mut vm = Vm {
            run: self,
            list,
            pos,
            active,
        };
        let mut cur = if reverse { vm.run.len() } else { 0 };
        while if reverse { cur > 0 } else { cur < vm.run.len() } {
            f.step(1)?;
            if reverse {
                cur -= 1
            }
            let g = vm.run.glyph(cur);
            let wanted = any.contains(g.id) && g.state.mask & active.mask != 0;
            let next = if wanted && !vm.skip(lookup, cur)? {
                vm.start(lookup, cur, f)?
            } else {
                None
            };
            if !reverse {
                cur = next.unwrap_or(cur + 1)
            }
        }
        self.close(f)
    }
    /// Join the clusters of the glyphs in `from..to`, with every other glyph of
    /// the first and the last of them.
    pub fn merge(&mut self, mut from: usize, to: usize, f: &mut Fuel) -> Result<()> {
        let mut to = to.min(self.len());
        if to < from + 2 {
            return Ok(());
        }
        let (first, last) = (self.glyph(from).start, self.glyph(to - 1).start);
        while from > 0 && self.glyph(from - 1).start == first {
            from -= 1
        }
        while to < self.len() && self.glyph(to).start == last {
            to += 1
        }
        f.step(to - from)?;
        let start = (from..to).fold(first, |a, i| a.min(self.glyph(i).start));
        for i in from..to {
            self.glyph_mut(i).start = start
        }
        Ok(())
    }
    /// Report whether a lookup consumes exactly the glyphs of this run.
    pub fn consumes(&mut self, list: Table<'a>, active: Active, f: &mut Fuel) -> Result<bool> {
        let lookup = Lookup::read(list, active.index.into())?;
        let count = self.len();
        let mut vm = Vm {
            run: self,
            list,
            pos: false,
            active,
        };
        let end = vm.execute(lookup, 0, f)?;
        let after = self.len();
        self.close(f)?;
        Ok(end.is_some_and(|end| end == after && (after == 1 || after == count)))
    }
}
impl<'a> Vm<'a, '_, '_> {
    fn skip(&self, l: Lookup<'a>, i: usize) -> Result<bool> {
        if l.flags & 0xff1e == 0 {
            return Ok(false);
        }
        let g = self.run.glyph(i);
        let bit = match g.state.class {
            Class::Base => 2,
            Class::Ligature => 4,
            Class::Mark => 8,
            Class::None | Class::Component => return Ok(false),
        };
        if l.flags & bit != 0 {
            return Ok(true);
        }
        if g.state.class == Class::Mark {
            if l.flags & 16 != 0 {
                return Ok(!self.run.font.mark_set(l.set, g.id)?);
            }
            if l.flags >> 8 != 0 {
                return Ok(self.run.font.mark_class(g.id)? != l.flags >> 8);
            }
        }
        Ok(false)
    }
    fn unseen(&self, veil: Veil, phase: Phase) -> bool {
        match veil {
            Veil::Visible => false,
            Veil::Hidden => true,
            Veil::Joiner => {
                self.active.joiners == Joiners::Pass || phase == Phase::Context && !self.pos
            }
            Veil::NonJoiner => {
                self.pos || phase == Phase::Context && self.active.joiners != Joiners::Stop
            }
            Veil::Selector => self.pos,
        }
    }
    /// Test the next glyph that the lookup can see. An ignorable glyph is
    /// passed over unless the rule names it.
    fn seek(
        &self,
        l: Lookup<'a>,
        step: Step,
        f: &mut Fuel,
        test: impl Fn(&Glyph) -> Result<bool>,
    ) -> Result<Option<usize>> {
        let mut at = step.at;
        let syllable = self.run.glyph(at).state.syllable;
        loop {
            f.step(1)?;
            if step.back {
                if at == 0 {
                    return Ok(None);
                }
                at -= 1
            } else {
                at += 1;
                if at >= self.run.len() {
                    return Ok(None);
                }
            }
            if self.skip(l, at)? {
                continue;
            }
            let g = self.run.glyph(at);
            if self.active.local && g.state.syllable != syllable {
                return Ok(None);
            }
            let wanted = step.phase == Phase::Context || g.state.mask & self.active.mask != 0;
            if wanted && test(g)? {
                return Ok(Some(at));
            }
            if !self.unseen(g.state.veil, step.phase) {
                return Ok(None);
            }
        }
    }
    /// Apply the first matching subtable of the planned lookup.
    fn start(&mut self, l: Lookup<'a>, at: usize, f: &mut Fuel) -> Result<Option<usize>> {
        let g = self.run.glyph(at).id;
        f.step(self.run.starts.len() / 8)?;
        for i in 0..self.run.starts.len() {
            if self.run.starts[i].contains(g) {
                let end = nested(f, |f| self.subtable(l, i, at, f))?;
                if end.is_some() {
                    return Ok(end);
                }
            }
        }
        Ok(None)
    }
    /// Apply the first matching subtable of any lookup.
    fn execute(&mut self, l: Lookup<'a>, at: usize, f: &mut Fuel) -> Result<Option<usize>> {
        nested(f, |f| {
            for i in 0..l.table.n(4)? {
                let end = self.subtable(l, i, at, f)?;
                if end.is_some() {
                    return Ok(end);
                }
            }
            Ok(None)
        })
    }
    fn subtable(
        &mut self,
        l: Lookup<'a>,
        i: usize,
        at: usize,
        f: &mut Fuel,
    ) -> Result<Option<usize>> {
        f.step(1)?;
        let (kind, t) = l.part(i, self.pos)?;
        let context = if self.pos { 7 } else { 5 };
        if kind == context || kind == context + 1 {
            return self.context(l, t, at, kind != context, f);
        }
        let g = self.run.glyph(at).id;
        let Some(ix) = t.sub(2)?.coverage(g)? else {
            return Ok(None);
        };
        let hit = Hit { l, t, at, ix };
        if self.pos {
            self.position(kind, hit, f)
        } else {
            self.substitute(kind, hit, f)
        }
    }
}
#[derive(Clone, Copy)]
struct Hit<'a> {
    l: Lookup<'a>,
    t: Table<'a>,
    at: usize,
    ix: usize,
}
