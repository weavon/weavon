use super::*;
use paragraph::Measures;
use shape::{Measure, emu};
pub use weavon_drawingml::{ChartBoxRole, PathOp};
use weavon_drawingml::{ThemePalette, evaluate_chart_xml};
use weavon_office_layout_rules::{
    table_layout::{
        CellSpec, ContentWidth, PreferredWidth, RowSpec, Sides, TableLayout, TableSpec,
        rows::{CellHeight, RowHeight},
    },
    units::Twips,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    pub text: String,
    pub bounds: BboxSp,
    pub rotation: i32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChartGeometry {
    pub emu_width: i64,
    pub emu_height: i64,
    pub boxes: Vec<(ChartBoxRole, String, BboxSp)>,
    pub labels: Vec<Label>,
    pub paths: Vec<Vec<PathOp>>,
    pub original_digest: Digest32,
}
fn overlaps(a: BboxSp, b: BboxSp) -> Result<bool> {
    Ok(a.x < b.right().ok_or(Error::Arithmetic)?
        && b.x < a.right().ok_or(Error::Arithmetic)?
        && a.y < b.bottom().ok_or(Error::Arithmetic)?
        && b.y < a.bottom().ok_or(Error::Arithmetic)?)
}
impl ChartGeometry {
    fn position_labels(&mut self) -> Result<()> {
        let mut dx = 0;
        let mut dy = 0;
        for label in &self.labels {
            dx = dx.max(label.bounds.x.0.checked_neg().ok_or(Error::Arithmetic)?);
            dy = dy.max(label.bounds.y.0.checked_neg().ok_or(Error::Arithmetic)?);
        }
        if dx == 0 && dy == 0 {
            return Ok(());
        }
        let matrix = weavon_drawingml::Matrix2D::translation(dx, dy);
        let shift = |b: &mut BboxSp| -> Result<()> {
            let (x, y) = matrix.point(b.x.0, b.y.0)?;
            b.x = Sp(x);
            b.y = Sp(y);
            if b.right().ok_or(Error::Arithmetic)?.0 > self.emu_width
                || b.bottom().ok_or(Error::Arithmetic)?.0 > self.emu_height
            {
                return Err(Error::LabelCollision);
            }
            Ok(())
        };
        for (role, _, b) in &mut self.boxes {
            if *role != ChartBoxRole::ChartArea {
                shift(b)?;
            }
        }
        for l in &mut self.labels {
            shift(&mut l.bounds)?;
        }
        let move_point = |x: &mut i64, y: &mut i64| -> Result<()> {
            (*x, *y) = matrix.point(*x, *y)?;
            Ok(())
        };
        for op in self.paths.iter_mut().flatten() {
            match op {
                PathOp::MoveTo(x, y) | PathOp::LineTo(x, y) => move_point(x, y)?,
                PathOp::QuadTo(x, y, a, b) => {
                    move_point(x, y)?;
                    move_point(a, b)?;
                }
                PathOp::CubicTo(x, y, a, b, u, v) => {
                    move_point(x, y)?;
                    move_point(a, b)?;
                    move_point(u, v)?;
                }
                PathOp::Close => {}
            }
        }
        Ok(())
    }
    pub fn reflected(&self) -> Result<Self> {
        let mut result = self.clone();
        let w = Sp(self.emu_width);
        for (_, _, b) in &mut result.boxes {
            *b = flow::mirror_bbox(*b, w)?;
        }
        for l in &mut result.labels {
            l.bounds = flow::mirror_bbox(l.bounds, w)?;
        }
        let flip = |x: &mut i64| -> Result<()> {
            *x = flow::mirror_bbox(BboxSp::new(Sp(*x), Sp::ZERO, Sp::ZERO, Sp::ZERO)?, w)?
                .x
                .0;
            Ok(())
        };
        for op in result.paths.iter_mut().flatten() {
            match op {
                PathOp::MoveTo(x, _) | PathOp::LineTo(x, _) => flip(x)?,
                PathOp::QuadTo(a, _, b, _) => {
                    flip(a)?;
                    flip(b)?;
                }
                PathOp::CubicTo(a, _, b, _, c, _) => {
                    flip(a)?;
                    flip(b)?;
                    flip(c)?;
                }
                PathOp::Close => {}
            }
        }
        Ok(result)
    }
    pub fn check_labels(&self, f: &mut Fuel) -> Result<()> {
        let plot = self
            .boxes
            .iter()
            .find(|b| b.0 == ChartBoxRole::PlotArea)
            .ok_or(Error::LabelCollision)?
            .2;
        if plot.width.0 <= 0 || plot.height.0 <= 0 {
            return Err(Error::LabelCollision);
        }
        for (i, l) in self.labels.iter().enumerate() {
            let r = l.bounds;
            f.step(1 + i)?;
            if r.x.0 < 0
                || r.y.0 < 0
                || r.width.0 <= 0
                || r.height.0 <= 0
                || r.right().ok_or(Error::Arithmetic)?.0 > self.emu_width
                || r.bottom().ok_or(Error::Arithmetic)?.0 > self.emu_height
                || overlaps(plot, r)?
            {
                return Err(Error::LabelCollision);
            }
            for other in &self.labels[..i] {
                if overlaps(r, other.bounds)? {
                    return Err(Error::LabelCollision);
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedCell {
    pub start: usize,
    pub end: usize,
    pub x: Sp,
    pub width: Sp,
    pub text_x: Sp,
    pub text_width: Sp,
    pub lines: Vec<Line>,
    pub nested: Vec<Unit>,
    pub nested_x: Sp,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text(Line),
    TableRow {
        columns: Vec<Sp>,
        cells: Vec<PlacedCell>,
    },
    Chart(ChartGeometry),
    Fixed,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    pub width: Sp,
    pub height: Sp,
    pub content: Content,
}
impl Unit {
    pub(crate) fn lines(&self) -> u64 {
        match &self.content {
            Content::Text(_) => 1,
            Content::TableRow { cells, .. } => cells
                .iter()
                .map(|c| c.lines.len() as u64 + c.nested.iter().map(Self::lines).sum::<u64>())
                .sum(),
            _ => 0,
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Variant {
    pub units: Vec<Unit>,
    pub headers: usize,
    pub whole_rows: BTreeMap<usize, (usize, Unit)>,
    pub cost: u128,
    pub looseness: Vec<i32>,
    pub offset: Sp,
}
fn rect([x, y, w, h]: [i64; 4]) -> Result<BboxSp> {
    Ok(BboxSp::new(Sp(x), Sp(y), Sp(w), Sp(h))?)
}
struct ChartLabels<'a> {
    inner: &'a mut dyn LabelMeasurer,
    m: Micro<'a>,
}
impl LabelMeasurer for ChartLabels<'_> {
    fn measure_text_emu(
        &mut self,
        text: &str,
        family: &str,
        size: i32,
        bold: bool,
        italic: bool,
        f: &mut Fuel,
    ) -> core::result::Result<(i64, i64), DrawingError> {
        let (w, h) = self
            .inner
            .measure_text_emu(text, family, size, bold, italic, f)?;
        let metrics = || -> Result<(i64, i64)> {
            require(w >= 0 && h >= 0, "label metrics")?;
            let em = Sp(i64::from(size) * 127);
            let gaps = i64::try_from(shape::label_gaps(text)).map_err(|_| Error::Arithmetic)?;
            Ok((
                add(
                    self.m.scale(Sp(w))?,
                    self.m
                        .track(em)?
                        .checked_mul(gaps)
                        .ok_or(Error::Arithmetic)?,
                )?
                .0,
                self.m.height(Sp(h))?.0,
            ))
        };
        metrics().map_err(|_| DrawingError::InvalidChart("label units"))
    }
}
fn category_axis(xml: &str, f: &mut Fuel) -> Result<bool> {
    use weavon_base::xml::{XmlEvent, XmlReader};
    let mut reader = XmlReader::new(xml, f);
    let mut category = true;
    while let Some(event) = reader.read_event().map_err(DrawingError::from)? {
        if let XmlEvent::Start {
            name, attributes, ..
        } = event
        {
            match name.rsplit(':').next() {
                Some("bubbleChart" | "scatterChart" | "dateAx") => category = false,
                Some("barDir")
                    if attributes
                        .iter()
                        .any(|a| a.name == "val" && a.value == "bar") =>
                {
                    category = false
                }
                _ => {}
            }
        }
    }
    Ok(category)
}
fn chart(
    c: &Chart,
    size: (Sp, Sp),
    labels: &mut ChartLabels<'_>,
    rtl: bool,
    f: &mut Fuel,
) -> Result<ChartGeometry> {
    let (w, h) = (emu(size.0)?, emu(size.1)?);
    if w <= 0 || h <= 0 {
        return Err(Error::LabelCollision);
    }
    let d = evaluate_chart_xml(&c.xml, (w, h), &ThemePalette::default(), labels, f)?;
    let mut scene = ChartGeometry {
        emu_width: w,
        emu_height: h,
        boxes: Vec::new(),
        labels: Vec::new(),
        paths: Vec::new(),
        original_digest: d.geometry_digest,
    };
    for b in d.chart_boxes.into_vec() {
        scene.boxes.push((b.role, b.id, rect(b.rect_emu)?));
    }
    for l in d.labels.into_vec() {
        let b = rect(l.rect_emu)?;
        let (width, height) = labels.measure_text_emu(
            &l.text,
            "Calibri",
            l.size_hundredths_pt,
            l.size_hundredths_pt == 1400,
            false,
            f,
        )?;
        let (sin, cos) = weavon_base::math::sin_cos_degrees(l.rotation_60k as f64 / 60000.0);
        let extent = |w: i64, h: i64| (w as f64 * cos.abs() + h as f64 * sin.abs() + 0.5) as i64;
        if extent(width, height) > b.width.0 || extent(height, width) > b.height.0 {
            return Err(Error::LabelCollision);
        }
        scene.labels.push(Label {
            text: l.text,
            bounds: b,
            rotation: l.rotation_60k,
        });
    }
    for path in d.paths.into_vec() {
        scene.paths.push(path.ops.into_vec());
    }
    let mut present = BTreeMap::new();
    for l in &scene.labels {
        *present.entry(&l.text).or_insert(0usize) += 1;
    }
    for expected in &c.required_labels {
        let count = present.get_mut(expected).ok_or(Error::LabelCollision)?;
        *count = count.checked_sub(1).ok_or(Error::LabelCollision)?;
    }
    scene.position_labels()?;
    if rtl && c.mirror_categories && category_axis(&c.xml, f)? {
        let mirrored = scene.reflected()?;
        if mirrored.reflected()? != scene {
            return Err(Error::Mismatch);
        }
        scene = mirrored;
    }
    scene.check_labels(f)?;
    Ok(scene)
}
fn twips(v: Sp) -> Twips {
    Twips(((i128::from(v.0) * 20 + 65535) / 65536) as i64)
}
fn sp(v: Twips) -> Result<Sp> {
    Ok(Sp(ratio(v.0, SP_PER_PT, 20)?))
}
fn height(units: &[Unit]) -> Result<Sp> {
    units.iter().try_fold(Sp::ZERO, |a, b| add(a, b.height))
}

fn charge_runs(runs: &[RunPlacement], f: &mut Fuel) -> Result<()> {
    charge(f, 128, runs.len())?;
    for run in runs {
        f.step(1 + run.glyphs.len())?;
        charge(f, 40, run.glyphs.len())?;
        charge(f, 40, run.ink.len())?;
        f.reserve(run.text.len())?;
        f.reserve(run.family.len())?;
    }
    Ok(())
}

fn charge_cell(lines: &[Line], nested: &[Unit], f: &mut Fuel) -> Result<()> {
    charge(f, 128, lines.len())?;
    for line in lines {
        f.reserve(line.logical.len())?;
        charge_runs(&line.runs, f)?;
        charge(f, 88, line.ruby.len())?;
        for ruby in &line.ruby {
            f.reserve(ruby.base.len())?;
            f.reserve(ruby.reading.len())?;
            charge_runs(&ruby.runs, f)?;
        }
    }
    charge(f, 160, nested.len())?;
    for unit in nested {
        if let Content::TableRow { columns, cells } = &unit.content {
            charge(f, 8, columns.len())?;
            charge(f, 104, cells.len())?;
            for child in cells {
                charge_cell(&child.lines, &child.nested, f)?;
            }
        }
    }
    Ok(())
}

impl PlacedCell {
    fn with_content(
        &self,
        lines: &[Line],
        nested: &[Unit],
        nested_x: Sp,
        f: &mut Fuel,
    ) -> Result<Self> {
        charge(f, 104, 1)?;
        charge_cell(lines, nested, f)?;
        Ok(Self {
            lines: lines.to_vec(),
            nested: nested.to_vec(),
            nested_x,
            ..*self
        })
    }
}

struct CellVariant {
    cell: PlacedCell,
    cost: u128,
    looseness: Vec<i32>,
}
impl Measure<'_> {
    pub fn variants(
        &mut self,
        b: &Block,
        a: &Assignment<'_>,
        m: Micro<'_>,
        design: &Design,
        input: &ValidatedFit,
        f: &mut Fuel,
    ) -> Result<Vec<Variant>> {
        let width = design.width()?;
        match b {
            Block::Fixed {
                width: w,
                height: h,
            } => {
                if *w > width {
                    return Err(Error::Unbreakable);
                }
                Ok(vec![Variant {
                    units: vec![Unit {
                        width: *w,
                        height: *h,
                        content: Content::Fixed,
                    }],
                    ..Default::default()
                }])
            }
            Block::Paragraph(p) => {
                let edge = |m: PageMarginsSp| {
                    if self.p.mirror_spreads {
                        m.left
                    } else {
                        m.right
                    }
                };
                let limit = edge(design.margins(1)).min(edge(design.margins(2)));
                let measures = Measures {
                    width,
                    margin: limit,
                    input: Some(input),
                    windows: wrap_windows(design, width, f)?,
                };
                let mut variants = Vec::new();
                for lines in self.paragraph(p, a, m, measures, f)? {
                    let cost = lines
                        .demerits
                        .checked_add(lines.penalty)
                        .ok_or(Error::Arithmetic)?;
                    let units = lines
                        .lines
                        .into_iter()
                        .map(|line| Unit {
                            width: line.width,
                            height: line.height,
                            content: Content::Text(line),
                        })
                        .collect();
                    variants.push(Variant {
                        units,
                        cost,
                        looseness: vec![lines.looseness],
                        ..Default::default()
                    });
                }
                Ok(variants)
            }
            Block::Chart(c) => {
                let mut labels = ChartLabels {
                    inner: self.labels,
                    m,
                };
                let mut options = Vec::new();
                for &size in &c.sizes {
                    if size.0 > width {
                        continue;
                    }
                    let bytes = 16_384usize.saturating_add(c.xml.len().saturating_mul(64));
                    match portable(f, bytes, |f| {
                        chart(c, size, &mut labels, self.p.mirror_spreads, f)
                    }) {
                        Ok(scene) => options.push(Variant {
                            units: vec![Unit {
                                width: size.0,
                                height: size.1,
                                content: Content::Chart(scene),
                            }],
                            ..Default::default()
                        }),
                        Err(Error::LabelCollision) => continue,
                        Err(e) => return Err(e),
                    }
                }
                if options.is_empty() {
                    Err(Error::LabelCollision)
                } else {
                    Ok(options)
                }
            }
            Block::Table(t) => self.tables(t, a, m, width, false, f),
        }
    }
    fn tables(
        &mut self,
        t: &Table,
        a: &Assignment<'_>,
        m: Micro<'_>,
        available: Sp,
        nested: bool,
        f: &mut Fuel,
    ) -> Result<Vec<Variant>> {
        let mut cells = Vec::new();
        for row in &t.rows {
            let mut specs = Vec::new();
            for cell in row {
                let (min, max) = self.content_width(&cell.paragraph, a, m, f)?;
                let margin = Some(twips(cell.inset));
                specs.push(CellSpec {
                    span: cell.span,
                    margins: Sides {
                        left: margin,
                        right: margin,
                    },
                    content: ContentWidth {
                        min: twips(min),
                        max: twips(max),
                    },
                    ..Default::default()
                });
            }
            cells.push(specs);
        }
        let rows: Vec<_> = cells
            .iter()
            .map(|c| RowSpec {
                cells: c,
                ..Default::default()
            })
            .collect();
        let mut options = Vec::new();
        let mut tried = BTreeSet::new();
        let mut failure = Error::Unbreakable;
        for &width in t
            .widths
            .iter()
            .chain(t.widths.is_empty().then_some(&available))
        {
            if width > available {
                continue;
            }
            let room = Twips(((width.0 as i128 * 20) / 65536) as i64);
            if room.0 == 0 {
                continue;
            }
            for grid in core::iter::once(None).chain(t.grids_twips.iter().map(Some)) {
                let grid: Vec<_> = grid.into_iter().flatten().copied().map(Twips).collect();
                let spec = TableSpec {
                    layout: if grid.is_empty() {
                        TableLayout::Autofit
                    } else {
                        TableLayout::Fixed
                    },
                    grid: &grid,
                    width: PreferredWidth::Fixed(room),
                    rows: &rows,
                    right_to_left: self.p.mirror_spreads,
                    ..Default::default()
                };
                let widths = spec.column_widths(room);
                if widths.iter().any(|v| v.0 <= 0) || !tried.insert(widths.clone()) {
                    continue;
                }
                let sum: Twips = widths.iter().copied().sum();
                if sum > room {
                    continue;
                }
                let mut physical = widths.clone();
                if spec.right_to_left {
                    physical.reverse();
                }
                let mut columns = Vec::new();
                let mut edge = Twips::ZERO;
                for column in physical {
                    let left = sp(edge)?;
                    edge = Twips(edge.0.checked_add(column.0).ok_or(Error::Arithmetic)?);
                    columns.push(sub(sp(edge)?, left)?);
                }
                let offset = if nested {
                    sp(spec.nested_left_edge(
                        Twips((available.0 as i128 * 20 / 65536) as i64),
                        sum,
                        None,
                    ))?
                } else {
                    Sp::ZERO
                };
                let mut alternatives = Vec::new();
                for (row, spec_row) in t.rows.iter().zip(&rows) {
                    let mut start = 0;
                    for (cell, frame) in
                        row.iter()
                            .zip(spec.cell_frames(spec_row, &widths, Twips::ZERO))
                    {
                        let mut range =
                            BboxSp::new(Sp(start), Sp::ZERO, Sp(cell.span as i64), Sp::ZERO)?;
                        start += cell.span as i64;
                        if spec.right_to_left {
                            range = flow::mirror_bbox(range, Sp(widths.len() as i64))?;
                        }
                        let place = PlacedCell {
                            start: range.x.0 as usize,
                            end: range.right().ok_or(Error::Arithmetic)?.0 as usize,
                            x: sp(frame.left)?,
                            width: sub(sp(frame.right)?, sp(frame.left)?)?,
                            text_x: sp(frame.text_left)?,
                            text_width: sub(sp(frame.text_right)?, sp(frame.text_left)?)?,
                            lines: Vec::new(),
                            nested: Vec::new(),
                            nested_x: Sp::ZERO,
                        };
                        let mut variants = Vec::new();
                        let lines = match self.paragraph(
                            &cell.paragraph,
                            a,
                            m,
                            Measures {
                                width: place.text_width,
                                margin: Sp::ZERO,
                                input: None,
                                windows: Vec::new(),
                            },
                            f,
                        ) {
                            Ok(v) => v,
                            Err(e @ (Error::Unbreakable | Error::ClippedInk)) => {
                                failure = e;
                                vec![]
                            }
                            Err(e) => return Err(e),
                        };
                        let children = if let Some(child) = &cell.nested {
                            f.enter()?;
                            let nested = self.tables(child, a, m, place.text_width, true, f);
                            f.leave()?;
                            match nested {
                                Ok(v) => v,
                                Err(e @ (Error::Unbreakable | Error::ClippedInk)) => {
                                    failure = e;
                                    vec![]
                                }
                                Err(e) => return Err(e),
                            }
                        } else {
                            vec![Variant::default()]
                        };
                        for l in &lines {
                            for child in &children {
                                f.step(1)?;
                                charge(f, 4, 1 + child.looseness.len())?;
                                let mut looseness = vec![l.looseness];
                                looseness.extend(&child.looseness);
                                let cost = l
                                    .demerits
                                    .checked_add(l.penalty)
                                    .and_then(|v| v.checked_add(child.cost))
                                    .ok_or(Error::Arithmetic)?;
                                variants.push(CellVariant {
                                    cell: place.with_content(
                                        &l.lines,
                                        &child.units,
                                        child.offset,
                                        f,
                                    )?,
                                    cost,
                                    looseness,
                                });
                            }
                        }
                        alternatives.push(variants);
                    }
                }
                let sizes: Vec<_> = alternatives.iter().map(Vec::len).collect();
                product(&sizes, f, |indices, f| {
                    charge(f, 8, indices.len())?;
                    let chosen: Vec<_> = alternatives
                        .iter()
                        .zip(indices)
                        .map(|(v, &i)| &v[i])
                        .collect();
                    charge(f, 120, 1)?;
                    let mut variant = Variant {
                        headers: t.header_rows,
                        offset,
                        ..Default::default()
                    };
                    let mut first = 0;
                    for (r, row) in t.rows.iter().enumerate() {
                        let choices = &chosen[first..first + row.len()];
                        first += row.len();
                        for choice in choices {
                            variant.cost = variant
                                .cost
                                .checked_add(choice.cost)
                                .ok_or(Error::Arithmetic)?;
                            charge(f, 4, choice.looseness.len())?;
                            variant.looseness.extend(&choice.looseness);
                        }
                        let pieces = if t.split_rows
                            && !nested
                            && r >= t.header_rows
                            && choices.iter().all(|c| c.cell.nested.is_empty())
                        {
                            choices
                                .iter()
                                .map(|c| c.cell.lines.len())
                                .max()
                                .unwrap_or(1)
                        } else {
                            1
                        };
                        let mut row_unit = |piece: Option<usize>| -> Result<Unit> {
                            charge(f, 160, 1)?;
                            charge(f, 8, columns.len())?;
                            charge(f, 32, choices.len())?;
                            let mut cells = Vec::new();
                            let mut heights = Vec::with_capacity(choices.len());
                            for choice in choices {
                                let cell = &choice.cell;
                                let lines = if let Some(at) = piece {
                                    cell.lines.get(at..=at).unwrap_or_default()
                                } else {
                                    &cell.lines
                                };
                                let h = lines
                                    .iter()
                                    .try_fold(height(&cell.nested)?, |v, l| add(v, l.height))?;
                                heights.push(CellHeight {
                                    content: twips(h),
                                    ..Default::default()
                                });
                                cells.push(cell.with_content(
                                    lines,
                                    &cell.nested,
                                    cell.nested_x,
                                    f,
                                )?);
                            }
                            let height = sp(RowHeight::Auto.resolve(Twips::ZERO, &heights))?;
                            Ok(Unit {
                                width: sp(sum)?,
                                height,
                                content: Content::TableRow {
                                    columns: columns.clone(),
                                    cells,
                                },
                            })
                        };
                        let whole = row_unit(None)?;
                        if pieces == 1 {
                            variant.units.push(whole);
                        } else {
                            let start = variant.units.len();
                            for at in 0..pieces {
                                variant.units.push(row_unit(Some(at))?);
                            }
                            f.reserve(64)?;
                            variant.whole_rows.insert(start, (pieces, whole));
                        }
                    }
                    options.push(variant);
                    Ok(())
                })?;
            }
        }
        if options.is_empty() {
            Err(failure)
        } else {
            Ok(options)
        }
    }
}

pub(crate) fn obstacles(design: &Design, page: usize) -> Vec<BboxSp> {
    design
        .anchors
        .iter()
        .filter(|a| a.page == page)
        .flat_map(|a| {
            if a.contour.is_empty() {
                core::slice::from_ref(&a.bounds)
            } else {
                a.contour.as_slice()
            }
        })
        .copied()
        .collect()
}

fn wrap_windows(design: &Design, width: Sp, f: &mut Fuel) -> Result<Vec<breaks::Window>> {
    let pages: BTreeSet<_> = design.anchors.iter().map(|a| a.page).collect();
    let mut windows = Vec::new();
    for page in pages {
        let margins = design.margins(page);
        let preceding = page - 1;
        let repeated = preceding.saturating_sub(design.capacities.len());
        let capacity = design.capacity(page)?.0;
        let before = design.capacities.iter().take(preceding).fold(
            capacity.saturating_mul(i64::try_from(repeated).unwrap_or(i64::MAX)),
            |sum, h| sum.saturating_add(h.0),
        );
        let right = add(margins.left, width)?;
        let boxes = obstacles(design, page);
        let mut edges = BTreeSet::from([margins.top, Sp(i64::MAX)]);
        for b in &boxes {
            edges.insert(b.y.max(margins.top));
            edges.insert(b.bottom().ok_or(Error::Arithmetic)?.max(margins.top));
        }
        let edges: Vec<_> = edges.into_iter().collect();
        for (i, top) in edges.windows(2).enumerate() {
            for bottom in edges.windows(2).skip(i) {
                let bands = flow::available_wrap_intervals(
                    top[0],
                    bottom[1],
                    margins.left,
                    right,
                    &boxes,
                    f,
                )?;
                let available = bands
                    .iter()
                    .filter_map(|b| b.width())
                    .max()
                    .unwrap_or(Sp::ZERO);
                f.reserve(64)?;
                windows.push(breaks::Window {
                    page,
                    page_top: margins.top,
                    before: Sp(before),
                    top: top[0].0..top[1].0,
                    bottom: bottom[0].0..bottom[1].0,
                    width: available,
                });
            }
        }
    }
    Ok(windows)
}
