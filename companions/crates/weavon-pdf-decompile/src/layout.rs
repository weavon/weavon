use super::*;
use crate::unicode::unspaced;
use alloc::collections::BTreeSet;
use weavon_flow::{
    BoxItem, FlowError, GlueItem, OptimizeChooser, ParagraphOptimizeConfig, PenaltyItem,
    ReplayChooser, ReplayPolicy, Sp, StreamItem,
};

impl From<FlowError> for Error {
    fn from(e: FlowError) -> Error {
        match e {
            FlowError::Budget(x) => Error::Budget(x),
            _ => Error::NoFeasibleLayout,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Width {
    Narrow,
    Original,
    Wide,
}
impl Width {
    fn scale(self, x: i32) -> Result<i32> {
        let multiplier = match self {
            Self::Narrow => 3,
            Self::Original => 4,
            Self::Wide => 5,
        };
        x.checked_mul(multiplier).map(|n| n / 4).ok_or(Error::Limit)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub page: usize,
    pub block: usize,
    pub bounds: Rect,
    pub text: String,
    pub discretionary: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub pages: Vec<(i32, i32)>,
    pub lines: Vec<Line>,
}
fn sp(n: i32) -> Result<Sp> {
    Sp::from_milli_pt(i64::from(n)).ok_or(Error::Limit)
}
pub(crate) struct Words {
    items: Vec<StreamItem>,
    offsets: Vec<usize>,
    byte_at: Vec<usize>,
    discretionary: BTreeSet<usize>,
}

impl Words {
    pub fn shape(b: &Block, f: &mut Fuel) -> Result<Self> {
        charge(f, b.text.len() + 1, 320, 32)?;
        let chars = b.text.chars().collect::<Vec<_>>();
        let n = chars.len();
        let mut byte_at = b.text.char_indices().map(|(i, _)| i).collect::<Vec<_>>();
        byte_at.push(b.text.len());
        let mut discretionary = BTreeSet::new();
        for s in &b.sources {
            f.step(24)?;
            if matches!(s.trace, Trace::Hyphen(_))
                && let Ok(i) = byte_at.binary_search(&s.range.end)
            {
                discretionary.insert(i);
            }
        }
        let mut items = Vec::new();
        let mut offsets = Vec::new();
        let mut start = 0;
        let mut width = 0i32;
        let mut i = 0;
        while i < n {
            let advance = |j: usize| {
                if b.advances.len() == n {
                    b.advances[j]
                } else {
                    b.size / 2
                }
            };
            let space = chars[i].is_whitespace() && i > start;
            if !space {
                width = width.checked_add(advance(i)).ok_or(Error::Limit)?;
                i += 1
            }
            let soft = discretionary.contains(&i);
            if space || i == n || soft || breakable(chars[i - 1], chars[i]) {
                items.push(StreamItem::Box(BoxItem::new(
                    sp(width)?,
                    (i - start) as u32,
                )));
                offsets.push(i);
                width = 0;
                if space {
                    let mut glue = 0i32;
                    while i < n && chars[i].is_whitespace() {
                        glue = glue.checked_add(advance(i)).ok_or(Error::Limit)?;
                        i += 1
                    }
                    if i < n {
                        items.push(StreamItem::Glue(GlueItem::new(
                            sp(glue)?,
                            sp(b.size)?,
                            Sp::ZERO,
                        )?));
                        offsets.push(i)
                    }
                } else if i < n {
                    let hyphen = if soft { sp(b.size / 2)? } else { Sp::ZERO };
                    items.push(StreamItem::Penalty(PenaltyItem::new(hyphen, 50, true)));
                    offsets.push(i)
                }
                start = i;
            }
        }
        items.push(StreamItem::Penalty(PenaltyItem::forced_break()));
        offsets.push(n);
        Ok(Self {
            items,
            offsets,
            byte_at,
            discretionary,
        })
    }

    pub fn breaks(&self, width: i64, optimal: bool, f: &mut Fuel) -> Result<Vec<usize>> {
        let widths = [Sp(width.max(1))];
        let indices = if optimal {
            OptimizeChooser::new(ParagraphOptimizeConfig::default())
                .break_paragraph_optimal(&self.items, &widths, f)?
                .break_indices
        } else {
            ReplayChooser::new(ReplayPolicy::default())
                .break_paragraph_greedy(&self.items, &widths, f)?
                .0
        };
        let mut out = Vec::new();
        for i in indices {
            let end = *self.offsets.get(i).ok_or(Error::NoFeasibleLayout)?;
            if end + 1 < self.byte_at.len() {
                out.push(end)
            }
        }
        Ok(out)
    }
}
/// Whether a line can end between two characters without a space.
fn breakable(last: char, next: char) -> bool {
    matches!(last, '-' | '\u{2010}' | '–' | '—' | '/')
        || unspaced(last) && unspaced(next) && next.is_alphanumeric()
}
fn line_width(b: &Block, start: usize, end: usize, soft: bool) -> Result<i32> {
    let mut result = if soft { b.size / 2 } else { 0 };
    for i in start..end {
        result = result
            .checked_add(b.advances.get(i).copied().unwrap_or(b.size / 2))
            .ok_or(Error::Limit)?
    }
    Ok(result.max(1))
}
impl Layout {
    fn wrap(&mut self, index: usize, b: &Block, frame: Rect, f: &mut Fuel) -> Result<i32> {
        let words = Words::shape(b, f)?;
        let n = words.byte_at.len() - 1;
        let mut start = 0;
        let mut y = frame.y;
        let line_height = b.size.checked_add(b.size / 4).ok_or(Error::Limit)?;
        let breaks = words.breaks(sp(frame.w)?.0, false, f)?;
        for end in breaks.into_iter().chain(core::iter::once(n)) {
            let soft = words.discretionary.contains(&end);
            let slice = &b.text[words.byte_at[start]..words.byte_at[end]];
            let ink_end = start + slice.trim_end().chars().count();
            let width = line_width(b, start, ink_end, soft)?;
            if width > frame.w {
                let mut pos = start;
                while pos < end {
                    let mut tail = pos;
                    let mut w = 0i32;
                    while tail < end {
                        let next = w
                            .checked_add(line_width(b, tail, tail + 1, false)?)
                            .ok_or(Error::Limit)?;
                        if next > frame.w {
                            break;
                        }
                        w = next;
                        tail += 1;
                    }
                    if tail == pos {
                        return Err(Error::NoFeasibleLayout);
                    }
                    self.lines.push(Line {
                        page: b.page,
                        block: index,
                        bounds: Rect {
                            x: frame.x,
                            y,
                            w,
                            h: b.size,
                        },
                        text: b.text[words.byte_at[pos]..words.byte_at[tail]].into(),
                        discretionary: false,
                    });
                    y = y.checked_add(line_height).ok_or(Error::Limit)?;
                    pos = tail;
                }
            } else {
                self.lines.push(Line {
                    page: b.page,
                    block: index,
                    bounds: Rect {
                        x: frame.x,
                        y,
                        w: width,
                        h: b.size,
                    },
                    text: slice.into(),
                    discretionary: soft,
                });
                y = y.checked_add(line_height).ok_or(Error::Limit)?;
            }
            start = end;
        }
        Ok(y)
    }

    fn table(
        &mut self,
        index: usize,
        b: &Block,
        t: &Table,
        frame: Rect,
        f: &mut Fuel,
    ) -> Result<()> {
        let _ = t.grid(f)?;
        let step = frame.w / t.columns as i32;
        if step < 1 {
            return Err(Error::NoFeasibleLayout);
        }
        let mut y = frame.y;
        let mut row = 0;
        let mut bottom = y;
        for (i, c) in t.cells.iter().filter(|c| !c.text.is_empty()).enumerate() {
            if c.row != row {
                y = bottom;
                row = c.row
            }
            if c.column.saturating_add(c.col_span) > t.columns {
                return Err(Error::Coverage);
            }
            let mut cell = Block::new(b.page, Kind::Paragraph, Rect::default());
            cell.size = b.size;
            if i > 0 {
                cell.text.push('\t');
                cell.advances.push(0)
            }
            cell.text.push_str(&c.text);
            cell.advances.extend(c.text.chars().map(|_| b.size / 2));
            let bounds = Rect {
                x: frame.x + step * c.column as i32,
                y,
                w: step * c.col_span as i32,
                h: b.size,
            };
            bottom = bottom.max(self.wrap(index, &cell, bounds, f)?);
        }
        Ok(())
    }

    /// Check geometry and compare text, order and block boundaries independently.
    pub fn verify(&self, doc: &RecoveredDoc, f: &mut Fuel) -> Result<()> {
        let mut it = self.lines.iter().enumerate().peekable();
        let mut last_page = 0;
        let mut page_first = 0;
        for (id, b) in doc.blocks.iter().enumerate() {
            let mut remaining = b.text.as_str();
            let mut count = 0;
            while it.peek().is_some_and(|(_, l)| l.block == id) {
                let (i, line) = it.next().ok_or(Error::Coverage)?;
                if line.page < last_page {
                    return Err(Error::Coverage);
                }
                if line.page > last_page {
                    page_first = i;
                    last_page = line.page
                }
                f.step(i - page_first + line.text.len() + 1)?;
                let (w, h) = *self.pages.get(line.page).ok_or(Error::Coverage)?;
                let r = line.bounds;
                if r.x < 0 || r.y < 0 || r.w <= 0 || r.h <= 0 || r.right() > w || r.bottom() > h {
                    return Err(Error::NoFeasibleLayout);
                }
                if self.lines[page_first..i]
                    .iter()
                    .any(|l| overlap(r, l.bounds))
                {
                    return Err(Error::NoFeasibleLayout);
                }
                remaining = remaining.strip_prefix(&line.text).ok_or(Error::Coverage)?;
                count += 1;
            }
            if count == 0 || !remaining.is_empty() {
                return Err(Error::Coverage);
            }
        }
        if it.next().is_some() {
            return Err(Error::Coverage);
        }
        Ok(())
    }
}
fn overlap(a: Rect, b: Rect) -> bool {
    a.right() > b.x && a.x < b.right() && a.bottom() > b.y && a.y < b.bottom()
}
impl RecoveredDoc {
    pub fn reflow(&self, width: Width, f: &mut Fuel) -> Result<Layout> {
        charge(f, self.pages.len(), 128, 8)?;
        let mut result = Layout {
            pages: Vec::new(),
            lines: Vec::new(),
        };
        for &(w, h) in &self.pages {
            result.pages.push((width.scale(w)?, h))
        }
        let mut page_start = 0;
        let mut last = None;
        let mut extra = 0;
        let mut continued = false;
        for (i, b) in self.blocks.iter().enumerate() {
            if last != Some(b.page) {
                page_start = result.lines.len();
                last = Some(b.page);
                continued = false;
            }
            if b.page >= self.pages.len() {
                return Err(Error::Coverage);
            }
            let mut page = b.page.checked_add(extra).ok_or(Error::Limit)?;
            let (w, h) = *result.pages.get(page).ok_or(Error::Coverage)?;
            if w <= 0 || h <= 0 || !b.bounds.valid() || !(0..=1_000_000).contains(&b.size) {
                return Err(Error::Limit);
            }
            charge(f, b.text.len() + 1, 128, 12)?;
            let min_width = if matches!(b.kind, Kind::Image { .. }) {
                1
            } else {
                b.advances
                    .iter()
                    .copied()
                    .max()
                    .unwrap_or(b.size)
                    .max(b.size)
                    .clamp(1, w)
            };
            let x = width.scale(b.bounds.x)?.clamp(0, w - min_width);
            let mut frame = Rect {
                x,
                y: if continued { h / 20 } else { b.bounds.y.max(0) },
                w: width.scale(b.measure)?.max(min_width).clamp(1, w - x),
                h: b.size,
            };
            if let Kind::Image { .. } = b.kind {
                let natural =
                    i64::from(b.bounds.h) * i64::from(frame.w) / i64::from(b.bounds.w.max(1));
                frame.h = natural.clamp(1, i64::from(h)) as i32;
            }
            let start = result.lines.len();
            match &b.kind {
                Kind::Image { .. } => result.lines.push(Line {
                    page: b.page,
                    block: i,
                    bounds: frame,
                    text: String::new(),
                    discretionary: false,
                }),
                Kind::Table(t) => result.table(i, b, t, frame, f)?,
                _ => {
                    result.wrap(i, b, frame, f)?;
                }
            }
            let mut offset = 0i32;
            for j in start..result.lines.len() {
                let mut r = result.lines[j].bounds;
                let top = r.y;
                r.y = r.y.checked_add(offset).ok_or(Error::Limit)?.max(0);
                if r.h > h {
                    return Err(Error::NoFeasibleLayout);
                }
                loop {
                    let mut next = r.y;
                    f.step(j - page_start + 1)?;
                    for other in &result.lines[page_start..j] {
                        if overlap(other.bounds, r) {
                            next = next.max(
                                other
                                    .bounds
                                    .bottom()
                                    .checked_add(b.size / 4)
                                    .ok_or(Error::Limit)?,
                            );
                        }
                    }
                    if next == r.y {
                        break;
                    }
                    r.y = next;
                }
                if r.bottom() > h {
                    if result.pages.len() >= 5000 {
                        return Err(Error::Limit);
                    }
                    charge(f, result.pages.len() + 1, 32, 1)?;
                    page += 1;
                    extra += 1;
                    continued = true;
                    result.pages.insert(page, (w, h));
                    page_start = j;
                    r.y = (h / 20).min(h - r.h);
                }
                offset = r.y - top;
                result.lines[j].bounds = r;
                result.lines[j].page = page;
            }
        }
        result.verify(self, f)?;
        Ok(result)
    }
}
