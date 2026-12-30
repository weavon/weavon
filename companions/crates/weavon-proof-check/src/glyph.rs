//! RFC 7 v1.1 glyph evidence: outlines, scores, margins and occurrence counts.
//!
//! The scores say how much a drawn outline differs from each pinned reference.
//! The evidence never says whether the document text is correct.

mod raster;

use crate::{
    D, Error, R, V,
    coverage::{Pins, load},
    grammar::{charge, item_id, require, rounds, unique},
    json::{self, Emit, Fields, canonical, closed, each, items},
    norm::farkas::filled,
    request::Request,
    wire::{Binding, Certificate, Coverage, CoverageUnit, InapplicableReason, names},
};
use raster::{FULL, Parts, Shape, score};
use weavon_base::{Fuel, json::JsonRef};

pub(crate) const PROFILE: &str = "pdf.glyph-v1";
const OUTPUT: &str = "glyph_evidence";
const INPUTS: [&str; 4] = [
    "source_pdf",
    "text_show_inventory",
    "references",
    "normalization",
];

names! {
    /// Why an occurrence has no measurement.
    Unavailable {
        Type3Font = "type3_font",
        UnsupportedProgram = "unsupported_program",
        BrokenMapping = "broken_mapping",
        HiddenText = "hidden_text",
        /// The outline has no ink, or too little for one dark pixel.
        EmptyOutline = "empty_outline",
    }
}

/// The three pinned files that the scores depend on.
#[derive(Debug, Clone, Copy)]
pub struct Files<'a> {
    /// `[{"code","occurrence_id","text"}]`, one row for each shown glyph.
    pub inventory: &'a [u8],
    /// `[{"class","family","outline_sha256","reference_id","text"}]`. Look-alikes
    /// share a class.
    pub references: &'a [u8],
    /// The limits of a decisive comparison, in thousandths.
    pub normalization: &'a [u8],
}

/// Limits in thousandths. `next` separates the best rival class from the second.
struct Limits {
    support: [u64; 2],
    discrepancy: [u64; 5],
}

impl Limits {
    fn read(node: JsonRef<'_>, f: &mut Fuel) -> R<Self> {
        let o = closed(node, &["support", "discrepancy"], &[], f)?;
        let support = limits(o.at("support")?, ["distance", "margin"], f)?;
        let keys = ["distance", "rival", "margin", "next", "family"];
        let discrepancy = limits(o.at("discrepancy")?, keys, f)?;
        // Without a margin, one drawing could decide two readings.
        if support[1] == 0 || discrepancy[2] == 0 || discrepancy[3] == 0 {
            return Err(Error::Range);
        }
        Ok(Self {
            support,
            discrepancy,
        })
    }
}

fn limits<const N: usize>(node: JsonRef<'_>, keys: [&str; N], f: &mut Fuel) -> R<[u64; N]> {
    let o = closed(node, &keys, &[], f)?;
    let mut limits = [0; N];
    for (limit, key) in limits.iter_mut().zip(keys) {
        *limit = thousandths(o.at(key)?, f)?;
    }
    Ok(limits)
}

fn thousandths(node: JsonRef<'_>, f: &mut Fuel) -> R<u64> {
    let n = json::count(node, f)?;
    if n > FULL {
        return Err(Error::Range);
    }
    Ok(n)
}

/// One pinned drawing. The numbers are places in the sorted names.
struct Reference<'a> {
    id: &'a str,
    outline: D,
    text: usize,
    class: usize,
    family: usize,
}

struct References<'a> {
    rows: V<Reference<'a>>,
    texts: V<&'a str>,
    classes: usize,
    families: usize,
}

impl<'a> References<'a> {
    fn read(node: JsonRef<'a>, f: &mut Fuel) -> R<Self> {
        let keys = ["reference_id", "text", "class", "family", "outline_sha256"];
        let mut raw = V::new();
        for x in items(node)? {
            let o = closed(x, &keys, &[], f)?;
            let (class, family) = (o.text("class")?, o.text("family")?);
            let (id, text) = (o.text("reference_id")?, o.text("text")?);
            require(item_id(id) && item_id(class) && item_id(family) && !text.is_empty())?;
            raw.push((id, o.digest("outline_sha256")?, [text, class, family]), f)?;
        }
        require(raw.is_sorted_by(|a, b| a.0 < b.0))?;
        let texts = names(raw.iter().map(|x| x.2[0]), f)?;
        let classes = names(raw.iter().map(|x| x.2[1]), f)?;
        let families = names(raw.iter().map(|x| x.2[2]), f)?;
        let mut rows = V::new();
        for &(id, outline, [text, class, family]) in raw.iter() {
            let row = Reference {
                id,
                outline,
                text: place(&texts, text, f)?.ok_or(Error::Unbound)?,
                class: place(&classes, class, f)?.ok_or(Error::Unbound)?,
                family: place(&families, family, f)?.ok_or(Error::Unbound)?,
            };
            rows.push(row, f)?;
        }
        Ok(Self {
            rows,
            texts,
            classes: classes.len(),
            families: families.len(),
        })
    }
}

/// Sort the names and keep one of each.
fn names<'a>(all: impl Iterator<Item = &'a str>, f: &mut Fuel) -> R<V<&'a str>> {
    let mut sorted = V::new();
    let mut size = 0;
    for name in all {
        size += name.len() + 1;
        sorted.push(name, f)?;
    }
    charge(size, rounds(sorted.len()), f)?;
    sorted.sort_unstable();
    let mut names = V::new();
    for &name in sorted.iter() {
        if names.last() != Some(&name) {
            names.push(name, f)?;
        }
    }
    Ok(names)
}

fn place(names: &[&str], name: &str, f: &mut Fuel) -> R<Option<usize>> {
    charge(name.len() + 1, rounds(names.len()), f)?;
    Ok(names.binary_search(&name).ok())
}

fn read_parts(node: JsonRef<'_>, f: &mut Fuel) -> R<Parts> {
    let row = items(node)?;
    if row.len() != 4 {
        return Err(Error::Syntax);
    }
    let mut parts = [0; 4];
    for (part, x) in parts.iter_mut().zip(row) {
        *part = thousandths(x, f)?;
    }
    Ok(parts)
}

/// One mark for each class and one pair for each family. Each decision clears them.
struct Marks {
    own: V<bool>,
    agrees: V<(bool, bool)>,
}

/// Whether one outline is clearly near the claimed text or clearly near another.
fn decisive(
    text: &str,
    scores: &[u64],
    references: &References<'_>,
    limits: &Limits,
    marks: &mut Marks,
    f: &mut Fuel,
) -> R<bool> {
    let rows = || references.rows.iter().zip(scores.iter().copied());
    let Some(text) = place(&references.texts, text, f)? else {
        return Ok(false);
    };
    let Marks { own, agrees } = marks;
    f.step(4 * scores.len() + own.len() + agrees.len())?;
    own.fill(false);
    agrees.fill((false, false));
    // The classes that can show the claimed text are not its rivals.
    let mut claimed = FULL;
    for (x, d) in rows().filter(|(x, _)| x.text == text) {
        own[x.class] = true;
        claimed = claimed.min(d);
    }
    let rivals = || rows().filter(|(x, _)| !own[x.class]);
    let Some((rival, class)) = rivals().map(|(x, d)| (d, x.class)).min() else {
        return Ok(false);
    };
    let [distance, margin] = limits.support;
    if claimed <= distance && rival >= claimed + margin {
        return Ok(true);
    }
    let [distance, near, margin, next, family] = limits.discrepancy;
    let others = rivals().filter(|(x, _)| x.class != class);
    let Some(second) = others.map(|(_, d)| d).min() else {
        return Ok(false);
    };
    // A second family must cover the claimed text and agree on the same rival.
    for (x, d) in rows() {
        let (covers, near) = &mut agrees[x.family];
        *covers |= x.text == text;
        *near |= x.class == class && d <= family;
    }
    Ok(claimed >= distance
        && rival <= near
        && claimed >= rival + margin
        && second >= rival + next
        && agrees.iter().filter(|x| **x == (true, true)).count() >= 2)
}

/// One drawn outline and its claimed distance to each reference.
struct Glyph<'a> {
    outline: D,
    parts: V<Parts>,
    /// The first occurrence that draws it.
    shown: Option<&'a str>,
}

/// An occurrence, with the glyph that it draws or the reason that it has none.
type Occurrence<'a> = (&'a str, Result<usize, Unavailable>);

struct Measured<'a> {
    references: References<'a>,
    glyphs: V<Glyph<'a>>,
    occurrences: V<Occurrence<'a>>,
    covered: u64,
}

impl<'a> Measured<'a> {
    /// Read the evidence and decide each occurrence from the claimed distances.
    fn read(
        evidence: Fields<'a>,
        [inventory, references, normalization]: [JsonRef<'a>; 3],
        f: &mut Fuel,
    ) -> R<Self> {
        let limits = Limits::read(normalization, f)?;
        let references = References::read(references, f)?;
        let mut glyphs = V::new();
        let mut scores = V::new();
        for x in evidence.items("glyphs")? {
            let o = closed(x, &["outline_sha256", "distances"], &[], f)?;
            let distances = o.items("distances")?;
            if distances.len() != references.rows.len() {
                return Err(Error::Inventory);
            }
            let (mut parts, mut row) = (V::new(), V::new());
            for x in distances {
                let x = read_parts(x, f)?;
                parts.push(x, f)?;
                row.push(score(x), f)?;
            }
            scores.push(row, f)?;
            let glyph = Glyph {
                outline: o.digest("outline_sha256")?,
                parts,
                shown: None,
            };
            glyphs.push(glyph, f)?;
        }
        require(glyphs.is_sorted_by(|a, b| a.outline < b.outline))?;

        let mut marks = Marks {
            own: filled(references.classes, false, f)?,
            agrees: filled(references.families, (false, false), f)?,
        };
        let shown = items(inventory)?;
        let claims = evidence.items("occurrences")?;
        if claims.len() != shown.len() {
            return Err(Error::Inventory);
        }
        let mut occurrences = V::new();
        let mut covered = 0;
        for (shown, x) in shown.zip(claims) {
            let shown = closed(shown, &["occurrence_id", "code", "text"], &[], f)?;
            let (id, code) = (shown.text("occurrence_id")?, shown.text("code")?);
            let text = shown.text("text")?;
            let hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
            let bytes = matches!(code.len(), 2 | 4 | 6 | 8) && code.bytes().all(hex);
            require(item_id(id) && bytes)?;
            if x.get("unavailable").is_some() {
                let o = closed(x, &["occurrence_id", "unavailable"], &[], f)?;
                same_id(o, id)?;
                let reason = Unavailable::read(o.at("unavailable")?)?;
                occurrences.push((id, Err(reason)), f)?;
                continue;
            }
            let o = closed(x, &["occurrence_id", "glyph"], &[], f)?;
            same_id(o, id)?;
            let at = usize::try_from(o.count("glyph", f)?).map_err(|_| Error::Unbound)?;
            let glyph = glyphs.get_mut(at).ok_or(Error::Unbound)?;
            glyph.shown.get_or_insert(id);
            let row = &scores[at];
            covered += u64::from(decisive(text, row, &references, &limits, &mut marks, f)?);
            occurrences.push((id, Ok(at)), f)?;
        }
        unique(occurrences.iter().map(|x| x.0), f)?;
        if glyphs.iter().any(|x| x.shown.is_none()) {
            return Err(Error::Inventory);
        }
        Ok(Self {
            references,
            glyphs,
            occurrences,
            covered,
        })
    }

    fn counts(&self) -> (u64, u64) {
        (self.covered, self.occurrences.len() as u64)
    }

    /// Draw each outline and compute each claimed distance again.
    fn draw(&self, pins: &mut dyn Pins, f: &mut Fuel) -> R<()> {
        let mut drawn = V::new();
        for x in self.glyphs.iter() {
            let id = ("glyph_outline", x.shown.ok_or(Error::Inventory)?);
            drawn.push(Shape::drawn(&load(pins, id, x.outline, None, f)?, f)?, f)?;
        }
        for (at, x) in self.references.rows.iter().enumerate() {
            let outline = load(pins, ("reference_outline", x.id), x.outline, None, f)?;
            let variants = Shape::variants(&outline, f)?;
            for (glyph, drawn) in self.glyphs.iter().zip(drawn.iter()) {
                if drawn.nearest(&variants, f)? != glyph.parts[at] {
                    return Err(Error::Mismatch);
                }
            }
        }
        Ok(())
    }
}

/// The outline of each occurrence, as the host reads it from the document.
impl Emit for Measured<'_> {
    fn emit(&self, w: &mut json::Writer<'_>) -> R<()> {
        w.item(&each(|w| {
            self.occurrences.iter().try_for_each(|(id, glyph)| {
                w.object(|w| {
                    w.field("occurrence_id", *id)?;
                    match glyph {
                        Ok(at) => w.field("outline_sha256", &self.glyphs[*at].outline),
                        Err(reason) => w.field("unavailable", reason),
                    }
                })
            })
        }))
    }
}

/// The least distance from a drawn outline to a reference, in thousandths.
///
/// The parts are the grayscale loss, the edge distance, the topology and the
/// aspect. An outline is `[[[x, y], ...], ...]`, one array for each closed
/// contour. Its first entry is a point. A later entry has two integers for a line,
/// four for a quadratic curve and six for a cubic one. [`Error::Range`] means that
/// an outline draws no dark pixel.
pub fn distance(drawn: &[u8], reference: &[u8], f: &mut Fuel) -> R<[u64; 4]> {
    let variants = Shape::variants(reference, f)?;
    Shape::drawn(drawn, f)?.nearest(&variants, f)
}

/// Count the decisive occurrences and all occurrences of one evidence file.
///
/// This replays the arithmetic of the claimed distances. Only
/// [`crate::coverage::credit`] draws the outlines behind them.
pub fn tally(evidence: &[u8], files: Files<'_>, f: &mut Fuel) -> R<(u64, u64)> {
    let doc = json::parse(evidence, f)?;
    let inventory = json::parse(files.inventory, f)?;
    let references = json::parse(files.references, f)?;
    let limits = json::parse(files.normalization, f)?;
    let files = [inventory.root(), references.root(), limits.root()];
    Ok(Measured::read(read(doc.root(), f)?, files, f)?.counts())
}

fn same_id(o: Fields<'_>, id: &str) -> R<()> {
    if o.text("occurrence_id")? == id {
        Ok(())
    } else {
        Err(Error::Inventory)
    }
}

fn read<'a>(root: JsonRef<'a>, f: &mut Fuel) -> R<Fields<'a>> {
    let required = [
        "schema",
        "schema_version",
        INPUTS[0],
        INPUTS[1],
        INPUTS[2],
        INPUTS[3],
        "glyphs",
        "occurrences",
    ];
    let o = closed(root, &required, &[], f)?;
    o.tag("schema", "weavon.glyph_evidence")?;
    o.tag("schema_version", "1.0")?;
    Ok(o)
}

/// The coverage that a count supports.
pub fn coverage(inventory: D, (covered, total): (u64, u64)) -> Coverage<'static> {
    Coverage {
        unit: CoverageUnit::Glyph,
        covered,
        total,
        population: inventory,
        population_source: INPUTS[1],
        inapplicable: (total == 0).then_some(InapplicableReason::FeatureAbsentInInput),
    }
}

fn input(certificate: &Certificate<'_>, role: &str) -> R<(D, usize)> {
    let mut found = certificate
        .inputs
        .iter()
        .enumerate()
        .filter(|(_, x)| x.role == role);
    match (found.next(), found.next()) {
        (Some((at, x)), None) => Ok((x.digest, at)),
        _ => Err(Error::Evidence),
    }
}

/// Check the envelope of a glyph claim without its files.
pub(crate) fn check_binding(certificate: &Certificate<'_>, binding: &Binding<'_>) -> R<()> {
    let output = &certificate.output;
    if output.role != OUTPUT
        || certificate.inputs.len() != INPUTS.len()
        || binding.bound.len() != INPUTS.len() + 1
        || binding.proof_profile != PROFILE
    {
        return Err(Error::Evidence);
    }
    for role in INPUTS {
        let digest = input(certificate, role)?.0;
        if !binding.bound.contains(&(role, digest)) {
            return Err(Error::Evidence);
        }
    }
    let c = &certificate.coverage;
    let inventory = input(certificate, INPUTS[1])?.0;
    if (binding.digest, binding.byte_size) != (output.digest, output.byte_size)
        || *c != coverage(inventory, (c.covered, c.total))
    {
        return Err(Error::Mismatch);
    }
    Ok(())
}

/// Replay the evidence of one claim from the outlines of the document.
pub(crate) fn replay(
    certificate: &Certificate<'_>,
    evidence: &[u8],
    pins: &mut dyn Pins,
    f: &mut Fuel,
) -> R<()> {
    let doc = json::parse(evidence, f)?;
    let o = read(doc.root(), f)?;
    let mut files = V::new();
    for role in INPUTS {
        let (digest, at) = input(certificate, role)?;
        if o.digest(role)? != digest {
            return Err(Error::Mismatch);
        }
        if role != INPUTS[0] {
            let x = &certificate.inputs[at];
            let file = load(pins, (role, x.artifact_id), digest, Some(x.byte_size), f)?;
            files.push(json::parse(&file, f)?, f)?;
        }
    }
    let [inventory, references, normalization] = &files[..] else {
        return Err(Error::Evidence);
    };
    let files = [inventory.root(), references.root(), normalization.root()];
    let measured = Measured::read(o, files, f)?;
    let population = input(certificate, INPUTS[1])?.0;
    if certificate.coverage != coverage(population, measured.counts()) {
        return Err(Error::Inventory);
    }
    let claimed = canonical(&measured, f)?;
    let observed = Request::of(certificate, f)?.observe(pins, f)?;
    f.step(observed.len())?;
    if *observed != *claimed {
        return Err(Error::Mismatch);
    }
    measured.draw(pins, f)
}
