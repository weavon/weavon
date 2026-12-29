//! Read-only comparison of internal dates and the geometry of extracted PDF text.
use weavon_diff_matrix::{self as matrix, Format, Fuel};
use weavon_page_diff as visual;
use weavon_pages::{Page, PageItem, PathOp, Point, VectorPath};

/// A single comparison budget shared by metadata and all unordered pairs.
pub struct Budget(Fuel);
impl Default for Budget {
    fn default() -> Self {
        Self(Fuel::new(128 << 20, 250_000_000, 64))
    }
}
impl Budget {
    /// The internal modified date alone. An unzoned or conflicting date is unknown.
    pub fn modified(&mut self, name: &str, bytes: &[u8]) -> Option<String> {
        let format = if bytes.starts_with(b"%PDF-") {
            Format::Pdf
        } else if bytes.starts_with(b"PK") {
            if name.ends_with(".odt") {
                Format::Odf
            } else {
                Format::Ooxml
            }
        } else if name.ends_with(".html") {
            Format::Html
        } else {
            Format::Text
        };
        let meta = matrix::extract(format, bytes, None, &mut self.0).ok()?;
        if meta.uncertain || meta.invalid || meta.conflict {
            return None;
        }
        meta.modified.map(|date| date.to_string())
    }

    /// Checks geometry for every text run, including pages present on only one side.
    pub fn compare(&mut self, a: &[Page], b: &[Page]) -> Coverage {
        let mut coverage = Coverage {
            complete: true,
            ..Coverage::default()
        };
        for index in 0..a.len().max(b.len()) {
            if self
                .page(a.get(index), b.get(index), &mut coverage)
                .is_err()
            {
                coverage.complete = false;
                break;
            }
        }
        coverage
    }
    fn page(
        &mut self,
        a: Option<&Page>,
        b: Option<&Page>,
        counts: &mut Coverage,
    ) -> visual::Result<()> {
        let left = atoms(a, &mut self.0, counts)?;
        let right = atoms(b, &mut self.0, counts)?;
        let matched = visual::diff_page_atoms(
            &left,
            &right,
            visual::TolerancePt::new(0.)?,
            &visual::MatcherRules::default(),
            &mut self.0,
        )?;
        let cover = visual::build_visual_only_cover(&left, &right, &mut self.0)?;
        counts.complete &= cover.input_assignments.len() == left.len()
            && cover.reference_assignments.len() == right.len();

        counts.unmatched += matched.summary.input_only_count + matched.summary.reference_only_count;
        counts.moved += matched.summary.moved_count;
        counts.visibility += matched.visibility.hazards.len() as u64;
        Ok(())
    }
}

/// Evidence for the extracted runs, independent of clause matching.
#[derive(Default)]
pub struct Coverage {
    /// Each extracted run was accounted for.
    pub complete: bool,
    /// Runs on both sides.
    pub runs: u64,
    /// Vector paths on both sides.
    pub paths: u64,
    /// Runs the PDF reader found outside the clip.
    pub clipped: u64,
    /// Unpaired atoms, with no inference about which version came first.
    pub unmatched: u64,
    /// Atoms at different positions.
    pub moved: u64,
    /// Visibility differences.
    pub visibility: u64,
}

fn atoms(
    page: Option<&Page>,
    fuel: &mut Fuel,
    counts: &mut Coverage,
) -> visual::Result<Vec<visual::PageAtom>> {
    use visual::{Bbox, PageAtom, Point2D, Sha256Hex, SingleLineIdentifier};
    let mut atoms = Vec::new();
    let Some(page) = page else { return Ok(atoms) };
    fuel.step(page.items.len())?;
    for (i, item) in page.items.iter().enumerate() {
        let run = match item {
            PageItem::GlyphRun(run) => run,
            PageItem::Path(path) if !path.ops.is_empty() => {
                fuel.reserve(size_of::<PageAtom>() + 64)?;
                fuel.step(path.ops.len())?;
                if let Some(atom) = vector(path, page.number.get().into(), i)? {
                    atoms.push(atom);
                    counts.paths += 1;
                }
                continue;
            }
            _ => continue,
        };
        counts.clipped += u64::from(run.clipped_out);
        if run.text.is_empty() || run.is_invisible() {
            continue;
        }
        fuel.reserve(size_of::<PageAtom>() + run.text.len() + run.font.len() + 64)?;
        fuel.step(run.glyphs.len() + run.text.len())?;
        let rect = run.bbox;
        let (x, y) = run
            .glyphs
            .first()
            .map_or((rect.x0(), rect.y0()), |g| (g.origin.x(), g.origin.y()));
        let advance = run.glyphs.iter().map(|g| f64::from(g.advance)).sum();
        let mut signature = weavon_base::hash::Sha256::new();
        signature.update(run.font.as_bytes());
        for glyph in &run.glyphs {
            signature.update(&glyph.glyph_id.to_le_bytes());
        }
        counts.runs += 1;
        atoms.push(PageAtom::GlyphRun {
            atom_id: source_id(page.number.get().into(), i, run.node_id, run.mcid)?,
            paint_order: i as u64,
            bbox_pt: Bbox::new(
                rect.x0().into(),
                rect.y0().into(),
                rect.x1().into(),
                rect.y1().into(),
            )?,
            clip_id: None,
            transform: Some(visual::Matrix2D::new(
                run.transform.coefficients().map(f64::from),
            )?),
            text: run.text.clone(),
            font_id: SingleLineIdentifier::parse(&run.font)?,
            font_size_pt: run.font_size.into(),
            origin_pt: Point2D::new(x.into(), y.into())?,
            advance_pt: advance,
            outline_digest_sha256: Sha256Hex::from_bytes(*signature.finalize().as_bytes()),
            glyph_count: run.glyphs.len() as u64,
        });
    }
    Ok(atoms)
}

fn source_id(
    page: u64,
    index: usize,
    node: Option<u64>,
    mark: Option<u32>,
) -> visual::Result<visual::AtomId> {
    let id = match (node, mark) {
        (Some(n), _) => format!("a_{page}_{index}_n{n}"),
        (_, Some(m)) => format!("a_{page}_{index}_m{m}"),
        _ => format!("a_{page}_{index}"),
    };
    visual::AtomId::parse(&id)
}

fn vector(path: &VectorPath, page: u64, index: usize) -> visual::Result<Option<visual::PageAtom>> {
    use visual::{PathPaintOp as Paint, VectorColorSpace as Space};
    use weavon_pages::{Color, FillRule};
    let fill = path
        .fill
        .as_ref()
        .filter(|f| f.opacity > 0. && !matches!(f.color, Color::Transparent));
    let stroke = path
        .stroke
        .as_ref()
        .filter(|s| s.opacity > 0. && !matches!(s.color, Color::Transparent));
    let (paint_op, color) = match (fill, stroke) {
        (Some(f), Some(s)) => (
            match f.rule {
                FillRule::NonZero => Paint::fill_and_stroke_nonzero(s.width.into())?,
                FillRule::EvenOdd => Paint::fill_and_stroke_evenodd(s.width.into())?,
            },
            f.color,
        ),
        (Some(f), None) => (
            match f.rule {
                FillRule::NonZero => Paint::FillNonZero,
                FillRule::EvenOdd => Paint::FillEvenOdd,
            },
            f.color,
        ),
        (None, Some(s)) => (Paint::stroke(s.width.into())?, s.color),
        (None, None) => return Ok(None),
    };
    let mut signature = weavon_base::hash::Sha256::new();
    let mut add = |op: u8, points: &[Point]| {
        signature.update(&[op]);
        for point in points {
            signature.update(&(point.x() - path.bbox.x0()).to_le_bytes());
            signature.update(&(point.y() - path.bbox.y0()).to_le_bytes());
        }
    };
    for op in &path.ops {
        match *op {
            PathOp::MoveTo { to } => add(0, &[to]),
            PathOp::LineTo { to } => add(1, &[to]),
            PathOp::CubicTo { c1, c2, to } => add(2, &[c1, c2, to]),
            PathOp::Close => add(3, &[]),
            _ => {
                return Err(visual::Error::InvalidGeometry {
                    path: "path".into(),
                    detail: "unknown path operation".into(),
                });
            }
        }
    }
    let r = path.bbox;
    Ok(Some(visual::PageAtom::VectorPath {
        atom_id: source_id(page, index, path.node_id, path.mcid)?,
        bbox_pt: visual::Bbox::new(r.x0().into(), r.y0().into(), r.x1().into(), r.y1().into())?,
        paint_order: index as u64,
        clip_id: None,
        transform: None,
        paint_op,
        segment_count: path.ops.len() as u64,
        path_digest_sha256: visual::Sha256Hex::from_bytes(*signature.finalize().as_bytes()),
        color_space: match color {
            Color::Cmyk { .. } => Space::DeviceCMYK,
            Color::Gray { .. } => Space::DeviceGray,
            _ => Space::DeviceRGB,
        },
    }))
}
