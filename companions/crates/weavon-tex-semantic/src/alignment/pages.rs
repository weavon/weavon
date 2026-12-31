use super::{
    executed::{Fact, Inventory},
    reading::{Neighbours, compare_math},
};
use crate::{
    Error, Fuel, Result, Sha256, charge,
    structure::is_blank,
    tap::{Converged, MathNode, Occurrence, PlacementKind, SCALE, TapOff},
};
use std::collections::{BTreeMap, BTreeSet};
use weavon_accessible_math::speech::MathSpeechEngine;
use weavon_page_diff::{
    self as pd, AtomCoverAssignment, CoordOrigin, DiffBuildRequest, DiffProfile, DocumentPin,
    ExactCoverPartition, Matrix2D, OwnerId, OwnerInventory, OwnerInventoryEntry, PageAtom,
    PageInput, SemanticRole, Sha256Hex, SingleLineIdentifier, TolerancePt,
};

/// One atom of the reopened PDF with the marked content around it.
#[derive(Debug, PartialEq)]
pub struct PdfMark {
    pub atom: PageAtom,
    /// The logical owner. A header, a footer or an artifact has none.
    pub logical: Option<u64>,
    /// The place of the owner in the logical reading order, or none without an owner.
    pub order: Option<u64>,
    pub copy: Option<u64>,
    pub kind: PlacementKind,
    /// The text of the mark. A formula or a figure with more than one atom has
    /// its complete MathML or alternative on at least one atom. Each other atom
    /// has its own glyph text, or no text for a rule or an image.
    pub actual: String,
    /// The speech or the alternative on an atom that carries the complete
    /// meaning, and none on each other atom.
    pub alternative: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct PdfPage {
    pub width_pt: f64,
    pub height_pt: f64,
    pub marks: Vec<PdfMark>,
}

/// Reopens a PDF without the engine that wrote it.
///
/// Return each coordinate as the decimal in the PDF, in points. The checker
/// converts `x`, `y`, the width, the height and each of the six matrix numbers
/// to the nearest 1/65536 with ties away from zero. The result must equal the
/// integer of the [`Placement`](crate::tap::Placement). No other tolerance
/// applies.
pub trait PdfReader {
    fn read(&mut self, pdf: &[u8], f: &mut Fuel) -> Result<Vec<PdfPage>>;
    fn render_owner(&mut self, pdf: &[u8], sequence: u64, f: &mut Fuel) -> pd::Result<PageAtom>;
}

const LIMIT: i64 = 1 << 53;

fn units(points: f64) -> Option<i64> {
    let n = (points * SCALE as f64).round();
    (n.abs() <= LIMIT as f64).then_some(n as i64)
}

fn geometry(p: &Occurrence, mark: &PdfMark) -> Result<()> {
    let b = mark.atom.bbox_pt();
    let bounds = [b.x0(), b.y0(), b.x1() - b.x0(), b.y1() - b.y0()].map(units);
    let transform = mark.atom.transform().unwrap_or(Matrix2D::IDENTITY);
    if bounds != p.bounds.map(Some)
        || transform.as_array().map(units) != p.transform.map(Some)
        || mark.atom.atom_id().as_str() != p.atom_id
        || mark.logical != p.logical
        || mark.copy != p.copy
        || mark.kind != p.kind
        || mark.actual != p.text
    {
        return Err(Error::Placement);
    }
    Ok(())
}

/// The mark has the text that the tap recorded. An atom without glyphs has none.
fn paints_its_text(p: &Occurrence, mark: &PdfMark) -> bool {
    match &mark.atom {
        PageAtom::GlyphRun { text, .. } => *text == p.text,
        _ => p.text.is_empty(),
    }
}

/// A token, its copy and, for a repeat, its page.
type Painted = (u64, Option<u64>, Option<u32>);

struct Contents<'a> {
    engine: &'a dyn MathSpeechEngine,
    fragments: BTreeMap<(u64, Option<u64>), String>,
    painted: BTreeSet<Painted>,
    carried: BTreeSet<Painted>,
    math: BTreeMap<u64, (String, Option<String>)>,
    boxes: BTreeMap<u64, Vec<Ink>>,
}

impl Contents<'_> {
    fn check(
        &mut self,
        p: &Occurrence,
        mark: &PdfMark,
        id: u64,
        fact: Fact<'_>,
        f: &mut Fuel,
    ) -> Result<()> {
        charge(f, p.text.len(), 4)?;
        charge(f, 1, 512)?;
        if p.kind == PlacementKind::Content && p.copy.is_none() {
            let ink = Ink::of(p.page, &mark.atom);
            self.boxes.entry(id).or_default().extend(ink);
        }
        let own_text = mark.alternative.is_none() && paints_its_text(p, mark);
        let repeat = p.kind == PlacementKind::PaginationRepeat;
        let key = (id, p.copy, repeat.then_some(p.page));
        let carries = match fact {
            _ if p.kind == PlacementKind::HyphenationPresentation => {
                if !matches!(fact, Fact::Word(_))
                    || !matches!(p.text.as_str(), "-" | "‐" | "\u{ad}")
                    || !own_text
                {
                    return Err(Error::Placement);
                }
                return Ok(());
            }
            Fact::Word(expected) => {
                if !own_text || p.text.is_empty() || repeat && expected != p.text {
                    return Err(Error::Placement);
                }
                if !repeat {
                    let word = self.fragments.entry((id, p.copy)).or_default();
                    word.push_str(&p.text);
                }
                return Ok(());
            }
            _ if mark.alternative.is_none() => own_text,
            Fact::Formula(tree) => {
                if self.math.get(&id).is_none_or(|m| m.0 != mark.actual) {
                    let speech = compare_math(tree, &mark.actual, self.engine, f)?;
                    self.math.insert(id, (mark.actual.clone(), speech));
                }
                let speech = self.math.get(&id).and_then(|m| m.1.as_deref());
                mark.alternative.as_deref() == Some(speech.unwrap_or_default())
            }
            Fact::Figure(alt) => mark.actual == alt && mark.alternative.as_deref() == Some(alt),
        };
        if !carries {
            return Err(Error::Placement);
        }
        self.painted.insert(key);
        if mark.alternative.is_some() {
            self.carried.insert(key);
        }
        Ok(())
    }

    /// Each token is complete on the page, with its meaning on at least one atom.
    fn finish(&self, inv: &Inventory<'_>, f: &mut Fuel) -> Result<()> {
        for ((id, _), s) in &self.fragments {
            f.step(s.len())?;
            if !matches!(inv.tokens[id].fact, Fact::Word(word) if word == s) {
                return Err(Error::Placement);
            }
        }
        for id in &inv.order {
            let complete = match inv.tokens[id].fact {
                Fact::Word(_) => self.fragments.contains_key(&(*id, None)),
                Fact::Formula(tree) if is_blank(tree) => true,
                _ => self.painted.contains(&(*id, None, None)),
            };
            if !complete {
                return Err(Error::Placement);
            }
        }
        let blank = |id| matches!(inv.tokens[id].fact, Fact::Formula(tree) if is_blank(tree));
        if !self
            .painted
            .difference(&self.carried)
            .all(|(id, ..)| blank(id))
        {
            return Err(Error::Placement);
        }
        Ok(())
    }

    /// Compares each space of the HTML text with the gap between the two tokens.
    fn spaces(&self, inv: &Inventory<'_>, lines: &[Neighbours], f: &mut Fuel) -> Result<()> {
        for pair in lines {
            let ink = |id| self.boxes.get(&id).map_or(&[][..], Vec::as_slice);
            let (before, after) = (ink(pair.before), ink(pair.after));
            f.step(before.len().saturating_mul(after.len()).saturating_mul(16))?;
            let Some(gap) = gap(before, after) else {
                continue;
            };
            let glued = |id, last| matches!(inv.tokens[&id].fact, Fact::Formula(tree) if ends_with_space(tree, last));
            let agrees = if pair.space {
                gap >= LEAST_SPACE
            } else {
                gap <= MOST_JOIN || glued(pair.before, true) || glued(pair.after, false)
            };
            if !agrees {
                return Err(Error::Alignment);
            }
        }
        Ok(())
    }
}

/// The smallest gap that can be an interword space, in em. TeX shrinks the
/// Computer Modern space to 0.22 em.
const LEAST_SPACE: f64 = 0.1;
/// The largest gap between two tokens that touch, in em. It permits an italic
/// correction and a thick math space, and it is less than the natural Computer
/// Modern space of 0.33 em.
const MOST_JOIN: f64 = 0.3;
/// Two baselines that are closer than this distance, in em, are one line. It
/// permits superscripts and subscripts.
const ONE_LINE: f64 = 0.7;

/// The box of one atom, turned so that its text runs along the first axis.
#[derive(Clone, Copy)]
struct Ink {
    page: u32,
    turned: bool,
    along: [f64; 2],
    across: [f64; 2],
    /// The baseline and the font size of a glyph run.
    glyphs: Option<[f64; 2]>,
}

impl Ink {
    fn of(page: u32, atom: &PageAtom) -> Option<Self> {
        let b = atom.bbox_pt();
        let [a, c, _, d] = atom.linear_transform();
        let turned = match (a.abs() + d.abs() > 0.0, c != 0.0) {
            (true, false) => false,
            (false, true) => true,
            _ => return None,
        };
        let (x, y) = ([b.x0(), b.x1()], [b.y0(), b.y1()]);
        let (along, across) = if turned { (y, x) } else { (x, y) };
        let glyphs = match atom {
            PageAtom::GlyphRun {
                font_size_pt,
                origin_pt,
                ..
            } => Some([
                if turned { origin_pt.x() } else { origin_pt.y() },
                *font_size_pt,
            ]),
            _ => None,
        };
        Some(Self {
            page,
            turned,
            along,
            across,
            glyphs,
        })
    }

    fn same_line(&self, other: &Self, em: f64) -> bool {
        if (self.page, self.turned) != (other.page, other.turned) {
            return false;
        }
        let near = match (self.glyphs, other.glyphs) {
            (Some([a, _]), Some([b, _])) => (a - b).abs() <= ONE_LINE * em,
            _ => false,
        };
        let [a, b] = [self.across, other.across];
        let shared = a[1].min(b[1]) - a[0].max(b[0]);
        near || shared > 0.0 && shared >= 0.5 * (a[1] - a[0]).min(b[1] - b[0])
    }
}

/// The smallest distance along a common line, in em. Tokens on different lines
/// have none.
fn gap(before: &[Ink], after: &[Ink]) -> Option<f64> {
    let sizes = before.iter().chain(after).filter_map(|ink| ink.glyphs);
    let em = sizes.map(|[_, size]| size).fold(0.0, f64::max);
    if em <= 0.0 {
        return None;
    }
    let mut least = None;
    for a in before {
        for b in after.iter().filter(|b| a.same_line(b, em)) {
            let distance = (b.along[0] - a.along[1]).max(a.along[0] - b.along[1]) / em;
            least = Some(least.map_or(distance, |n: f64| n.min(distance)));
        }
    }
    least
}

fn ends_with_space(node: &MathNode, last: bool) -> bool {
    use MathNode::*;
    match node {
        Mspace { .. } => true,
        Math { body, .. } | Mrow(body) => {
            let edge = if last { body.last() } else { body.first() };
            edge.is_some_and(|n| ends_with_space(n, last))
        }
        Intent { node, .. } => ends_with_space(node, last),
        _ => false,
    }
}

fn role_of(kind: PlacementKind, owner: Option<SemanticRole>) -> Option<SemanticRole> {
    use PlacementKind::*;
    match kind {
        Content => owner,
        PaginationRepeat | Header | Footer => Some(SemanticRole::HeaderFooter),
        HyphenationPresentation | Artifact => Some(SemanticRole::Artifact),
    }
}

pub(super) fn compare(
    run: &Converged,
    inv: &Inventory<'_>,
    lines: &[Neighbours],
    engine: &dyn MathSpeechEngine,
    off: &TapOff,
    reader: &mut dyn PdfReader,
    f: &mut Fuel,
) -> Result<(String, Vec<u8>)> {
    let off = off.pdf();
    f.step(run.pdf.len().saturating_mul(4))?;
    if run.pdf != off {
        return Err(Error::Drift);
    }
    let on_pages = reader.read(&run.pdf, f)?;
    let off_pages = reader.read(off, f)?;
    if on_pages != off_pages || on_pages.is_empty() {
        return Err(Error::Drift);
    }
    let count = on_pages.len() as u64;
    let mut pages = Vec::new();
    let mut owners = Vec::new();
    let mut inventory = String::new();
    let mut contents = Contents {
        engine,
        fragments: BTreeMap::new(),
        painted: BTreeSet::new(),
        carried: BTreeSet::new(),
        math: BTreeMap::new(),
        boxes: BTreeMap::new(),
    };
    let mut sequence = 0usize;
    charge(f, on_pages.len(), 2048)?;
    charge(f, run.placements.len(), 8192)?;
    for (index, (on, reference)) in on_pages.into_iter().zip(off_pages).enumerate() {
        let page = index as u64 + 1;
        let mut assignments = Vec::new();
        for mark in &on.marks {
            f.step(128)?;
            let p = run.placements.get(sequence).ok_or(Error::Placement)?;
            if u64::from(p.page) != page {
                return Err(Error::Placement);
            }
            geometry(p, mark)?;
            let owner = match (p.logical, mark.order) {
                (Some(id), Some(order)) => {
                    let order = usize::try_from(order).map_err(|_| Error::Placement)?;
                    if inv.order.get(order) != Some(&id) {
                        return Err(Error::Placement);
                    }
                    let token = inv.tokens.get(&id).ok_or(Error::Placement)?;
                    contents.check(p, mark, id, token.fact, f)?;
                    Some(token.role)
                }
                (None, None) if mark.alternative.is_none() && paints_its_text(p, mark) => None,
                _ => return Err(Error::Placement),
            };
            let role = role_of(p.kind, owner).ok_or(Error::Placement)?;
            let logical = p.logical.map_or("-".to_owned(), |id| id.to_string());
            let owner_id = OwnerId::parse(&format!("mark-{sequence}"))?;
            inventory.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\n",
                owner_id.as_str(),
                logical,
                page,
                p.atom_id,
                role.as_str()
            ));
            owners.push(OwnerInventoryEntry::new(owner_id.clone(), role, 2)?);
            assignments.push(AtomCoverAssignment::Explained {
                atom_id: mark.atom.atom_id().clone(),
                role,
                owner_id,
            });
            sequence = sequence.checked_add(1).ok_or(Error::Placement)?;
        }
        pages.push(PageInput {
            page,
            page_width_pt: on.width_pt,
            page_height_pt: on.height_pt,
            input_atoms: on.marks.into_iter().map(|m| m.atom).collect(),
            reference_atoms: reference.marks.into_iter().map(|m| m.atom).collect(),
            exact_cover: Some(ExactCoverPartition {
                input_assignments: assignments.clone(),
                reference_assignments: assignments,
            }),
            raster: None,
        });
    }
    if sequence != run.placements.len() {
        return Err(Error::Placement);
    }
    contents.finish(inv, f)?;
    contents.spaces(inv, lines, f)?;
    let source = SingleLineIdentifier::parse("executed placements")?;
    f.step(inventory.len())?;
    let owner_inventory = (!owners.is_empty()).then(|| OwnerInventory {
        inventory_digest_sha256: Sha256Hex::from_digest(Sha256::digest(inventory.as_bytes())),
        inventory_source: source.clone(),
        owners,
    });
    let doc = pd::build_page_diff_document(
        DiffBuildRequest {
            profile: DiffProfile::VisualParity,
            input: DocumentPin::new(
                Sha256Hex::of_bytes(&run.pdf),
                count,
                Some(SingleLineIdentifier::parse("tap-on")?),
                None,
            )?,
            reference: DocumentPin::new(
                Sha256Hex::of_bytes(off),
                count,
                Some(SingleLineIdentifier::parse("tap-off")?),
                None,
            )?,
            tolerance_pt: TolerancePt::ZERO,
            coord_origin: CoordOrigin::BottomLeft,
            pages,
            page_subset: None,
            owner_inventory,
            include_data_role_scores: false,
            rules: Default::default(),
        },
        f,
    )?;
    let bytes = pd::to_json(&doc, f)?;
    let verified = pd::from_json_verified(bytes.as_bytes(), f)?;
    let metrics = verified.redraw_metrics;
    let scores = verified.semantic_scores;
    if metrics.same_atoms != sequence as u64
        || metrics.moved_atoms != 0
        || metrics.reference_only_atoms != 0
        || metrics.input_only_atoms != 0
        || metrics.max_shift_pt != 0.0
        || scores.residual_input_atoms != 0
        || scores.residual_reference_atoms != 0
    {
        return Err(Error::Drift);
    }
    let recovery = pd::verify_owner_recovery_from_inventory(
        &verified,
        inventory.as_bytes(),
        &source,
        pd::RecoveryTolerancePt::ZERO,
        |req, f| {
            let seq = req
                .owner_id
                .as_str()
                .strip_prefix("mark-")
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| pd::Error::InvalidIdentifier {
                    kind: "OwnerId",
                    detail: "unknown mark".into(),
                })?;
            f.reserve(size_of::<PageAtom>())?;
            let bytes = if req.side == pd::ProvenanceSide::Input {
                &run.pdf[..]
            } else {
                off
            };
            Ok(vec![reader.render_owner(bytes, seq, f)?])
        },
        f,
    )?;
    if recovery.verified_explained_input != sequence as u64
        || recovery.verified_explained_reference != sequence as u64
    {
        return Err(Error::Drift);
    }
    Ok((bytes, inventory.into_bytes()))
}
