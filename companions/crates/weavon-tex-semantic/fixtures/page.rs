use std::fmt::Write;
use weavon_page_diff as pd;
use weavon_tex_semantic::{
    alignment::{PdfMark, PdfPage, PdfReader},
    tap::*,
    *,
};

/// What a mark paints. Text has a size in points, and a fill has a width and a
/// height.
#[derive(Clone, Copy)]
pub enum Shape<'a> {
    Text(&'a str, f64),
    Fill(f64, f64),
}

pub struct Mark<'a> {
    /// The page, from one.
    pub page: u32,
    /// The logical ID and the place in the reading order.
    pub owner: Option<(u64, u64)>,
    pub x: f64,
    pub y: f64,
    pub shape: Shape<'a>,
    /// The text runs up the page.
    pub turned: bool,
    pub actual: &'a str,
    pub alt: Option<&'a str>,
    pub kind: PlacementKind,
    pub copy: Option<u64>,
}

/// The marked content of each page.
pub struct Book {
    pages: Vec<String>,
    marks: u64,
}

impl Default for Book {
    fn default() -> Self {
        let pages = vec![String::new()];
        Self { pages, marks: 0 }
    }
}

const KINDS: [PlacementKind; 6] = [
    PlacementKind::Content,
    PlacementKind::PaginationRepeat,
    PlacementKind::HyphenationPresentation,
    PlacementKind::Header,
    PlacementKind::Footer,
    PlacementKind::Artifact,
];

fn hex(bytes: impl IntoIterator<Item = u8>) -> String {
    bytes.into_iter().map(|b| format!("{b:02x}")).collect()
}

impl Book {
    pub fn paint(&mut self, p: &mut Pass<'_>, m: &Mark<'_>) -> Result<()> {
        let sequence = self.marks;
        let (w, h) = match m.shape {
            Shape::Text(s, size) => (s.len() as f64 * size * 0.6, size),
            Shape::Fill(w, h) => (w, h),
        };
        let (w, h) = if m.turned { (h, w) } else { (w, h) };
        if p.tapping() {
            let unit = |v: f64| (v * SCALE as f64).round() as i64;
            p.emit(Meaning::Ship(
                m.owner.map(|(id, _)| id),
                m.page,
                Placement {
                    atom_id: &format!("a_{sequence}"),
                    x: unit(m.x),
                    y: unit(m.y),
                    w: unit(w),
                    h: unit(h),
                    transform: if m.turned {
                        [0, SCALE, -SCALE, 0, 0, 0]
                    } else {
                        IDENTITY
                    },
                    sequence,
                    kind: m.kind,
                    copy: m.copy,
                    text: m.actual,
                },
            ))?;
        }
        let text = |n: Option<u64>| n.map_or("-1".to_owned(), |n| n.to_string());
        let alt = m.alt.map_or(String::new(), |s| {
            let units = s.encode_utf16().flat_map(u16::to_be_bytes);
            format!("FEFF{}", hex(units))
        });
        self.pages.resize(m.page as usize, String::new());
        let stream = self.pages.last_mut().unwrap();
        write!(
            stream,
            "/Span << /ID {} /Order {} /Copy {} /Kind {} /Meaning <{}> /Alt <{alt}> >> BDC ",
            text(m.owner.map(|o| o.0)),
            text(m.owner.map(|o| o.1)),
            text(m.copy),
            KINDS.iter().position(|k| *k == m.kind).unwrap(),
            hex(m.actual.bytes()),
        )
        .unwrap();
        let (x, y) = (m.x, m.y);
        match m.shape {
            Shape::Text(s, size) if m.turned => {
                let x = x + size;
                writeln!(
                    stream,
                    "BT /F1 {size} Tf 0 1 -1 0 {x} {y} Tm ({s}) Tj ET EMC"
                )
            }
            Shape::Text(s, size) => {
                writeln!(stream, "BT /F1 {size} Tf {x} {y} Td ({s}) Tj ET EMC")
            }
            Shape::Fill(w, h) => {
                writeln!(stream, "q 0 0 1 rg {x} {y} {w} {h} re f Q EMC")
            }
        }
        .unwrap();
        self.marks += 1;
        Ok(())
    }
}

pub fn pdf(book: &Book) -> Vec<u8> {
    let pages = &book.pages;
    let kids: Vec<_> = (0..pages.len())
        .map(|n| format!("{} 0 R", if n == 0 { 3 } else { 4 + 2 * n }))
        .collect();
    let page = |contents: usize| {
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents {contents} 0 R >>"
        )
    };
    let content = |s: &str| format!("<< /Length {} >>\nstream\n{s}endstream", s.len());
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        ),
        page(5),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>".to_owned(),
        content(&pages[0]),
    ];
    for p in &pages[1..] {
        objects.push(page(objects.len() + 2));
        objects.push(content(p));
    }
    let mut s = String::from("%PDF-1.7\n");
    let mut offsets = Vec::new();
    for obj in &objects {
        offsets.push(s.len());
        writeln!(s, "{} 0 obj\n{obj}\nendobj", offsets.len()).unwrap();
    }
    let start = s.len();
    let size = objects.len() + 1;
    write!(s, "xref\n0 {size}\n0000000000 65535 f \n").unwrap();
    for offset in offsets {
        writeln!(s, "{offset:010} 00000 n ").unwrap();
    }
    writeln!(
        s,
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF"
    )
    .unwrap();
    s.into_bytes()
}

/// Reads the marked content that [`pdf`] writes. It shares no state with the writer.
#[derive(Default)]
pub struct FixtureReader;

fn bytes(s: &str) -> Option<Vec<u8>> {
    s.trim_matches(['<', '>'])
        .as_bytes()
        .chunks(2)
        .map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
        .collect()
}

/// Decodes one mark. `index` counts the marks of the document, and `paint_order` those of the page.
fn decode(line: &str, index: u64, paint_order: u64) -> Option<PdfMark> {
    let (dict, paint) = line.strip_prefix("/Span << ")?.split_once(" >> BDC ")?;
    let parts: Vec<_> = dict.split_ascii_whitespace().collect();
    let number = |at: usize| match *parts.get(at)? {
        "-1" => Some(None),
        s => s.parse().ok().map(Some),
    };
    let kind = *KINDS.get(parts.get(7)?.parse::<usize>().ok()?)?;
    let alt = bytes(parts.get(11)?)?;
    let alternative = if alt.is_empty() {
        None
    } else {
        let units = alt
            .strip_prefix(&[254, 255])?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect::<Vec<_>>();
        Some(String::from_utf16(&units).ok()?)
    };
    let atom_id = pd::AtomId::parse(&format!("a_{index}")).ok()?;
    let mut numbers = paint
        .split_ascii_whitespace()
        .filter_map(|s| s.parse::<f64>().ok());
    let atom = if paint.starts_with("BT ") {
        let size = numbers.next()?;
        let turned = paint.contains(" Tm ");
        let (x, y) = if turned {
            let mut position = numbers.skip(4);
            (position.next()?, position.next()?)
        } else {
            (numbers.next()?, numbers.next()?)
        };
        let text = paint.split_once('(')?.1.strip_suffix(") Tj ET EMC")?;
        let advance_pt = text.len() as f64 * size * 0.6;
        let (bbox, transform) = if turned {
            let quarter = pd::Matrix2D::new([0., 1., -1., 0., 0., 0.]);
            let bbox = pd::Bbox::new(x - size, y, x, y + advance_pt);
            (bbox, Some(quarter.ok()?))
        } else {
            (pd::Bbox::new(x, y, x + advance_pt, y + size), None)
        };
        pd::PageAtom::GlyphRun {
            atom_id,
            paint_order,
            bbox_pt: bbox.ok()?,
            clip_id: None,
            transform,
            text: text.into(),
            font_id: pd::SingleLineIdentifier::parse("Courier").ok()?,
            font_size_pt: size,
            origin_pt: pd::Point2D::new(x, y).ok()?,
            advance_pt,
            outline_digest_sha256: pd::Sha256Hex::of_bytes(text.as_bytes()),
            glyph_count: text.len() as u64,
        }
    } else {
        let mut rectangle = numbers.skip(3);
        let (x, y) = (rectangle.next()?, rectangle.next()?);
        let (w, h) = (rectangle.next()?, rectangle.next()?);
        pd::PageAtom::VectorPath {
            atom_id,
            paint_order,
            bbox_pt: pd::Bbox::new(x, y, x + w, y + h).ok()?,
            clip_id: None,
            transform: None,
            paint_op: pd::PathPaintOp::FillNonZero,
            segment_count: 4,
            path_digest_sha256: pd::Sha256Hex::of_bytes(paint.as_bytes()),
            color_space: pd::VectorColorSpace::DeviceRGB,
        }
    };
    Some(PdfMark {
        atom,
        logical: number(1)?,
        order: number(3)?,
        copy: number(5)?,
        kind,
        actual: String::from_utf8(bytes(parts.get(9)?)?).ok()?,
        alternative,
    })
}

/// One mark with its place in the document and on its page.
type Line<'a> = (&'a str, u64, u64);

fn lines(pdf: &[u8]) -> Option<Vec<Vec<Line<'_>>>> {
    let text = std::str::from_utf8(pdf).ok()?;
    let mut index = 0..;
    text.split("\nstream\n")
        .skip(1)
        .map(|s| {
            let marks = s.split_once("endstream")?.0.lines();
            Some(
                marks
                    .zip(index.by_ref())
                    .zip(0..)
                    .map(|((s, i), n)| (s, i, n))
                    .collect(),
            )
        })
        .collect()
}

impl PdfReader for FixtureReader {
    fn read(&mut self, pdf: &[u8], f: &mut Fuel) -> Result<Vec<PdfPage>> {
        f.reserve(pdf.len() * 16)?;
        f.step(pdf.len())?;
        let page = |marks: Vec<Line<'_>>| {
            let marks = marks.into_iter();
            Some(PdfPage {
                width_pt: 612.,
                height_pt: 792.,
                marks: marks
                    .map(|(s, i, n)| decode(s, i, n))
                    .collect::<Option<_>>()?,
            })
        };
        let pages = lines(pdf).ok_or(Error::Drift)?.into_iter().map(page);
        pages.collect::<Option<_>>().ok_or(Error::Drift)
    }
    fn render_owner(
        &mut self,
        pdf: &[u8],
        sequence: u64,
        f: &mut Fuel,
    ) -> pd::Result<pd::PageAtom> {
        f.step(pdf.len())?;
        f.reserve(pdf.len() * 2)?;
        lines(pdf)
            .and_then(|pages| pages.into_iter().flatten().nth(sequence as usize))
            .and_then(|(s, i, n)| decode(s, i, n))
            .map(|m| m.atom)
            .ok_or_else(|| pd::Error::RasterError {
                detail: "missing mark".into(),
            })
    }
}
