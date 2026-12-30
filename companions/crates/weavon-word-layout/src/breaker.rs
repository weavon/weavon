use super::*;
use crate::{
    compat::Compatibility,
    shaping::{Break, Show, Token, east_asian},
    story::Paragraph,
    style_cascade::Alignment,
    unicode::{bidi, lines::Joint},
};
use weavon_flow::{KinsokuClass, classify_kinsoku};
use weavon_office_layout_rules::{
    tabs_lists::{Indents, LabelAlignment, Ruler, TabKind},
    units::Twips,
};

/// The document settings that every line needs.
#[derive(Clone, Copy)]
pub(crate) struct Rules {
    pub compat: Compatibility,
    pub default_tab: i64,
}
/// The room of a line.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Slot {
    pub x: i64,
    pub room: i64,
    /// The distance from the start edge of the column to the start of the line.
    pub start: i64,
    /// The width of the column.
    pub column: i64,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Line {
    pub start: usize,
    pub end: usize,
    /// The width without the spaces at the end.
    pub used: i64,
    pub bounds: LineBox,
    /// The height from the top of the line to the bottom of its text.
    pub text: f64,
    pub hard: Option<Break>,
    pub overfull: bool,
}
impl Line {
    pub fn ends_page(&self) -> bool {
        matches!(self.hard, Some(Break::Page | Break::Column))
    }
    pub fn height(&self) -> f64 {
        self.bounds.height().clamp(pts(1), pts(MAX_LENGTH))
    }
}
/// A token with its place on the page.
#[derive(Clone, Copy)]
pub(crate) struct Placed {
    pub token: usize,
    pub x: i64,
    pub width: i64,
}

/// A tab whose width depends on the text after it.
#[derive(Clone, Copy)]
struct Tab {
    token: usize,
    kind: TabKind,
    /// The distance from the tab to its stop.
    distance: i64,
    text: i64,
    before_point: Option<i64>,
}
impl Tab {
    fn width(&self) -> i64 {
        let back = match self.kind {
            TabKind::Center => self.text / 2,
            TabKind::Right => self.text,
            TabKind::Decimal => self.before_point.unwrap_or(self.text),
            _ => 0,
        };
        self.distance.saturating_sub(back).max(0)
    }
}
#[derive(Clone, Copy, Default)]
struct Pen {
    /// The end of the text before the open tab.
    x: i64,
    tab: Option<Tab>,
    used: i64,
    visible: Option<LineBox>,
    blank: Option<LineBox>,
}
impl Pen {
    fn position(&self) -> i64 {
        self.tab.map_or(self.x, |tab| {
            self.x.saturating_add(tab.width()).saturating_add(tab.text)
        })
    }
    fn close(&mut self) -> Option<(usize, i64)> {
        self.x = self.position();
        self.tab.take().map(|tab| (tab.token, tab.width()))
    }
    fn advance(&mut self, token: &Token, width: i64, bounds: LineBox) {
        if let Some(tab) = &mut self.tab {
            if matches!(token.c, '.' | ',') {
                tab.before_point.get_or_insert(tab.text);
            }
            tab.text = tab.text.saturating_add(width);
        } else {
            self.x = self.x.saturating_add(width);
        }
        let part = if token.is_blank() {
            &mut self.blank
        } else {
            &mut self.visible
        };
        *part = Some(part.map_or(bounds, |old| old.union(bounds)));
    }
}
/// The marks that can hang over the end of a line (`w:overflowPunct`).
fn hangs(c: char) -> bool {
    matches!(c, '、' | '。' | '，' | '．' | '｡' | '､')
}

impl Rules {
    fn width(self, p: &Paragraph<'_>, line_start: usize, at: usize) -> i64 {
        let token = &p.content.tokens[at];
        if at > line_start {
            return token.width.saturating_add(token.lead);
        }
        let opening = classify_kinsoku(token.c, p.para.kinsoku) == KinsokuClass::LineEndForbidden;
        if p.para.compress && opening {
            token.width / 2
        } else {
            token.width
        }
    }
    fn tab(self, p: &Paragraph<'_>, at: usize, x: i64, slot: Slot) -> Option<Tab> {
        let from = slot.start.saturating_add(x);
        let to = |kind, place: i64| Tab {
            token: at,
            kind,
            distance: place.saturating_sub(from).max(0),
            text: 0,
            before_point: None,
        };
        if let Show::Place(kind, indented) = p.content.tokens[at].show {
            let (left, right) = if indented {
                (p.para.left, slot.column.saturating_sub(p.para.right))
            } else {
                (0, slot.column)
            };
            let place = match kind {
                TabKind::Center => left.saturating_add(right) / 2,
                TabKind::Right => right,
                _ => left,
            };
            return Some(to(kind, place));
        }
        let ruler = Ruler {
            stops: &p.para.tabs,
            default_tab: Twips(self.default_tab),
            indents: Indents {
                left: as_tw(p.para.left),
                ..Indents::default()
            },
        };
        let stop = ruler.next_stop(as_tw(from))?;
        let mut tab = to(stop.kind, tw(stop.position.0));
        if stop.kind == TabKind::Left {
            tab.distance = tab.distance.min(slot.room.saturating_sub(x).max(0));
        }
        Some(tab)
    }
    /// The first line of the tokens from `start`.
    pub fn fit(self, p: &Paragraph<'_>, start: usize, slot: Slot, f: &mut Fuel) -> Result<Line> {
        self.scan(p, start, slot, None, f)
    }
    /// Lays out one line. With `widths` the line ends at the given token, and the final width of
    /// each token goes to the list.
    fn scan(
        self,
        p: &Paragraph<'_>,
        start: usize,
        slot: Slot,
        mut widths: Option<(usize, &mut BoundedVec<i64>)>,
        f: &mut Fuel,
    ) -> Result<Line> {
        let tokens = &p.content.tokens[..];
        let limit = widths.as_ref().map_or(tokens.len(), |(end, _)| *end);
        let mut pen = Pen::default();
        let mut open: Option<(usize, Pen)> = None;
        let mut tight: Option<(usize, Pen)> = None;
        let mut hard = None;
        let mut end = limit;
        for at in start..limit {
            f.step(1)?;
            let token = &tokens[at];
            if at > start && widths.is_none() {
                let mut here = pen;
                let mut fits = true;
                if let Show::Hyphen(width) = tokens[at - 1].show {
                    here.x = here.position().saturating_add(width);
                    here.tab = None;
                    here.used = here.x;
                    fits = here.x <= slot.room;
                }
                let spaces = self.compat.wrap_spaces;
                let free = token.joint == Joint::Open && (!spaces || pen.visible.is_some());
                if fits && (free || spaces && token.c == ' ') {
                    open = Some((at, here));
                } else if token.joint >= Joint::Tight {
                    tight = Some((at, pen));
                }
            }
            if let Show::Break(kind) = token.show {
                hard = Some(kind);
                end = at + 1;
                let bounds = p.content.metrics[token.metrics].0;
                pen.advance(token, 0, bounds);
                if let Some((_, list)) = &mut widths {
                    list.push(0, f)?;
                }
                break;
            }
            let bounds = p.content.metrics[token.metrics].0;
            let before = pen;
            let mut width = 0;
            if token.is_tab() {
                f.step(p.para.tabs.len())?;
                if let (Some((tab, width)), Some((_, list))) = (pen.close(), &mut widths) {
                    list[tab - start] = width;
                }
                pen.tab = self.tab(p, at, pen.x, slot);
                let blank = pen.blank.map_or(bounds, |old| old.union(bounds));
                pen.blank = Some(blank);
            } else {
                width = self.width(p, start, at);
                pen.advance(token, width, bounds);
            }
            let space = token.c == ' ' && !self.compat.wrap_spaces;
            let mut hung = false;
            if widths.is_none() && !space && pen.position() > slot.room {
                let room = pen.tab.map_or(slot.room, |tab| {
                    slot.room.max(pen.x.saturating_add(tab.distance))
                });
                hung = p.para.hang && hangs(token.c) && before.position() <= room;
                if !hung
                    && pen.position() > room
                    && let Some((at, best)) = open.or(tight)
                {
                    (end, pen) = (at, best);
                    break;
                }
            }
            if let Some((_, list)) = &mut widths {
                list.push(width, f)?;
            }
            if !space && !hung {
                pen.used = pen.position();
            }
        }
        if let (Some((tab, width)), Some((_, list))) = (pen.close(), &mut widths) {
            list[tab - start] = width;
        }
        let last = end == tokens.len() && hard.is_none();
        let mark = Some(p.mark);
        let bounds = match (pen.visible, pen.blank) {
            (Some(text), _) if last && p.mark_counts => text.union(p.mark),
            (Some(text), _) => text,
            (None, blank) if last => blank.map_or(p.mark, |blank| blank.union(p.mark)),
            (None, blank) => blank.or(mark).unwrap_or_default(),
        };
        let spaced = bounds.spaced(p.para.line);
        Ok(Line {
            start,
            end,
            used: pen.used,
            bounds: spaced,
            text: (spaced.above + bounds.below).min(spaced.height()),
            hard,
            overfull: pen.used > slot.room,
        })
    }
    /// The places of the tokens of a line from left to right.
    pub fn arrange(
        self,
        p: &Paragraph<'_>,
        line: &Line,
        slot: Slot,
        f: &mut Fuel,
    ) -> Result<BoundedVec<Placed>> {
        let tokens = &p.content.tokens[line.start..line.end];
        let mut widths = BoundedVec::new();
        widths.try_reserve_exact(tokens.len(), f)?;
        self.scan(p, line.start, slot, Some((line.end, &mut widths)), f)?;
        let at_end = line.end == p.content.tokens.len();
        if let (Some(last), Some(width)) = (tokens.last(), widths.last_mut())
            && let Show::Hyphen(hyphen) = last.show
            && !at_end
        {
            *width = hyphen;
        }
        let used = self.justify(p, line, slot, &mut widths, f)?;
        let base = u8::from(p.para.rtl);
        let mut levels = BoundedVec::new();
        let mut order = BoundedVec::new();
        for (i, token) in tokens.iter().enumerate() {
            levels.push(token.level, f)?;
            order.push(i, f)?;
        }
        bidi::reset_line(tokens.len(), |i| tokens[i].class, |i| levels[i] = base);
        bidi::reorder(&mut order, &levels, f)?;
        let mut x = slot.x.saturating_add(shift(p, slot.room, used));
        if p.para.rtl {
            let sum = widths.iter().fold(0i64, |sum, w| sum.saturating_add(*w));
            x = x.saturating_sub(sum.saturating_sub(used).max(0));
        }
        let mut out = BoundedVec::new();
        out.try_reserve_exact(order.len(), f)?;
        for &i in order.iter() {
            let (token, width) = (line.start + i, widths[i]);
            if matches!(tokens[i].show, Show::Nothing | Show::Break(_) | Show::Mark) {
                continue;
            }
            out.push(Placed { token, x, width }, f)?;
            x = x.checked_add(width).ok_or(BudgetError::Overflow)?;
        }
        Ok(out)
    }
    /// Shares the free room of a justified line among its spaces and ideographs, and returns the
    /// new width of the text.
    fn justify(
        self,
        p: &Paragraph<'_>,
        line: &Line,
        slot: Slot,
        widths: &mut [i64],
        f: &mut Fuel,
    ) -> Result<i64> {
        let last = line.end == p.content.tokens.len();
        let everywhere = p.para.align == Alignment::Distribute;
        let soft = line.hard == Some(Break::Line) && self.compat.no_expand;
        let excess = slot.room - line.used;
        let filled = everywhere || p.para.align == Alignment::Both && !last && !soft;
        if !filled || excess <= 0 {
            return Ok(line.used);
        }
        let tokens = &p.content.tokens[line.start..line.end];
        f.step(tokens.len().checked_mul(2).ok_or(BudgetError::Overflow)?)?;
        let visible = |t: &Token| !t.is_blank();
        let end = tokens.iter().rposition(visible).unwrap_or(0);
        let from = tokens.iter().rposition(Token::is_tab).map_or(0, |i| i + 1);
        let grows = |i: usize| {
            let (a, b) = (&tokens[i], &tokens[i + 1]);
            let ideographs = east_asian(a.c) || east_asian(b.c);
            a.c == ' ' || (everywhere || ideographs) && b.joint >= Joint::Tight && b.c != ' '
        };
        let gaps = (from..end).filter(|i| grows(*i)).count() as i128;
        let share = |at: i128| (i128::from(excess) * at / gaps) as i64;
        for (at, i) in (0..).zip((from..end).filter(|i| grows(*i))) {
            widths[i] = widths[i].saturating_add(share(at + 1) - share(at));
        }
        Ok(if gaps > 0 { slot.room } else { line.used })
    }
    /// The left edge of the text of a line.
    pub fn left(self, p: &Paragraph<'_>, line: &Line, slot: Slot) -> i64 {
        slot.x.saturating_add(shift(p, slot.room, line.used))
    }
    /// The start of a line from the start edge of its column. The label of a list can start
    /// before the first line does.
    pub fn indent(self, p: &Paragraph<'_>, start: usize) -> i64 {
        if start > 0 {
            return p.para.left;
        }
        let (count, align) = p.content.label;
        let label = p.content.tokens[..count]
            .iter()
            .fold(0i64, |sum, t| sum.saturating_add(t.width));
        let back = match align {
            LabelAlignment::Left => 0,
            LabelAlignment::Center => label / 2,
            LabelAlignment::Right => label,
        };
        p.para
            .left
            .saturating_add(p.para.first)
            .saturating_sub(back)
    }
}
fn shift(p: &Paragraph<'_>, room: i64, used: i64) -> i64 {
    let free = room.saturating_sub(used);
    match (p.para.align, p.para.rtl) {
        (Alignment::Center, _) => free.max(0) / 2,
        (Alignment::End, false) => free.max(0),
        (Alignment::Start | Alignment::Both | Alignment::Distribute, true) => free,
        _ => 0,
    }
}
