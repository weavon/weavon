use super::{Error, Result, Row, text};
use weavon_base::Fuel;
use weavon_book::BookInput;
use weavon_flow::{ChapterInput, FlowBlock, IncrementalBook, PageModelConfig};

/// The height of a page in lines of two points.
pub const CAPACITY: usize = 336;
pub const LINE: usize = 2;
/// The source pages that flow together. A part starts on a new page, so an edit
/// moves the text of one part only.
const PART: usize = 8;
/// Fonts with small letters for their size. Arimo looks like them at nine tenths
/// of the size.
const SMALL: [&str; 9] = [
    "CM",
    "LM",
    "SFRM",
    "Times",
    "Nimbus",
    "STIX",
    "Garamond",
    "EBGaramond",
    "TeXGyreTermes",
];
pub fn width(columns: usize) -> usize {
    if columns == 2 { 244 } else { 512 }
}
#[derive(Clone)]
pub struct Measure {
    pub lines: Vec<Vec<usize>>,
    pub height: usize,
    /// The characters that no font of the export has.
    pub lost: usize,
}
impl Row {
    pub fn bold(&self) -> bool {
        matches!(self.kind, 1..=6 | 11) || self.kind != 10 && super::bold(&self.font)
    }
    pub fn size(&self) -> usize {
        let mut point = usize::from(self.point);
        if SMALL.iter().any(|f| self.font.starts_with(f)) {
            point = (point * 9).div_ceil(10).max(8);
        }
        match self.kind {
            1..=6 => point.clamp(12, 20),
            7 | 9 | 15 => point.min(9),
            10 | 11 => point.min(10),
            _ => point.min(12),
        }
    }
    pub fn leading(&self) -> usize {
        (self.size() * 6).div_ceil(5)
    }
    /// The space above a heading, in points.
    pub fn lead(&self) -> usize {
        if matches!(self.kind, 1..=6) { 6 } else { 0 }
    }
    pub fn measure(&self, cols: usize) -> Result<Measure> {
        let w =
            width(cols) as f64 / self.cells.len() as f64 - if self.table == 0 { 0. } else { 8. };
        if w < 6. {
            return Err(Error::Size);
        }
        let bold = self.bold();
        let mut lines = Vec::with_capacity(self.cells.len());
        let mut lost = 0;
        for cell in &self.cells {
            let (widths, missing) = text::widths(cell, bold)?;
            lost += missing;
            lines.push(wrap(cell, (w * 1000.) as usize / self.size(), &widths));
        }
        let count = lines.iter().map(Vec::len).max().unwrap_or(1);
        let space = if self.table != 0 { 6 } else { 7 };
        let height = (self.lead() + count * self.leading() + space).div_ceil(LINE);
        if height > CAPACITY {
            return Err(Error::Long);
        }
        Ok(Measure {
            lines,
            height,
            lost,
        })
    }
}

/// Whether a line can end between two characters of east text.
fn parts(before: char, after: char) -> bool {
    (text::east(before) || text::east(after))
        && !"（「『【〈《〔［｛([{“‘".contains(before)
        && !"）」』】〉》〕］｝)]}”’、。，．！？：；ー々".contains(after)
}

/// Break `s` into lines of `limit` thousandths of the font size.
fn wrap(s: &str, limit: usize, widths: &[i32]) -> Vec<usize> {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut line = 0;
    let mut last = None;
    let mut width = 0;
    let mut breaks = Vec::new();
    let mut before = ' ';
    for ((at, c), &w) in s.char_indices().zip(widths) {
        let w = i64::from(w);
        if at > line && parts(before, c) {
            last = Some((at, width));
        }
        before = c;
        if width + w > limit && at > line && !c.is_whitespace() {
            if let Some((end, used)) = last.take() {
                line = end;
                width -= used;
            } else {
                line = at;
                width = 0
            }
            breaks.push(line);
            if width + w > limit && at > line {
                breaks.push(at);
                line = at;
                width = 0
            }
        }
        width += w;
        if c.is_whitespace() || c == '-' {
            last = Some((at + c.len_utf8(), width))
        }
    }
    breaks.push(s.len());
    breaks
}

pub fn input(rows: &[Row], measures: &[Measure]) -> BookInput {
    let mut chapters = Vec::<ChapterInput>::new();
    let mut first = 0;
    for (i, (row, m)) in rows.iter().zip(measures).enumerate() {
        if i == 0 || row.source >= first + PART {
            first = row.source;
            chapters.push(ChapterInput {
                island_id: format!("isl_{i}"),
                chapter_ref: format!("Page {}", row.source + 1),
                blocks: vec![],
            });
        }
        if let Some(chapter) = chapters.last_mut() {
            chapter
                .blocks
                .push(FlowBlock::plain(i as u64, m.height as u32))
        }
    }
    let style = PageModelConfig {
        recto_capacity_lines: CAPACITY as u32,
        verso_capacity_lines: CAPACITY as u32,
        ..Default::default()
    };
    BookInput {
        chapters,
        style,
        window_radius: 1,
    }
}
pub fn solve(input: BookInput) -> Result<IncrementalBook> {
    IncrementalBook::new(
        input.chapters,
        input.style,
        input.window_radius,
        &mut fuel(),
    )
    .map_err(|_| Error::Layout)
}
pub fn fuel() -> Fuel {
    Fuel::new(256 << 20, 400_000_000, 96)
}
