#![forbid(unsafe_code)]
#![no_std]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

extern crate alloc;

use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::String,
    vec,
    vec::Vec,
};
pub use weavon_base::{
    BoundedVec, BudgetError, Fuel,
    hash::{Digest32, Sha256},
};
pub use weavon_drawingml::{DrawingError, LabelMeasurer};
use weavon_flow as flow;
pub use weavon_flow::{
    BboxSp, KinsokuMode, PageMarginsSp, SP_PER_PT, Sp, SpreadLayout, TextDirection,
};
pub use weavon_office_metrics::{Compat, LineBox, TextStyle};

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Invalid(&'static str),
    Arithmetic,
    MissingGlyph,
    ClippedInk,
    Unbreakable,
    LabelCollision,
    Overset,
    SurplusTarget,
    IncompleteDomain,
    Mismatch,
    Budget(BudgetError),
    Flow(flow::FlowError),
    Wire(flow::WireError),
    Drawing(DrawingError),
    Proof(weavon_proof_check::Error),
}
pub type Result<T> = core::result::Result<T, Error>;
impl From<BudgetError> for Error {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}
impl From<flow::FlowError> for Error {
    fn from(e: flow::FlowError) -> Self {
        match e {
            flow::FlowError::Budget(b) => Self::Budget(b),
            _ => Self::Flow(e),
        }
    }
}
impl From<flow::WireError> for Error {
    fn from(e: flow::WireError) -> Self {
        Self::Wire(e)
    }
}
impl From<DrawingError> for Error {
    fn from(e: DrawingError) -> Self {
        match e {
            DrawingError::Budget(b) => Self::Budget(b),
            _ => Self::Drawing(e),
        }
    }
}
impl From<weavon_proof_check::Error> for Error {
    fn from(e: weavon_proof_check::Error) -> Self {
        Self::Proof(e)
    }
}

fn require(condition: bool, why: &'static str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error::Invalid(why))
    }
}
fn add(a: Sp, b: Sp) -> Result<Sp> {
    a.checked_add(b).ok_or(Error::Arithmetic)
}
fn sub(a: Sp, b: Sp) -> Result<Sp> {
    a.checked_sub(b).ok_or(Error::Arithmetic)
}
fn ratio(x: i64, n: i64, d: u64) -> Result<i64> {
    let v = i128::from(x) * i128::from(n);
    let d = i128::from(d);
    i64::try_from(
        (v + v.signum() * (d / 2))
            .checked_div(d)
            .ok_or(Error::Arithmetic)?,
    )
    .map_err(|_| Error::Arithmetic)
}
fn charge(f: &mut Fuel, bytes: usize, n: usize) -> Result<()> {
    f.reserve(bytes.checked_mul(n).ok_or(Error::Arithmetic)?)?;
    Ok(())
}

fn portable<T>(
    f: &mut Fuel,
    bytes: usize,
    operation: impl FnOnce(&mut Fuel) -> Result<T>,
) -> Result<T> {
    let start = f.bytes_left();
    if start < bytes {
        return Err(Error::Budget(BudgetError::BytesExhausted));
    }
    let result = operation(f);
    let consumed = start - f.bytes_left();
    f.reserve(bytes.saturating_sub(consumed))?;
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Axis {
    pub first: i64,
    pub last: i64,
    pub step: u64,
    pub denominator: u64,
}
impl Axis {
    pub const fn fixed(value: i64, denominator: u64) -> Self {
        Self {
            first: value,
            last: value,
            step: 1,
            denominator,
        }
    }
    fn validate(self, lo: i64, hi: i64) -> Result<()> {
        let d = i128::from(self.denominator);
        require(
            d > 0
                && self.step > 0
                && self.first <= self.last
                && i128::from(self.first) * 100 >= d * i128::from(lo)
                && i128::from(self.last) * 100 <= d * i128::from(hi),
            "axis range or precision",
        )
    }
    pub fn values(self) -> impl Iterator<Item = i64> {
        core::iter::successors(
            (self.first <= self.last && self.step != 0).then_some(self.first),
            move |&x| {
                (x < self.last).then(|| {
                    (i128::from(x) + i128::from(self.step)).min(i128::from(self.last)) as i64
                })
            },
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Domain {
    pub hz_scale: Axis,
    pub tracking: Axis,
    pub leading: Axis,
    pub policy: Digest32,
}
impl Default for Domain {
    fn default() -> Self {
        Self {
            hz_scale: Axis::fixed(10000, 10000),
            tracking: Axis::fixed(0, 1000),
            leading: Axis::fixed(10000, 10000),
            policy: Sha256::digest(b"fit.v1.nearest.half-away"),
        }
    }
}
impl Domain {
    pub fn validate(&self) -> Result<()> {
        self.hz_scale.validate(95, 105)?;
        self.tracking.validate(-5, 5)?;
        self.leading.validate(85, 120)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Setting {
    pub hz_scale: i64,
    pub tracking: i64,
    pub leading: i64,
}
#[derive(Clone, Copy)]
struct Micro<'a> {
    at: Setting,
    domain: &'a Domain,
}
impl Micro<'_> {
    fn scale(self, x: Sp) -> Result<Sp> {
        Ok(Sp(ratio(
            x.0,
            self.at.hz_scale,
            self.domain.hz_scale.denominator,
        )?))
    }
    fn track(self, em: Sp) -> Result<Sp> {
        Ok(Sp(ratio(
            em.0,
            self.at.tracking,
            self.domain.tracking.denominator,
        )?))
    }
    fn height(self, h: Sp) -> Result<Sp> {
        Ok(Sp(ratio(
            h.0,
            self.at.leading,
            self.domain.leading.denominator,
        )?
        .max(1)))
    }
    fn cost(self, weight: u64) -> Result<u128> {
        let point = flow::MicroTypographyChoice {
            hz_scale_bps: ratio(10000, self.at.hz_scale, self.domain.hz_scale.denominator)? as i32,
            tracking_milli_em: ratio(1000, self.at.tracking, self.domain.tracking.denominator)?
                as i32,
            leading_bps: ratio(10000, self.at.leading, self.domain.leading.denominator)? as i32,
        };
        Ok(u128::from(point.distortion_cost(1)) * u128::from(weight))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SlotId(pub String);
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CandidateId(pub String);
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Choice {
    pub slot: SlotId,
    pub candidate: CandidateId,
}
impl Choice {
    pub fn key(&self) -> String {
        format!("{}:{}", self.slot.0, self.candidate.0)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Language {
    En,
    De,
    Ja,
    Ar,
}
impl Language {
    pub const fn tag(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::De => "de",
            Self::Ja => "ja",
            Self::Ar => "ar",
        }
    }
    pub const fn direction(self) -> TextDirection {
        if matches!(self, Self::Ar) {
            TextDirection::Rtl
        } else {
            TextDirection::Ltr
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub choice: Choice,
    pub text: String,
    pub language: Language,
    pub penalty: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inline {
    Literal(String),
    Slot(SlotId),
    Nonbreaking(String),
    Ruby { base: String, reading: String },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paragraph {
    pub language: Language,
    pub content: Vec<Inline>,
}
impl Paragraph {
    pub fn literal(language: Language, s: impl Into<String>) -> Self {
        Self {
            language,
            content: vec![Inline::Literal(s.into())],
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub span: usize,
    pub paragraph: Paragraph,
    pub inset: Sp,
    pub nested: Option<BoxTable>,
}
pub type BoxTable = alloc::boxed::Box<Table>;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub rows: Vec<Vec<Cell>>,
    pub header_rows: usize,
    pub split_rows: bool,
    pub widths: Vec<Sp>,
    pub grids_twips: Vec<Vec<i64>>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chart {
    pub xml: String,
    pub sizes: Vec<(Sp, Sp)>,
    pub mirror_categories: bool,
    pub required_labels: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
    Chart(Chart),
    Fixed { width: Sp, height: Sp },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    End,
    Center,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub id: String,
    pub page: usize,
    pub bounds: BboxSp,
    pub alignment: Align,
    pub contour: Vec<BboxSp>,
    pub clip: Option<BboxSp>,
    pub connector: Vec<(Sp, Sp)>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Design {
    pub spread: SpreadLayout,
    pub capacities: Vec<Sp>,
    pub anchors: Vec<Anchor>,
}
impl Design {
    pub fn margins(&self, page: usize) -> PageMarginsSp {
        if (page % 2 == 1) != (self.spread.direction == TextDirection::Rtl) {
            self.spread.right_page_margins
        } else {
            self.spread.left_page_margins
        }
    }
    pub fn width(&self) -> Result<Sp> {
        let m = self.margins(1);
        sub(sub(self.spread.page_width, m.left)?, m.right)
    }
    pub fn capacity(&self, page: usize) -> Result<Sp> {
        self.capacities
            .get(page.checked_sub(1).ok_or(Error::Arithmetic)?)
            .or_else(|| self.capacities.last())
            .copied()
            .ok_or(Error::Invalid("empty capacities"))
    }
    pub fn reflected(&self) -> Result<Self> {
        let mut result = self.clone();
        result.spread = flow::mirror_spread(self.spread);
        for a in &mut result.anchors {
            let flip = |b| flow::mirror_bbox(b, self.spread.page_width);
            a.bounds = flip(a.bounds)?;
            a.clip = a.clip.map(flip).transpose()?;
            for b in &mut a.contour {
                *b = flip(*b)?;
            }
            for (x, y) in &mut a.connector {
                *x = flip(BboxSp::new(*x, *y, Sp::ZERO, Sp::ZERO)?)?.x;
            }
            a.alignment = match a.alignment {
                Align::Start => Align::End,
                Align::End => Align::Start,
                Align::Center => Align::Center,
            };
        }
        Ok(result)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    pub mirror_spreads: bool,
    pub kinsoku: KinsokuMode,
    pub allow_blanks: bool,
    pub looseness: Vec<i32>,
    pub looseness_cost: u64,
    pub micro_weight: u64,
    pub optical_limit: Sp,
    pub em: Sp,
    pub family: String,
    pub fallback: String,
    pub compat: Compat,
    pub grid_600dpi: bool,
    pub font_digest: Digest32,
    pub dictionary: BTreeMap<String, Vec<usize>>,
}
pub trait HyphenationDictionary {
    fn german_breaks(&self, word: &str) -> Option<&[usize]>;
}
impl HyphenationDictionary for BTreeMap<String, Vec<usize>> {
    fn german_breaks(&self, word: &str) -> Option<&[usize]> {
        self.get(word).map(Vec::as_slice)
    }
}
fn check_breaks(word: &str, cuts: &[usize]) -> Result<()> {
    let mut boundaries = grapheme_boundaries(word);
    require(
        cuts.iter()
            .all(|&i| i > 0 && i < word.len() && boundaries.find(|&at| at >= i) == Some(i)),
        "dictionary offsets",
    )
}
impl Policy {
    pub fn pin_word(
        &mut self,
        dictionary: &dyn HyphenationDictionary,
        word: &str,
        f: &mut Fuel,
    ) -> Result<()> {
        f.step(word.len())?;
        if let Some(cuts) = dictionary.german_breaks(word) {
            check_breaks(word, cuts)?;
            charge(f, 8, cuts.len())?;
            f.reserve(word.len())?;
            self.dictionary.insert(word.into(), cuts.to_vec());
        } else {
            self.dictionary.remove(word);
        }
        Ok(())
    }
    pub fn new(em: Sp, font_digest: Digest32) -> Self {
        Self {
            mirror_spreads: false,
            kinsoku: KinsokuMode::Strict,
            allow_blanks: false,
            looseness: vec![0],
            looseness_cost: 1,
            micro_weight: 1,
            optical_limit: Sp::ZERO,
            em,
            family: "Calibri".into(),
            fallback: "Noto".into(),
            compat: Compat::default(),
            grid_600dpi: false,
            font_digest,
            dictionary: BTreeMap::new(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedFit {
    pub source: Vec<u8>,
    pub revision: String,
    pub generation: u64,
    pub language: Language,
    pub target: usize,
    pub design: Design,
    pub policy: Policy,
    pub blocks: Vec<Block>,
    pub candidates: Vec<Candidate>,
}
type Assignment<'a> = BTreeMap<&'a SlotId, &'a Candidate>;
type Slots<'a> = Vec<(&'a SlotId, Vec<&'a Candidate>)>;
fn valid_line(s: &str) -> bool {
    !s.trim().is_empty()
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}
fn id(s: &str, max: usize, colon: bool) -> bool {
    s.len() <= max
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_./-".contains(&c) || colon && c == b':')
}
fn paragraph_slots<'a>(
    p: &'a Paragraph,
    slots: &mut BTreeSet<&'a SlotId>,
    f: &mut Fuel,
) -> Result<()> {
    require(!p.content.is_empty(), "empty paragraph")?;
    for run in &p.content {
        f.step(1)?;
        match run {
            Inline::Slot(s) => {
                slots.insert(s);
            }
            Inline::Literal(s) | Inline::Nonbreaking(s) => require(
                !s.is_empty()
                    && !s
                        .chars()
                        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')),
                "literal",
            )?,
            Inline::Ruby { base, reading } => {
                require(valid_line(base) && valid_line(reading), "ruby")?
            }
        }
    }
    Ok(())
}
fn table_slots<'a>(t: &'a Table, slots: &mut BTreeSet<&'a SlotId>, f: &mut Fuel) -> Result<()> {
    require(
        !t.rows.is_empty() && t.header_rows < t.rows.len() && t.widths.iter().all(|s| s.0 > 0),
        "table",
    )?;
    let mut columns = None;
    for row in &t.rows {
        let mut n = 0usize;
        for cell in row {
            n = n.checked_add(cell.span).ok_or(Error::Arithmetic)?;
            require(cell.span > 0 && cell.inset.0 >= 0 && n <= 65535, "cell")?;
            paragraph_slots(&cell.paragraph, slots, f)?;
            if let Some(child) = &cell.nested {
                require(f.depth() < 24, "table depth")?;
                f.enter()?;
                let result = table_slots(child, slots, f);
                f.leave()?;
                result?;
            }
        }
        require(n > 0 && *columns.get_or_insert(n) == n, "row span")?;
    }
    for g in &t.grids_twips {
        require(
            Some(g.len()) == columns
                && g.iter().all(|&w| w > 0)
                && g.iter().try_fold(0i64, |a, b| a.checked_add(*b)).is_some(),
            "grid",
        )?;
    }
    Ok(())
}
impl ValidatedFit {
    fn validate<'a>(&'a self, d: &Domain, f: &mut Fuel) -> Result<Slots<'a>> {
        f.step(1)?;
        d.validate()?;
        let p = &self.policy;
        let design = &self.design;
        require(
            !self.source.is_empty()
                && id(&self.revision, 122, true)
                && self.target > 0
                && self.target < u64::MAX as usize
                && !self.blocks.is_empty(),
            "source or target",
        )?;
        charge(f, 8, self.target)?;
        require(
            design.spread.direction == TextDirection::Ltr
                && (self.language == Language::Ar) == p.mirror_spreads,
            "spread direction",
        )?;
        require(
            p.em.0 > 0
                && p.em.0 <= 1 << 50
                && valid_line(&p.family)
                && valid_line(&p.fallback)
                && p.optical_limit.0 >= 0
                && p.looseness.contains(&0),
            "policy",
        )?;
        for (word, cuts) in &p.dictionary {
            f.step(1 + cuts.len() + word.len())?;
            check_breaks(word, cuts)?;
        }
        let width = design.width()?;
        let s = design.spread;
        require(
            width.0 > 0 && s.page_height.0 > 0 && !design.capacities.is_empty(),
            "frame",
        )?;
        for m in [s.left_page_margins, s.right_page_margins] {
            require(
                [m.left, m.right, m.top, m.bottom].iter().all(|v| v.0 >= 0)
                    && sub(sub(s.page_width, m.left)?, m.right)? == width,
                "margins",
            )?;
            let h = sub(sub(s.page_height, m.top)?, m.bottom)?;
            require(
                design.capacities.iter().all(|&v| v.0 > 0 && v <= h),
                "capacity",
            )?;
        }
        let mut ids = BTreeSet::new();
        for a in &design.anchors {
            require(
                a.page > 0 && valid_line(&a.id) && ids.insert(&a.id),
                "anchor",
            )?;
            for b in core::iter::once(&a.bounds)
                .chain(a.contour.iter())
                .chain(a.clip.iter())
            {
                require(
                    b.x.0 >= 0
                        && b.y.0 >= 0
                        && b.width.0 >= 0
                        && b.height.0 >= 0
                        && b.right().is_some_and(|x| x <= s.page_width)
                        && b.bottom().is_some_and(|y| y <= s.page_height),
                    "anchor geometry",
                )?;
            }
            require(
                a.connector
                    .iter()
                    .all(|&(x, y)| x.0 >= 0 && x <= s.page_width && y.0 >= 0 && y <= s.page_height),
                "connector",
            )?;
        }
        let mut required = BTreeSet::new();
        for block in &self.blocks {
            f.step(1)?;
            match block {
                Block::Paragraph(para) => paragraph_slots(para, &mut required, f)?,
                Block::Table(t) => table_slots(t, &mut required, f)?,
                Block::Chart(c) => require(
                    !c.xml.is_empty()
                        && !c.sizes.is_empty()
                        && c.sizes.iter().all(|(w, h)| w.0 > 0 && h.0 > 0),
                    "chart",
                )?,
                Block::Fixed { width, height } => {
                    require(width.0 > 0 && height.0 > 0, "fixed box")?
                }
            }
        }
        let mut groups: BTreeMap<&SlotId, Vec<&Candidate>> = BTreeMap::new();
        for c in &self.candidates {
            f.step(1)?;
            let key = &c.choice;
            require(
                id(&key.slot.0, 63, false)
                    && id(&key.candidate.0, 64, true)
                    && key.candidate.0.starts_with("cand_")
                    && key.candidate.0.len() > 5
                    && valid_line(&c.text)
                    && required.contains(&key.slot),
                "wording",
            )?;
            groups.entry(&key.slot).or_default().push(c);
        }
        require(groups.len() == required.len(), "missing wording")?;
        let mut groups: Slots = groups.into_iter().collect();
        for (_, g) in &mut groups {
            g.sort_by_key(|c| &c.choice.candidate);
            require(
                g.windows(2).all(|w| w[0].choice != w[1].choice),
                "duplicate wording",
            )?;
        }
        groups.sort_by_key(|(slot, g)| (g.len(), *slot));
        Ok(groups)
    }
}

mod shape;
pub use shape::*;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub shaped_clusters: usize,
    pub transitions: usize,
    pub cache_hits: usize,
    pub bound_evaluations: usize,
    pub max_frontier_width: usize,
    pub fuel_steps: usize,
    pub tuples: usize,
}
mod bidi;
mod properties;
pub use bidi::*;
mod grapheme;
pub use grapheme::grapheme_boundaries;
mod breaks;
mod paragraph;
mod text;
pub use paragraph::*;
mod objects;
pub use objects::*;

fn product(
    sizes: &[usize],
    f: &mut Fuel,
    mut visit: impl FnMut(&[usize], &mut Fuel) -> Result<()>,
) -> Result<()> {
    if sizes.contains(&0) {
        return Ok(());
    }
    charge(f, 8, sizes.len())?;
    let mut at = vec![0; sizes.len()];
    loop {
        f.step(1 + sizes.len())?;
        visit(&at, f)?;
        let mut i = sizes.len();
        loop {
            if i == 0 {
                return Ok(());
            }
            i -= 1;
            at[i] += 1;
            if at[i] < sizes[i] {
                break;
            }
            at[i] = 0;
        }
    }
}
mod search;
pub use search::*;
mod encode;
mod proof;
pub use proof::*;
