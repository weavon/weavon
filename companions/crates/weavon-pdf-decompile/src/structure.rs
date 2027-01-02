use super::*;
use crate::lines::{Lexicon, Sheet};
use alloc::vec;

impl Block {
    pub(crate) fn new(page: usize, kind: Kind, bounds: Rect) -> Self {
        Self {
            page,
            column: 1,
            kind,
            bounds,
            size: 0,
            font: String::new(),
            text: String::new(),
            sources: Vec::new(),
            inlines: Vec::new(),
            advances: Vec::new(),
            breaks: Vec::new(),
            measure: bounds.w.max(1),
            ambiguous_role: false,
            ambiguous_text: false,
        }
    }
    pub(crate) fn add_mark(&mut self, atom: usize) {
        self.sources.push(SourceSpan {
            atom,
            range: 0..0,
            trace: Trace::Kept,
        });
    }
    pub(crate) fn append(&mut self, mut b: Block, sep: Option<char>) {
        self.bounds = self.bounds.union(b.bounds);
        if self.size == 0 {
            self.size = b.size;
            self.font = b.font
        }
        if let Some(c) = sep {
            self.text.push(c);
            self.advances.push(self.size / 2)
        }
        let base = self.text.len();
        for s in &mut b.sources {
            s.range.start += base;
            s.range.end += base
        }
        for s in &mut b.inlines {
            s.range.start += base;
            s.range.end += base
        }
        self.text.push_str(&b.text);
        self.sources.extend(b.sources);
        self.inlines.extend(b.inlines);
        self.advances.extend(b.advances);
        self.ambiguous_role |= b.ambiguous_role;
        self.ambiguous_text |= b.ambiguous_text;
    }
    /// Whether the report gives this block a column.
    pub(crate) fn declares_column(&self) -> bool {
        !self.kind.chrome() && !matches!(self.kind, Kind::Footnote { .. })
    }
}
fn validate(pages: &[Page], f: &mut Fuel) -> Result<()> {
    if pages.is_empty() || pages.len() > 5000 {
        return Err(Error::Limit);
    }
    let mut total = 0usize;
    for page in pages {
        if !(1..=40_000_000).contains(&page.width) || !(1..=40_000_000).contains(&page.height) {
            return Err(Error::Limit);
        }
        total = total.checked_add(page.atoms.len()).ok_or(Error::Limit)?;
        if total > 200_000 {
            return Err(Error::Limit);
        }
        charge(f, 1, 1024, 20)?;
        charge(f, page.atoms.len(), 4096, 128)?;
        for (index, atom) in page.atoms.iter().enumerate() {
            if let Some(j) = atom.clip
                && (j >= index || !matches!(page.atoms[j].paint, Paint::Clip))
            {
                return Err(Error::Malformed("clip reference"));
            }
            if !atom.bounds.valid() {
                return Err(Error::Malformed("geometry"));
            }
            if let Some(r) = atom.run() {
                charge(f, r.text.len(), 100, 64)?;
                if !(1..=1_000_000).contains(&r.size)
                    || r.baseline.unsigned_abs() > 80_000_000
                    || r.font.len() > 256
                    || r.advances.len() != r.text.chars().count()
                    || r.advances.iter().any(|n| !(0..=40_000_000).contains(n))
                    || r.text.is_empty()
                {
                    return Err(Error::Malformed("glyph run"));
                }
            }
        }
    }
    Ok(())
}

fn images(page: &Page, index: usize, f: &mut Fuel) -> Result<Vec<Block>> {
    let mut out = Vec::new();
    for (id, a) in page.atoms.iter().enumerate() {
        if let Paint::Image { data, .. } = &a.paint {
            f.step(data.len())?;
            let digest = Sha256::digest(data);
            let mut image = Block::new(index, Kind::Image { digest }, a.bounds);
            image.add_mark(id);
            out.push(image)
        }
    }
    Ok(out)
}
fn item_depths(blocks: &mut [Block], em: i32) {
    let mut indents = Vec::new();
    for b in blocks {
        let Kind::Item { depth, .. } = &mut b.kind else {
            continue;
        };
        while indents.last().is_some_and(|&x| x > b.bounds.x + em / 2) {
            indents.pop();
        }
        if indents.last().is_none_or(|&x| x < b.bounds.x - em / 2) {
            indents.push(b.bounds.x)
        }
        *depth = indents.len() - 1;
    }
}
/// Give lines of spaces to the block above them, or to the first block. They
/// carry no meaning, but the ledger needs an owner for them.
fn own_blanks(blocks: &mut Vec<Block>, blanks: Vec<Block>, f: &mut Fuel) -> Result<()> {
    for mut blank in blanks {
        f.step(blocks.len() + 1)?;
        let holds = |b: &&mut Block| {
            !matches!(
                b.kind,
                Kind::Table(_) | Kind::Image { .. } | Kind::Equation { .. }
            )
        };
        let (y, x) = (blank.bounds.y, blank.bounds.x);
        let host = blocks.iter_mut().filter(holds).min_by_key(|b| {
            let below = b.bounds.y > y;
            (below, b.bounds.y.abs_diff(y), b.bounds.x.abs_diff(x))
        });
        let Some(b) = host else {
            blocks.push(blank);
            continue;
        };
        blank.bounds = b.bounds;
        b.append(blank, None);
    }
    Ok(())
}
/// The lines were compared by their visible text. Make room for the spaces that
/// the text of the block keeps at the start of its lines.
fn frame(b: &mut Block) {
    let blank = |c: &char| c.is_whitespace() && *c != '\t';
    let width = |part: &[i32]| part.iter().fold(0i32, |a, &w| a.saturating_add(w));
    if matches!(b.kind, Kind::Table(_) | Kind::Image { .. }) {
        return;
    }
    let count = b.text.chars().take_while(blank).count();
    if count == b.advances.len() {
        return;
    }
    let lead = width(&b.advances[..count]).min(b.bounds.x);
    b.bounds.x -= lead;
    b.bounds.w = b.bounds.w.saturating_add(lead);
    b.measure = b.measure.saturating_add(lead);
    let chars = b.text.chars().collect::<Vec<_>>();
    let mut start = 0;
    for &end in b.breaks.iter().chain([&chars.len()]) {
        let Some(line) = chars.get(start..end) else {
            return;
        };
        let tail = line.iter().rev().take_while(|c| blank(c)).count();
        if line.first().is_some_and(blank) {
            b.measure = b.measure.max(width(&b.advances[start..end - tail]));
        }
        start = end;
    }
}
/// Number the columns of a page from 1 without a gap. A column that holds only
/// notes does not count.
fn number_columns(blocks: &mut [Block]) -> usize {
    let mut used = blocks
        .iter()
        .filter(|b| b.declares_column())
        .map(|b| b.column)
        .collect::<Vec<_>>();
    used.sort_unstable();
    used.dedup();
    for b in blocks {
        b.column = if b.declares_column() {
            used.partition_point(|&c| c < b.column) + 1
        } else {
            1
        };
    }
    used.len()
}
/// Give the rule above the notes and each clip box to the block they serve.
fn own_marks(blocks: &mut [Block], page: &Page, em: i32, f: &mut Fuel) -> Result<()> {
    let mut owner = vec![None; page.atoms.len()];
    for (i, b) in blocks.iter().enumerate() {
        for s in &b.sources {
            owner[s.atom] = Some(i)
        }
    }
    for (id, a) in page.atoms.iter().enumerate() {
        let rule = a.bounds;
        if owner[id].is_some()
            || !matches!(a.paint, Paint::Rule)
            || rule.w < 3 * em
            || rule.h > em / 4
        {
            continue;
        }
        f.step(blocks.len() + 1)?;
        if let Some((i, note)) = blocks.iter_mut().enumerate().find(|(_, b)| {
            matches!(b.kind, Kind::Footnote { .. })
                && b.bounds.x.abs_diff(rule.x) <= em as u32
                && (0..=2 * em).contains(&(b.bounds.y - rule.bottom()))
        }) {
            note.add_mark(id);
            owner[id] = Some(i)
        }
    }
    for (id, a) in page.atoms.iter().enumerate() {
        let Some(index) = owner[id] else { continue };
        let mut clip = a.clip;
        while let Some(j) = clip {
            f.step(1)?;
            if owner[j].is_some() {
                break;
            }
            blocks[index].add_mark(j);
            owner[j] = Some(index);
            clip = page.atoms[j].clip;
        }
    }
    Ok(())
}

pub fn decompile_pdf(bytes: &[u8], f: &mut Fuel) -> Result<RecoveredDoc> {
    recover(&extract_pdf(bytes, f)?, f)
}
/// Recover blocks in reading order. Each step owns one decision: lines, tables,
/// running matter, order, paragraphs, roles, notes.
pub fn recover(input: &(impl PagePaintPort + ?Sized), f: &mut Fuel) -> Result<RecoveredDoc> {
    let pages = input.pages();
    validate(pages, f)?;
    let mut sheets = Vec::new();
    for (i, page) in pages.iter().enumerate() {
        sheets.push(lines::read(page, i, f)?)
    }
    let lexicon = Lexicon::read(&sheets, f)?;
    let typewriter = lines::typewriter(pages);
    for (sheet, page) in sheets.iter_mut().zip(pages) {
        tables::detect(sheet, page, &lexicon, f)?;
    }
    chrome::mark(&mut sheets, pages, f)?;
    let mut doc = RecoveredDoc {
        pages: pages.iter().map(|p| (p.width, p.height)).collect(),
        blocks: Vec::new(),
        columns: 1,
        ambiguous_order: false,
    };
    for (index, (sheet, page)) in sheets.into_iter().zip(pages).enumerate() {
        let Sheet {
            lines,
            em,
            blanks,
            gutters,
            ambiguous,
        } = sheet;
        let (chrome, mut body): (Vec<_>, Vec<_>) = lines.into_iter().partition(|b| b.kind.chrome());
        roles::fractions(&mut body, page, em, f)?;
        body.extend(images(page, index, f)?);
        let mut order = order::Order {
            em,
            gutters: &gutters,
            out: Vec::new(),
            ambiguous,
        };
        order.cut(body, 1, f)?;
        let mut ordered = order.out;
        doc.ambiguous_order |= order.ambiguous | order::minimize(&mut ordered, em, f)?;
        let start = doc.blocks.len();
        let mut body = join::paragraphs(ordered, page, em, &lexicon, typewriter, f)?;
        own_blanks(&mut body, blanks, f)?;
        doc.blocks.extend(body);
        item_depths(&mut doc.blocks[start..], em);
        roles::link_notes(&mut doc.blocks, start, page.height, em, f)?;
        doc.blocks.extend(chrome);
        let local = &mut doc.blocks[start..];
        for b in local.iter_mut() {
            charge(f, b.advances.len(), 8, 4)?;
            frame(b)
        }
        doc.columns = doc.columns.max(number_columns(local));
        own_marks(local, page, em, f)?;
    }
    doc.exact_text_coverage(input, f)?;
    Ok(doc)
}

impl RecoveredDoc {
    /// Compare every owned byte range with the input. A removed end-of-line
    /// hyphen and a repeated overprint remain in the ledger. Inferred
    /// whitespace has no source atom.
    pub fn exact_text_coverage(
        &self,
        input: &(impl PagePaintPort + ?Sized),
        f: &mut Fuel,
    ) -> Result<Coverage> {
        let pages = input.pages();
        let mut seen = Vec::new();
        let mut stats = Coverage::default();
        for p in pages {
            charge(f, 1, 64, 2)?;
            charge(f, p.atoms.len(), 1, 2)?;
            seen.push(vec![false; p.atoms.len()]);
            for a in &p.atoms {
                if let Some(r) = a.run() {
                    f.step(r.text.len())?;
                    stats.input += r.text.chars().count()
                }
            }
        }
        for b in &self.blocks {
            charge(f, b.text.len(), 1, 4)?;
            let mut covered = vec![false; b.text.len()];
            for s in &b.sources {
                f.step(1)?;
                let a = pages
                    .get(b.page)
                    .and_then(|p| p.atoms.get(s.atom))
                    .ok_or(Error::Coverage)?;
                if core::mem::replace(&mut seen[b.page][s.atom], true) {
                    return Err(Error::Coverage);
                }
                if let Some(r) = a.run() {
                    let raw = match s.trace {
                        Trace::Kept => &r.text,
                        Trace::Hyphen(c @ ('-' | '\u{ad}' | '\u{2010}')) => {
                            stats.discretionary += 1;
                            r.text.strip_suffix(c).ok_or(Error::Coverage)?
                        }
                        Trace::Hyphen(_) => return Err(Error::Coverage),
                        Trace::Overprint { of } => {
                            f.step(b.sources.len())?;
                            let first = b
                                .sources
                                .iter()
                                .find(|t| {
                                    t.atom == of && !matches!(t.trace, Trace::Overprint { .. })
                                })
                                .and_then(|t| pages[b.page].atoms[t.atom].run());
                            if first.is_none_or(|first| first.text != r.text) {
                                return Err(Error::Coverage);
                            }
                            stats.overprinted += r.text.chars().count();
                            continue;
                        }
                    };
                    if b.text.get(s.range.clone()) != Some(raw)
                        || covered[s.range.clone()].contains(&true)
                    {
                        return Err(Error::Coverage);
                    }
                    covered[s.range.clone()].fill(true);
                    stats.retained += raw.chars().count();
                }
            }
            for (i, c) in b.text.char_indices() {
                if !covered[i] {
                    if !c.is_whitespace() {
                        return Err(Error::Coverage);
                    }
                    stats.inferred_spaces += 1;
                }
            }
        }
        if stats.input != stats.retained + stats.discretionary + stats.overprinted {
            return Err(Error::Coverage);
        }
        for (p, mask) in pages.iter().zip(seen) {
            if p.atoms
                .iter()
                .zip(mask)
                .any(|(a, yes)| a.run().is_some() && !yes)
            {
                return Err(Error::Coverage);
            }
        }
        Ok(stats)
    }
}
