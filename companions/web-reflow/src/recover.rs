use super::{Error, MAX_BYTES, Result, Row, glyphs::MARK};
use weavon_base::Fuel;
use weavon_pdf_decompile as pdf;

pub(crate) fn problem(e: pdf::Error) -> Error {
    match e {
        pdf::Error::Budget(_) | pdf::Error::Limit => Error::Budget,
        pdf::Error::Unsupported(reason) => Error::Unsupported(reason),
        pdf::Error::Malformed(reason) => Error::Malformed(reason),
        _ => Error::Recovery,
    }
}

pub fn recover(input: &[u8]) -> Result<Vec<u8>> {
    if input.len() > MAX_BYTES {
        return Err(Error::Size);
    }
    let extension = super::reading::preflight(input)?;
    let f = &mut Fuel::new(1 << 30, 800_000_000, 96);
    let whole = if extension {
        super::glyphs::complete(input, f).ok()
    } else {
        None
    };
    let mut parsed = match pdf::extract_pdf(whole.as_deref().unwrap_or(input), f) {
        Err(pdf::Error::Unsupported("unmapped glyph")) if whole.is_none() => {
            let whole = super::glyphs::complete(input, f)?;
            pdf::extract_pdf(&whole, f).map_err(problem)?
        }
        result => result.map_err(problem)?,
    };
    drop(whole);
    for page in &mut parsed.pages {
        super::math::rewrite(page, f)?;
    }
    if parsed.pages.len() > 1024 {
        return Err(Error::Size);
    }
    if !parsed
        .pages
        .iter()
        .flat_map(|p| &p.atoms)
        .any(|a| a.run().is_some_and(|r| !r.text.trim().is_empty()))
    {
        return Err(Error::Scan);
    }
    let mut doc = pdf::recover(&parsed, f).map_err(problem)?;
    let meaning = doc.meaning(&parsed, f).map_err(problem)?;
    drop(parsed);
    let mut images = 0;
    let mut uncertain = usize::from(doc.ambiguous_order);
    let mut columns = 1;
    let two = super::reading::columns(&mut doc);
    if two {
        columns = 2;
        uncertain += 1;
    }
    super::tidy::tidy(&mut doc, two);
    let mut rows = Vec::new();
    for (i, b) in doc.blocks.into_iter().enumerate() {
        let font = clean(b.font);
        let point = (b.size.saturating_add(500) / 1000).clamp(8, 24) as u8;
        uncertain += usize::from(b.ambiguous_role || b.ambiguous_text);
        columns = columns.max(b.column.min(2));
        let base = Row {
            kind: 0,
            font,
            point,
            source: b.page,
            table: 0,
            cells: Vec::new(),
        };
        match b.kind {
            pdf::Kind::Image { .. } => images += 1,
            pdf::Kind::Table(t) => {
                if t.columns == 0 || t.columns > 32 || t.rows.saturating_mul(t.columns) > 16_384 {
                    return Err(Error::Size);
                }
                let mut grid = vec![vec![String::new(); t.columns]; t.rows];
                for cell in t.cells {
                    if cell.col_span > 1 || cell.row_span > 1 {
                        uncertain += 1
                    }
                    let slot = grid
                        .get_mut(cell.row)
                        .and_then(|r| r.get_mut(cell.column))
                        .ok_or(Error::Recovery)?;
                    *slot = clean(cell.text);
                }
                for (r, cells) in grid.into_iter().enumerate() {
                    rows.push(Row {
                        cells,
                        table: i + 1,
                        kind: if r < t.header_rows { 11 } else { 10 },
                        ..base.clone()
                    })
                }
            }
            kind => {
                let kind = match kind {
                    pdf::Kind::Heading(level) => level.clamp(1, 6),
                    pdf::Kind::Footnote { .. } => 7,
                    pdf::Kind::Equation { .. } => 8,
                    pdf::Kind::Caption => 9,
                    pdf::Kind::Quote => 12,
                    pdf::Kind::Code => 13,
                    pdf::Kind::Item { .. } => 14,
                    pdf::Kind::Header | pdf::Kind::Footer | pdf::Kind::Folio => 15,
                    _ => 0,
                };
                let text = clean(b.text);
                if !text.trim().is_empty() {
                    rows.push(Row {
                        kind,
                        cells: vec![text],
                        ..base
                    })
                }
            }
        }
        if rows.len() > 16_384 {
            return Err(Error::Size);
        }
    }
    let mut missing = 0;
    let mut readable = false;
    for cell in rows.iter_mut().flat_map(|r| &mut r.cells) {
        let marks = cell.matches(MARK).count();
        readable |= cell.chars().any(|c| c != MARK && c != ' ');
        if marks > 0 {
            missing += marks;
            *cell = cell.replace(MARK, "□");
        }
    }
    if !readable {
        return Err(Error::Scan);
    }
    let mut bytes = Vec::new();
    if rows.iter().any(|r| r.cells.len() > 14) {
        columns = 1
    }
    numbers(
        &mut bytes,
        [
            doc.pages.len(),
            meaning.confirmed.min(meaning.total.saturating_sub(missing)),
            meaning.total,
            columns,
            images,
            uncertain,
            missing,
            rows.len(),
        ],
    )?;
    for row in &rows {
        write(&mut bytes, row)?;
    }
    Ok(bytes)
}
pub(crate) fn write(out: &mut Vec<u8>, row: &Row) -> Result<()> {
    numbers(
        out,
        [
            row.source,
            row.kind.into(),
            row.point.into(),
            row.table,
            row.cells.len(),
        ],
    )?;
    for s in std::iter::once(&row.font).chain(&row.cells) {
        if out.len().saturating_add(s.len()) > 8 << 20 {
            return Err(Error::Size);
        }
        numbers(out, [s.len()])?;
        out.extend_from_slice(s.as_bytes());
    }
    Ok(())
}
fn clean(text: String) -> String {
    text.replace(['\r', '\n', '\t'], " ").replace(
        |c: char| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'),
        "�",
    )
}
pub(crate) fn numbers(out: &mut Vec<u8>, all: impl IntoIterator<Item = usize>) -> Result<()> {
    for n in all {
        out.extend_from_slice(&u32::try_from(n).map_err(|_| Error::Size)?.to_le_bytes());
    }
    Ok(())
}
pub(crate) struct Reader<'a>(pub &'a [u8]);
impl Reader<'_> {
    pub fn num(&mut self) -> Result<usize> {
        let (value, tail) = self.0.split_first_chunk::<4>().ok_or(Error::Data)?;
        self.0 = tail;
        Ok(u32::from_le_bytes(*value) as usize)
    }
    pub fn text(&mut self) -> Result<String> {
        let len = self.num()?;
        let (head, tail) = self.0.split_at_checked(len).ok_or(Error::Data)?;
        self.0 = tail;
        let s = std::str::from_utf8(head).map_err(|_| Error::Data)?;
        if s.chars().any(char::is_control) {
            return Err(Error::Data);
        }
        Ok(s.to_owned())
    }
}
