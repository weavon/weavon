mod image;
mod run;
use crate::origins::{Interner, Origin};
use crate::{BudgetError, Digest32, Error, Fuel, Result, charge, scoped};
pub use image::Image;
pub use run::{
    Auxiliary, Converged, Job, Pass, PassOutput, TapOff, TeXPassRunner, converge_job, run_pass,
    tap_off,
};
use std::collections::{BTreeMap, BTreeSet};
pub use weavon_accessible_math::mathml::{Display, MathNode};

pub type TapError = Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Document,
    Section(u8),
    Paragraph,
    List,
    OrderedList,
    ListItem,
    Table,
    TableHeader,
    TableBody,
    TableRow,
    TableCell,
    Caption,
    Figure,
    Footnote,
    Float,
    Bibliography,
    BibItem,
    Equation,
    Abstract,
    Title,
    Author,
    Columns(u8),
    Box,
}

#[derive(Clone, Copy, Debug)]
pub enum MathView<'a> {
    Executed {
        tree: &'a MathNode,
        source: Option<&'a str>,
    },
    Boxed {
        version: u32,
        display: Display,
        source: &'a str,
        outline: Digest32,
    },
    Unresolved {
        reason: &'a str,
        source: &'a str,
        outline: Digest32,
    },
}

/// Why a mark is on the page.
///
/// The first three kinds paint a logical token. The last three have no logical
/// owner. They stay out of the HTML, and the page report counts them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementKind {
    Content,
    PaginationRepeat,
    HyphenationPresentation,
    /// Material that the output routine adds above the text, such as a running title.
    Header,
    /// Material that the output routine adds below the text, such as a page number.
    Footer,
    /// Paint with no text meaning, such as a footnote rule or a table line.
    Artifact,
}

impl PlacementKind {
    /// The mark paints a logical token, so it needs a logical ID.
    pub const fn has_owner(self) -> bool {
        matches!(
            self,
            Self::Content | Self::PaginationRepeat | Self::HyphenationPresentation
        )
    }
}

/// One painted atom.
///
/// The bounds and the six matrix numbers are the decimals that the PDF writer
/// prints, rounded to the nearest 1/65536 with ties away from zero.
#[derive(Clone, Copy, Debug)]
pub struct Placement<'a> {
    pub atom_id: &'a str,
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
    pub transform: [i64; 6],
    pub sequence: u64,
    pub kind: PlacementKind,
    pub copy: Option<u64>,
    /// The text of the mark. A rule or another atom without glyphs has none.
    pub text: &'a str,
}

pub const SCALE: i64 = 65536;
pub const IDENTITY: [i64; 6] = [SCALE, 0, 0, SCALE, 0, 0];

#[derive(Clone, Copy, Debug)]
pub enum Meaning<'a> {
    Open(u64, Role, Origin),
    Close(u64),
    Word(u64, &'a str, Origin),
    Formula(u64, MathView<'a>, Origin),
    Label(u64, &'a str),
    Reference(u64, &'a str),
    Citation(u64, &'a str),
    FigureAlt(u64, &'a str, Origin),
    /// The image that the figure shows, as a relative path and its exact bytes.
    /// PNG, JPEG, GIF, WebP, AVIF and SVG are valid.
    FigureImage(u64, &'a str, &'a [u8]),
    /// The token touches the token before it. Without this event, a space
    /// separates two tokens of one line.
    Join(u64),
    /// A mark, its logical owner and its page. A header, a footer or an
    /// artifact has no owner.
    Ship(Option<u64>, u32, Placement<'a>),
    Discard(u64),
    AdditionalOrigin(u64, Origin),
}

pub trait StomachTap {
    fn emit(&mut self, event: Meaning<'_>) -> std::result::Result<(), TapError>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Composite {
    ArgMax,
    ArgMin,
    Coloneqq,
}

#[derive(Debug)]
pub(crate) enum Record {
    Open(u64, Role, Origin),
    Close,
    Word(u64, String, Origin),
    Formula(u64, MathNode, Option<String>, Origin),
    Unknown(u64, Error),
    Label(u64, String),
    Reference(u64, String, bool),
    Alt(u64, String, Origin),
    Image(u64, Image),
    Join(u64),
    Extra(u64, Origin),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
    pub logical: Option<u64>,
    pub page: u32,
    pub atom_id: String,
    pub bounds: [i64; 4],
    pub transform: [i64; 6],
    pub sequence: u64,
    pub kind: PlacementKind,
    pub copy: Option<u64>,
    pub text: String,
}

#[derive(Default)]
struct Capture<'a> {
    interner: Interner<'a>,
    records: Vec<Record>,
    stack: Vec<u64>,
    ids: BTreeSet<u64>,
    copies: BTreeMap<u64, u64>,
    discarded: BTreeSet<u64>,
    placements: Vec<Occurrence>,
    failed: Option<Error>,
}

fn printable(s: &str, f: &mut Fuel) -> Result<String> {
    charge(f, s.len(), 2)?;
    if s.contains(char::is_control) {
        return Err(Error::InvalidStructure);
    }
    Ok(s.to_owned())
}

fn text(s: &str, f: &mut Fuel) -> Result<String> {
    if s.trim().is_empty() {
        return Err(Error::InvalidStructure);
    }
    printable(s, f)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Free,
    Table,
    Row,
}

/// Charges the fuel for a formula and refuses a tree that MathML does not permit.
pub(crate) fn check_math(node: &MathNode, f: &mut Fuel) -> Result<()> {
    check_node(node, Slot::Free, 0, f)
}

fn check_node(node: &MathNode, slot: Slot, depth: u32, f: &mut Fuel) -> Result<()> {
    use MathNode::*;
    if depth > 48 {
        return Err(BudgetError::DepthExceeded.into());
    }
    charge(f, 1, 8192)?;
    let (expected, inner) = match node {
        Intent { .. } => (slot, slot),
        Mtr(_) => (Slot::Table, Slot::Row),
        Mtd(_) => (Slot::Row, Slot::Free),
        Mtable(_) => (Slot::Free, Slot::Table),
        _ => (Slot::Free, Slot::Free),
    };
    if slot != expected {
        return Err(Error::InvalidMath);
    }
    scoped(f, |f| {
        let child = |x: &MathNode, f: &mut Fuel| check_node(x, inner, depth + 1, f);
        match node {
            Math { body, .. }
            | Mrow(body)
            | Msqrt(body)
            | Mtable(body)
            | Mtr(body)
            | Mtd(body)
            | Menclose { body, .. } => {
                if let Menclose { notation, .. } = node {
                    charge(f, notation.len(), 256)?;
                }
                for x in body {
                    child(x, f)?;
                }
            }
            Mi { text, .. } | Mn(text) | Mo(text) | Mtext(text) | Mspace { width: text } => {
                if text.len() > 4096 || text.contains(char::is_control) {
                    return Err(Error::InvalidMath);
                }
                charge(f, text.len(), 256)?;
            }
            Mfrac {
                numerator: a,
                denominator: b,
                ..
            }
            | Msup {
                base: a,
                superscript: b,
            }
            | Msub {
                base: a,
                subscript: b,
            }
            | Mroot {
                radicand: a,
                index: b,
            }
            | Munder { base: a, under: b }
            | Mover { base: a, over: b } => {
                child(a, f)?;
                child(b, f)?;
            }
            Msubsup {
                base,
                subscript: a,
                superscript: b,
            }
            | Munderover {
                base,
                under: a,
                over: b,
            } => {
                child(base, f)?;
                child(a, f)?;
                child(b, f)?;
            }
            Intent { intent, arg, node } => {
                for s in [intent, arg].into_iter().flatten() {
                    charge(f, s.len(), 256)?;
                }
                child(node, f)?;
            }
        }
        Ok(())
    })
}

impl Capture<'_> {
    fn record(&mut self, event: Meaning<'_>, job: &Job, f: &mut Fuel) -> Result<()> {
        use Meaning::*;
        if matches!(event,Close(id) if self.stack.last()!=Some(&id)) {
            return Err(Error::UnbalancedGroup);
        }
        charge(f, 1, 2048)?;
        f.step(64)?;
        match event {
            Open(id, _, o) | Word(id, _, o) | Formula(id, _, o) => {
                self.interner.validate(o)?;
                if self.copies.contains_key(&id) || !self.ids.insert(id) {
                    return Err(Error::Duplicate);
                }
            }
            AdditionalOrigin(_, o) | FigureAlt(_, _, o) => self.interner.validate(o)?,
            _ => {}
        }
        let record = match event {
            Open(id, role, o) => {
                f.enter()?;
                self.stack.push(id);
                Record::Open(id, role, o)
            }
            Close(_) => {
                self.stack.pop();
                f.leave()?;
                Record::Close
            }
            Word(id, s, o) => Record::Word(id, text(s, f)?, o),
            Formula(id, v, o) => {
                let unknown =
                    |reason: &str, source: &str, outline, f: &mut Fuel| -> Result<Record> {
                        charge(f, source.len(), 2)?;
                        charge(f, reason.len(), 2)?;
                        Ok(Record::Unknown(
                            id,
                            Error::Unresolved {
                                id,
                                source: source.to_owned(),
                                outline,
                                reason: reason.to_owned(),
                            },
                        ))
                    };
                match v {
                    MathView::Executed { tree, source } => {
                        if !matches!(tree,MathNode::Math{body,..} if !body.is_empty()) {
                            return Err(Error::InvalidMath);
                        }
                        check_math(tree, f)?;
                        charge(f, source.map_or(0, str::len), 2)?;
                        Record::Formula(id, tree.clone(), source.map(str::to_owned), o)
                    }
                    MathView::Unresolved {
                        source,
                        reason,
                        outline,
                    } => unknown(reason, source, outline, f)?,
                    MathView::Boxed {
                        version,
                        source,
                        outline,
                        display,
                    } => {
                        let mut parent = o.caller;
                        let mut found = None;
                        while let Some(i) = parent {
                            f.step(64)?;
                            let frame = &self.interner.origins.frames[i as usize];
                            if let Some(op) = job.operators.get(&frame.definition) {
                                found = Some(*op);
                                break;
                            }
                            parent = frame.parent;
                        }
                        if let (1, Some(op)) = (version, found) {
                            charge(f, source.len(), 2)?;
                            let op = match op {
                                Composite::ArgMax => "arg max",
                                Composite::ArgMin => "arg min",
                                Composite::Coloneqq => "≔",
                            };
                            Record::Formula(
                                id,
                                MathNode::Math {
                                    display,
                                    body: vec![MathNode::mo(op)],
                                },
                                Some(source.to_owned()),
                                o,
                            )
                        } else {
                            unknown("unmapped boxed operator", source, outline, f)?
                        }
                    }
                }
            }
            Label(id, s) => Record::Label(id, text(s, f)?),
            Reference(id, s) | Citation(id, s) => {
                Record::Reference(id, text(s, f)?, matches!(event, Citation(..)))
            }
            FigureAlt(id, s, o) => {
                f.step(s.len())?;
                if s.trim().is_empty() || job.figure_alts.get(&o).map(String::as_str) != Some(s) {
                    return Err(Error::MissingAlt(id));
                }
                Record::Alt(id, text(s, f)?, o)
            }
            FigureImage(id, name, bytes) => Record::Image(id, Image::pin(id, name, bytes, f)?),
            Join(id) => Record::Join(id),
            AdditionalOrigin(id, o) => Record::Extra(id, o),
            Ship(logical, page, p) => {
                if page == 0
                    || p.kind.has_owner() != logical.is_some()
                    || p.copy.is_some() && logical.is_none()
                    || p.w < 0
                    || p.h < 0
                    || p.x.checked_add(p.w).is_none()
                    || p.y.checked_add(p.h).is_none()
                    || p.sequence != self.placements.len() as u64
                    || logical.is_some_and(|id| self.discarded.contains(&id))
                    || logical.is_some_and(|id| !self.ids.contains(&id))
                {
                    return Err(Error::Placement);
                }
                if let (Some(copy), Some(logical)) = (p.copy, logical)
                    && (self.ids.contains(&copy)
                        || self
                            .copies
                            .insert(copy, logical)
                            .is_some_and(|old| old != logical))
                {
                    return Err(Error::Placement);
                }
                self.placements.push(Occurrence {
                    logical,
                    page,
                    atom_id: text(p.atom_id, f)?,
                    bounds: [p.x, p.y, p.w, p.h],
                    transform: p.transform,
                    sequence: p.sequence,
                    kind: p.kind,
                    copy: p.copy,
                    text: printable(p.text, f)?,
                });
                return Ok(());
            }
            Discard(id) => {
                if !self.ids.contains(&id) || !self.discarded.insert(id) {
                    return Err(Error::Placement);
                }
                return Ok(());
            }
        };
        self.records.push(record);
        Ok(())
    }
}
