//! Recover the text of a PDF, edit it and lay it out again without a server.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod export;
mod glyphs;
mod layout;
mod math;
mod pdf;
mod reading;
mod recover;
mod text;
mod tidy;
use layout::{LINE, Measure, fuel, width};
pub use recover::recover;
use std::{collections::BTreeMap, fmt::Write as _, ops::Range};
pub use text::FONTS;
use weavon_flow::{FlowBlock, IncrementalBook};
pub const MAX_BYTES: usize = 32 << 20;
pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Data,
    Size,
    Budget,
    Scan,
    Unsupported(&'static str),
    Malformed(&'static str),
    Recovery,
    Layout,
    Long,
    Edit,
    Pdf,
    Docx,
}
impl Error {
    pub fn message(&self) -> String {
        match self{
            Self::Unsupported(s)=>return format!("This PDF uses an unsupported feature ({s}). Try a flattened copy with selectable text."),
            Self::Malformed(s)=>return format!("This PDF appears damaged ({s}). Save a new copy and try again."),
            Self::Scan=>"No selectable text was recovered. Run OCR on scanned pages and try again.",
            Self::Data=>"The document or edit is invalid. Open another PDF.",
            Self::Size=>"This document exceeds the local size limit. Try fewer pages or a file under 32 MiB.",
            Self::Budget=>"The PDF exceeded the local work limit. Try a smaller extract.",
            Self::Recovery=>"The reader could not account for the page text. Try a PDF with selectable text.",
            Self::Layout=>"The page could not be laid out within the local budget. Try a shorter section.",
            Self::Long=>"This block is too tall for one column. Shorten the text to keep it on the page.",
            Self::Edit=>"This text is too long for one block or holds a control character. Shorten the text or paste it again.",
            Self::Pdf=>"The PDF could not be exported. Your text is still available as DOCX.",
            Self::Docx=>"Word export failed its package check. Your text is still available as PDF."
        }.into()
    }
}
#[derive(Clone)]
struct Row {
    source: usize,
    kind: u8,
    font: String,
    point: u8,
    table: usize,
    cells: Vec<String>,
}
pub struct Editor {
    rows: Vec<Row>,
    measures: Vec<Measure>,
    book: IncrementalBook,
    chapters: Vec<(usize, usize)>,
    /// The rows of each column of each page.
    pages: Vec<Vec<Range<usize>>>,
    lost: usize,
    columns: usize,
    info: [usize; 6],
    rev: u64,
    bytes: usize,
}

/// Whether the name of a source font says that its letters are heavy.
fn bold(font: &str) -> bool {
    let font = font.to_ascii_lowercase();
    ["bold", "cmbx", "sfbx", "black", "heavy"]
        .iter()
        .any(|w| font.contains(w))
}

fn quoted(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\')
        }
        out.push(c)
    }
    out.push('"')
}

impl Editor {
    /// Lay out the rows that [`recover`] or [`Editor::pack`] wrote.
    pub fn open(data: &[u8]) -> Result<Self> {
        if data.len() > 8 << 20 {
            return Err(Error::Size);
        }
        let mut r = recover::Reader(data);
        let pages = r.num()?;
        let confirmed = r.num()?;
        let total = r.num()?;
        let columns = r.num()?;
        let info = [pages, confirmed, total, r.num()?, r.num()?, r.num()?];
        let count = r.num()?;
        if !(1..=2).contains(&columns) || !(1..=16384).contains(&count) || pages > 1024 {
            return Err(Error::Data);
        }
        let mut rows = Vec::with_capacity(count);
        let mut measures = Vec::with_capacity(count);
        let mut tables = BTreeMap::new();
        for _ in 0..count {
            let source = r.num()?;
            let kind = r.num()?;
            let point = r.num()?;
            let table = r.num()?;
            let n = r.num()?;
            if source >= pages
                || kind > 15
                || !(8..=24).contains(&point)
                || !(1..=32).contains(&n)
                || table == 0 && n != 1
                || table != 0 && *tables.entry(table).or_insert(n) != n
            {
                return Err(Error::Data);
            }
            let font = r.text()?;
            let cells = (0..n).map(|_| r.text()).collect::<Result<Vec<_>>>()?;
            let row = Row {
                source,
                kind: kind as u8,
                point: point as u8,
                table,
                font,
                cells,
            };
            split(row, columns, &mut rows, &mut measures)?;
        }
        let starts = if r.0.is_empty() {
            None
        } else {
            let count = r.num()?;
            Some((0..count).map(|_| r.num()).collect::<Result<Vec<_>>>()?)
        };
        if !r.0.is_empty() {
            return Err(Error::Data);
        }
        let input = layout::input(&rows, &measures);
        let chapters = input
            .chapters
            .iter()
            .enumerate()
            .flat_map(|(c, ch)| (0..ch.blocks.len()).map(move |i| (c, i)))
            .collect();
        let book = layout::solve(input)?;
        let mut editor = Self {
            lost: measures.iter().map(|m| m.lost).sum(),
            rows,
            measures,
            book,
            chapters,
            pages: Vec::new(),
            columns,
            info,
            rev: 0,
            bytes: data.len(),
        };
        editor.paginate();
        if starts.is_some_and(|s| !s.into_iter().eq(editor.starts())) {
            return Err(Error::Layout);
        }
        Ok(editor)
    }
    fn starts(&self) -> impl Iterator<Item = usize> + '_ {
        self.pages.iter().flatten().map(|r| r.start)
    }
    /// Write the current rows and the first row of each column. A second editor
    /// lays the rows out again and refuses the data when a column differs.
    pub fn pack(&self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(self.bytes);
        let [pages, confirmed, total, images, uncertain, missing] = self.info;
        recover::numbers(
            &mut out,
            [
                pages,
                confirmed,
                total,
                self.columns,
                images,
                uncertain,
                missing,
                self.rows.len(),
            ],
        )?;
        for row in &self.rows {
            recover::write(&mut out, row)?;
        }
        let starts = self.starts().collect::<Vec<_>>();
        recover::numbers(&mut out, [starts.len()].into_iter().chain(starts))?;
        Ok(out)
    }
    pub fn text(&self, row: usize, column: usize) -> Option<&str> {
        self.rows.get(row)?.cells.get(column).map(String::as_str)
    }
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }
    pub fn edit(&mut self, index: usize, cell: usize, text: &str) -> Result<()> {
        let old = self.text(index, cell).ok_or(Error::Edit)?;
        if old == text {
            return Ok(());
        }
        let bytes = self.bytes - old.len() + text.len();
        if bytes > 8 << 20 {
            return Err(Error::Size);
        }
        if text.len() > 65_536 || text.chars().any(char::is_control) {
            return Err(Error::Edit);
        }
        let mut row = self.rows[index].clone();
        text.clone_into(&mut row.cells[cell]);
        let m = row.measure(self.columns)?;
        if m.height != self.measures[index].height {
            let (ch, i) = self.chapters[index];
            self.book
                .apply_local_edit(
                    ch,
                    i,
                    FlowBlock::plain(index as u64, m.height as u32),
                    None,
                    &mut fuel(),
                )
                .map_err(|_| Error::Layout)?;
            self.book.clear_undo_history();
            self.paginate();
        }
        self.lost = self.lost - self.measures[index].lost + m.lost;
        self.measures[index] = m;
        self.rows[index] = row;
        self.rev += 1;
        self.bytes = bytes;
        Ok(())
    }
    pub fn verify(&self) -> Result<()> {
        let input = layout::input(&self.rows, &self.measures);
        let session = weavon_book::BookSession::create(
            weavon_book::MemDisk::default(),
            "document",
            input,
            || 0,
            &mut fuel(),
        )
        .map_err(|_| Error::Layout)?;
        if session.book().committed_solution() != self.book.committed_solution() {
            return Err(Error::Layout);
        }
        Ok(())
    }
    fn paginate(&mut self) {
        self.pages.clear();
        let mut last = None;
        for p in &self.book.committed_solution().pages {
            if p.start_block == p.end_block {
                continue;
            }
            let part = self.chapters[p.start_block].0;
            if last != Some(part) || self.pages.last().is_none_or(|v| v.len() == self.columns) {
                self.pages.push(Vec::with_capacity(self.columns));
            }
            if let Some(page) = self.pages.last_mut() {
                page.push(p.start_block..p.end_block)
            }
            last = Some(part);
        }
    }
    pub fn view(&self, focus: usize) -> Result<Vec<u8>> {
        if focus >= self.rows.len() {
            return Err(Error::Data);
        }
        let pages = &self.pages;
        let at = pages
            .partition_point(|p| p[0].start <= focus)
            .checked_sub(1)
            .ok_or(Error::Data)?;
        let mut out = format!(
            r#"{{"page":{},"pages":{},"count":{},"columns":{},"revision":{},"info":{:?},"lost":{},"prev":{},"next":{},"rows":["#,
            at + 1,
            pages.len(),
            self.row_count(),
            self.columns,
            self.rev,
            self.info,
            self.lost,
            pages[at.saturating_sub(1)][0].start,
            pages.get(at + 1).map_or(focus, |p| p[0].start)
        );
        for (col, range) in pages[at].iter().enumerate() {
            let mut top = 0;
            for index in range.clone() {
                let row = &self.rows[index];
                let m = &self.measures[index];
                if index != pages[at][0].start {
                    out.push(',')
                }
                let _ = write!(
                    out,
                    r#"{{"id":{index},"kind":{},"col":{col},"top":{},"height":{},"size":{},"leading":{},"bold":{},"font":"#,
                    row.kind,
                    top + row.lead(),
                    m.height * LINE - row.lead(),
                    row.size(),
                    row.leading(),
                    row.bold()
                );
                quoted(&mut out, &row.font);
                out.push_str(r#","flow":["#);
                for (i, cell) in row.cells.iter().enumerate() {
                    let _ = write!(
                        out,
                        "{}{}",
                        if i > 0 { "," } else { "" },
                        text::Flow::of(cell) as u8
                    );
                }
                out.push_str(r#"],"cells":["#);
                for (i, (s, ends)) in row.cells.iter().zip(&m.lines).enumerate() {
                    if i > 0 {
                        out.push(',')
                    }
                    out.push('[');
                    let mut start = 0;
                    for &end in ends {
                        if start != 0 {
                            out.push(',')
                        }
                        quoted(&mut out, &s[start..end]);
                        start = end;
                    }
                    out.push(']');
                }
                out.push_str("]}");
                top += m.height * LINE;
            }
        }
        out.push_str("]}");
        Ok(out.into_bytes())
    }
}

fn split(
    mut row: Row,
    cols: usize,
    rows: &mut Vec<Row>,
    measures: &mut Vec<Measure>,
) -> Result<()> {
    if rows.len() >= 16_384 {
        return Err(Error::Size);
    }
    match row.measure(cols) {
        Ok(m) => {
            rows.push(row);
            measures.push(m);
            Ok(())
        }
        Err(Error::Long) => {
            let mut tail = row.clone();
            for (s, t) in row.cells.iter_mut().zip(&mut tail.cells) {
                let mid = s
                    .char_indices()
                    .nth(s.chars().count() / 2)
                    .map_or(0, |p| p.0);
                let boundary = s[..mid]
                    .rfind(char::is_whitespace)
                    .filter(|i| *i > mid / 2)
                    .unwrap_or(mid);
                *t = s.split_off(boundary);
            }
            split(row, cols, rows, measures)?;
            split(tail, cols, rows, measures)
        }
        Err(e) => Err(e),
    }
}
