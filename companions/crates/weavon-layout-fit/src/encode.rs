use super::*;
use objects::Variant;
use search::Trial;
use weavon_base::BoundedBuf;

struct Encoder<'f> {
    bytes: BoundedBuf,
    f: &'f mut Fuel,
}
impl Encoder<'_> {
    fn put(&mut self, b: &[u8]) -> Result<()> {
        self.bytes.extend_from_slice(b, self.f)?;
        Ok(())
    }
}
trait Encode {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()>;
}

macro_rules! integer {($($ty:ty),*)=>{$(
    impl Encode for $ty{
        fn write(&self,out:&mut Encoder<'_>)->Result<()>{out.put(&self.to_le_bytes())}
    }
)*}}
integer!(i64, u64, i32, u32, u16, u128);
impl Encode for usize {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()> {
        (*self as u64).write(out)
    }
}
impl Encode for String {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()> {
        self.len().write(out)?;
        out.put(self.as_bytes())
    }
}
impl Encode for Digest32 {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()> {
        out.put(self.as_bytes())
    }
}
macro_rules! tags {($($ty:ty),*)=>{$(
    impl Encode for $ty{
        fn write(&self,out:&mut Encoder<'_>)->Result<()>{out.put(&[*self as u8])}
    }
)*}}
tags!(
    bool,
    Language,
    Align,
    KinsokuMode,
    TextDirection,
    ChartBoxRole
);
macro_rules! fields {($ty:ty,$($field:tt),+)=>{impl Encode for $ty{
    fn write(&self,out:&mut Encoder<'_>)->Result<()>{$(self.$field.write(out)?;)+Ok(())}
}}}
impl<A: Encode, B: Encode> Encode for (A, B) {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()> {
        self.0.write(out)?;
        self.1.write(out)
    }
}
impl<T: Encode> Encode for Option<T> {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()> {
        self.is_some().write(out)?;
        if let Some(v) = self {
            v.write(out)?;
        }
        Ok(())
    }
}
impl<T: Encode> Encode for [T] {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()> {
        self.len().write(out)?;
        for item in self {
            item.write(out)?;
        }
        Ok(())
    }
}
impl<T: Encode> Encode for Vec<T> {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()> {
        self.as_slice().write(out)
    }
}
impl<K: Encode, V: Encode> Encode for BTreeMap<K, V> {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()> {
        self.len().write(out)?;
        for (k, v) in self {
            k.write(out)?;
            v.write(out)?;
        }
        Ok(())
    }
}
impl Encode for Compat {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()> {
        self.no_leading.write(out)?;
        self.no_html_spacing.write(out)?;
        self.printer_dpi.map(core::num::NonZeroU16::get).write(out)
    }
}
impl Encode for Inline {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()> {
        match self {
            Self::Literal(s) => {
                out.put(b"L")?;
                s.write(out)
            }
            Self::Slot(s) => {
                out.put(b"S")?;
                s.write(out)
            }
            Self::Ruby { base, reading } => {
                out.put(b"R")?;
                base.write(out)?;
                reading.write(out)
            }
            Self::Nonbreaking(s) => {
                out.put(b"N")?;
                s.write(out)
            }
        }
    }
}
impl Encode for BoxTable {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()> {
        self.as_ref().write(out)
    }
}
impl Encode for Block {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()> {
        match self {
            Self::Paragraph(p) => {
                out.put(b"P")?;
                p.write(out)
            }
            Self::Table(t) => {
                out.put(b"T")?;
                t.write(out)
            }
            Self::Chart(c) => {
                out.put(b"C")?;
                c.write(out)
            }
            Self::Fixed { width, height } => {
                out.put(b"F")?;
                width.write(out)?;
                height.write(out)
            }
        }
    }
}
impl Encode for Content {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()> {
        match self {
            Self::Text(l) => {
                out.put(b"L")?;
                l.write(out)
            }
            Self::TableRow { columns, cells } => {
                out.put(b"T")?;
                columns.write(out)?;
                cells.write(out)
            }
            Self::Chart(c) => {
                out.put(b"C")?;
                c.write(out)
            }
            Self::Fixed => out.put(b"F"),
        }
    }
}
impl Encode for PathOp {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()> {
        match *self {
            Self::MoveTo(x, y) => {
                out.put(b"M")?;
                (x, y).write(out)
            }
            Self::LineTo(x, y) => {
                out.put(b"L")?;
                (x, y).write(out)
            }
            Self::QuadTo(x, y, u, v) => {
                out.put(b"Q")?;
                (x, y).write(out)?;
                (u, v).write(out)
            }
            Self::CubicTo(x, y, u, v, a, b) => {
                out.put(b"C")?;
                (x, y).write(out)?;
                (u, v).write(out)?;
                (a, b).write(out)
            }
            Self::Close => out.put(b"Z"),
        }
    }
}
fields!((ChartBoxRole, String, BboxSp), 0, 1, 2);
fields!(Sp, 0);
fields!(SlotId, 0);
fields!(CandidateId, 0);
fields!(Choice, slot, candidate);
fields!(Candidate, choice, text, language, penalty);
fields!(Axis, first, last, step, denominator);
fields!(Domain, hz_scale, tracking, leading, policy);
fields!(Setting, hz_scale, tracking, leading);
fields!(Paragraph, language, content);
fields!(Cell, span, paragraph, inset, nested);
fields!(Table, rows, header_rows, split_rows, widths, grids_twips);
fields!(Chart, xml, sizes, mirror_categories, required_labels);
fields!(BboxSp, x, y, width, height);
fields!(PageMarginsSp, left, right, top, bottom);
fields!(
    SpreadLayout,
    page_width,
    page_height,
    left_page_margins,
    right_page_margins,
    direction
);
fields!(
    Anchor, id, page, bounds, alignment, contour, clip, connector
);
fields!(Design, spread, capacities, anchors);
fields!(
    Policy,
    mirror_spreads,
    kinsoku,
    allow_blanks,
    looseness,
    looseness_cost,
    micro_weight,
    optical_limit,
    em,
    family,
    fallback,
    compat,
    grid_600dpi,
    font_digest,
    dictionary
);
fields!(
    ShapedGlyph,
    glyph_id,
    cluster_byte,
    x_advance_sp,
    x_offset_sp,
    y_offset_sp,
    is_breakable_space,
    is_cjk_ideograph
);
fields!(RunPlacement, text, direction, family, x, width, glyphs, ink);
fields!(Ruby, base, reading, x, baseline, runs);
fields!(
    Line, logical, runs, ruby, width, height, baseline, protrusion, hyphenated, end
);
fields!(Label, text, bounds, rotation);
fields!(
    ChartGeometry,
    emu_width,
    emu_height,
    boxes,
    labels,
    paths,
    original_digest
);
fields!(
    PlacedCell, start, end, x, width, text_x, text_width, lines, nested, nested_x
);
fields!(Unit, width, height, content);
impl Encode for Variant {
    fn write(&self, out: &mut Encoder<'_>) -> Result<()> {
        if !self.whole_rows.is_empty() {
            u64::MAX.write(out)?;
            self.whole_rows.write(out)?;
        }
        self.units.write(out)?;
        self.headers.write(out)?;
        self.cost.write(out)?;
        self.looseness.write(out)?;
        self.offset.write(out)
    }
}
fields!(Placement, block, row, repeated, bounds, unit);
fields!(Page, number, capacity, used, placements);
fields!(
    Point, page_count, total_cost, breaks, choices, setting, looseness, tuple
);
fields!(Bound, increase_sp, ends);
fields!(
    Trial, choices, setting, variants, wording, micro, layout, stack
);
const TABLE_VERSION: &[u8] = b"fit.table.v1\0";

pub(crate) fn subtree(v: &Variant, f: &mut Fuel) -> Result<Digest32> {
    let mut out = Encoder {
        bytes: BoundedBuf::new(),
        f,
    };
    out.put(b"fit.block.v1\0")?;
    v.write(&mut out)?;
    Ok(Sha256::digest(&out.bytes))
}

pub(crate) fn table(inv: &Inventory, rows: &[DomainRow], f: &mut Fuel) -> Result<Vec<u8>> {
    let mut out = Encoder {
        bytes: BoundedBuf::new(),
        f,
    };
    out.put(TABLE_VERSION)?;
    rows.len().write(&mut out)?;
    for row in rows {
        row.layers.write(&mut out)?;
    }
    let i = &inv.input;
    inv.domain.write(&mut out)?;
    i.language.write(&mut out)?;
    i.policy.write(&mut out)?;
    i.target.write(&mut out)?;
    i.design.write(&mut out)?;
    i.blocks.write(&mut out)?;
    i.candidates.write(&mut out)?;
    inv.catalog.write(&mut out)?;
    inv.trials.write(&mut out)?;
    Ok(out.bytes.into_vec())
}
pub(crate) fn frame(
    table: Digest32,
    design: &Design,
    point: &Point,
    pages: &[Page],
    f: &mut Fuel,
) -> Result<Vec<u8>> {
    let mut out = Encoder {
        bytes: BoundedBuf::new(),
        f,
    };
    out.put(b"fit.frame.v1\0")?;
    table.write(&mut out)?;
    design.write(&mut out)?;
    point.write(&mut out)?;
    pages.write(&mut out)?;
    Ok(out.bytes.into_vec())
}

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn word(&mut self) -> Result<[u8; 8]> {
        let (head, tail) = self.0.split_at_checked(8).ok_or(Error::Mismatch)?;
        self.0 = tail;
        head.try_into().map_err(|_| Error::Mismatch)
    }
    fn count(&mut self) -> Result<usize> {
        usize::try_from(u64::from_le_bytes(self.word()?)).map_err(|_| Error::Mismatch)
    }
}

pub(crate) fn read_table(inv: &Inventory, bytes: &[u8], f: &mut Fuel) -> Result<Vec<DomainRow>> {
    f.step(bytes.len())?;
    let mut reader = Reader(bytes.strip_prefix(TABLE_VERSION).ok_or(Error::Mismatch)?);
    if reader.count()? != inv.trials.len() {
        return Err(Error::Mismatch);
    }
    let mut rows = Vec::new();
    let last_anchor = inv.design.anchors.iter().map(|a| a.page).max().unwrap_or(0);
    charge(f, 208, inv.trials.len())?;
    for t in &inv.trials {
        let mut row = DomainRow::from(t);
        let n = t
            .stack
            .iter()
            .map(|id| inv.catalog[id].units.len())
            .sum::<usize>();
        let layers = reader.count()?;
        if layers.saturating_sub(1) > inv.page_limit(n)? {
            return Err(Error::Mismatch);
        }
        for page in 0..layers {
            let mut layer = BTreeMap::new();
            let states = reader.count()?;
            if states > n + 1 {
                return Err(Error::Mismatch);
            }
            charge(f, 40, states)?;
            for _ in 0..states {
                let end = reader.count()?;
                let increase_sp = i64::from_le_bytes(reader.word()?);
                if end > n
                    || increase_sp < 0
                    || reader.count()? != page
                    || page > reader.0.len() / 8
                {
                    return Err(Error::Mismatch);
                }
                charge(f, 8, page)?;
                let mut ends = Vec::new();
                for _ in 0..page {
                    ends.push(reader.count()?);
                }
                let b = Bound { increase_sp, ends };
                if end == n && page != 0 {
                    if page >= last_anchor && increase_sp == 0 {
                        row.minimum_pages.get_or_insert(page);
                    }
                    if page == inv.input.target {
                        row.relaxation = Some(inv.relaxation(&b)?);
                    }
                }
                if layer.insert(end, b).is_some() {
                    return Err(Error::Mismatch);
                }
            }
            row.layers.push(layer);
        }
        rows.push(row);
    }
    if table(inv, &rows, f)? != bytes {
        return Err(Error::Mismatch);
    }
    Ok(rows)
}
