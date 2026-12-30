use super::*;
use crate::{
    sections::Area,
    xml::{El, Parts},
};
use alloc::rc::Rc;
use weavon_flow::BboxSp;
use weavon_office_layout_rules::{
    drawing_wrap::{wrap::*, *},
    units::Emu,
};

pub(crate) fn emu(v: i64) -> Emu {
    Emu(v).scale(12700, PT)
}
pub(crate) fn from_emu(v: Emu) -> i64 {
    v.scale(PT, 12700).0.clamp(-MAX_LENGTH, MAX_LENGTH)
}
fn position(e: El<'_>) -> Position {
    let share = e
        .children()
        .find(|c| matches!(c.name(), "pctPosHOffset" | "pctPosVOffset"));
    if let Some(share) = share {
        Position::Percent(share.text().trim().parse::<i32>().unwrap_or(0).into())
    } else if let Some(align) = e.child("align").text().split_whitespace().next() {
        Position::Align(match align {
            "center" => Align::Center,
            "right" | "bottom" => Align::End,
            "inside" => Align::Inside,
            "outside" => Align::Outside,
            _ => Align::Start,
        })
    } else {
        Position::Offset(Emu(e
            .child("posOffset")
            .text()
            .trim()
            .parse::<i32>()
            .unwrap_or(0)
            .into()))
    }
}
pub(crate) struct Drawing {
    spec: Anchored,
    overlap: bool,
    side: WrapSide,
    polygon: Rc<[(i64, i64)]>,
    pub paint: Digest32,
}
impl Drawing {
    pub fn read(
        e: El<'_>,
        parts: &Parts<'_>,
        part: &str,
        port: &mut dyn DrawingMlPort,
        f: &mut Fuel,
    ) -> Result<Self> {
        let extent = e.child("extent");
        let dims = (extent.num("cx", 12700), extent.num("cy", 12700));
        let chart = e
            .find("chart")
            .attr("id")
            .and_then(|id| parts.target(part, id));
        let path = chart.unwrap_or(part);
        let bytes;
        let raw = if let Some(p) = chart.and_then(|p| parts.package.part(p)) {
            bytes = p.read(&mut weavon_office_io::session(f))?;
            core::str::from_utf8(&bytes).map_err(|_| WordLayoutError::Invalid("chart encoding"))?
        } else {
            e.raw()
        };
        f.step(raw.len())?;
        let m = port.measure_drawing(path, raw, dims, f)?;
        if [m.width_sp.0, m.height_sp.0]
            .iter()
            .any(|v| !(0..=MAX_LENGTH).contains(v))
        {
            return Err(WordLayoutError::Invalid("drawing size"));
        }
        let x = e.child("positionH");
        let y = e.child("positionV");
        let horizontal = match x.attr("relativeFrom") {
            Some("margin") => HorizontalBase::Margin,
            Some("page") => HorizontalBase::Page,
            Some("character") => HorizontalBase::Character,
            Some("leftMargin") => HorizontalBase::LeftMargin,
            Some("rightMargin") => HorizontalBase::RightMargin,
            Some("insideMargin") => HorizontalBase::InsideMargin,
            Some("outsideMargin") => HorizontalBase::OutsideMargin,
            _ => HorizontalBase::Column,
        };
        let vertical = match y.attr("relativeFrom") {
            Some("margin") => VerticalBase::Margin,
            Some("page") => VerticalBase::Page,
            Some("line") => VerticalBase::Line,
            Some("topMargin") => VerticalBase::TopMargin,
            Some("bottomMargin") => VerticalBase::BottomMargin,
            Some("insideMargin") => VerticalBase::InsideMargin,
            Some("outsideMargin") => VerticalBase::OutsideMargin,
            _ => VerticalBase::Paragraph,
        };
        let element = e
            .children()
            .find(|c| c.name().starts_with("wrap"))
            .unwrap_or_default();
        let wrap = match element.name() {
            "wrapSquare" => Wrap::Square,
            "wrapTight" => Wrap::Tight,
            "wrapThrough" => Wrap::Through,
            "wrapTopAndBottom" => Wrap::TopAndBottom,
            _ => Wrap::None {
                behind: e.flag("behindDoc", false),
            },
        };
        let side = match element.attr("wrapText") {
            Some("left") => WrapSide::Left,
            Some("right") => WrapSide::Right,
            Some("largest") => WrapSide::Largest,
            _ => WrapSide::Both,
        };
        let mut polygon = BoundedVec::new();
        for pt in element.child("wrapPolygon").children() {
            f.step(1)?;
            polygon.push((pt.num("x", 0), pt.num("y", 0)), f)?;
        }
        if polygon.len() < 3 {
            polygon = m.wrap_polygon_21600;
        }
        let dist = |key| Emu(element.num(key, e.num(key, 0)));
        let spec = Anchored {
            size: Size {
                width: emu(m.width_sp.0).max(Emu(1)),
                height: emu(m.height_sp.0).max(Emu(1)),
            },
            horizontal: (horizontal, position(x)),
            vertical: (vertical, position(y)),
            wrap,
            distances: Distances {
                top: dist("distT"),
                bottom: dist("distB"),
                left: dist("distL"),
                right: dist("distR"),
            },
        };
        Ok(Self {
            spec,
            overlap: e.flag("allowOverlap", true),
            side,
            polygon: polygon.into_vec().into(),
            paint: m.paint_digest,
        })
    }
    pub fn size(&self) -> (i64, i64) {
        (
            from_emu(self.spec.size.width),
            from_emu(self.spec.size.height),
        )
    }
    /// Whether the place depends on the text around the anchor and not on the page.
    pub fn follows_text(&self) -> bool {
        matches!(
            self.spec.vertical.0,
            VerticalBase::Paragraph | VerticalBase::Line
        )
    }
    pub fn moves_text(&self) -> bool {
        self.spec.wrap.moves_text()
    }
    pub fn place(&self, mode: CompatMode, area: Area, y: i64, number: i64) -> Rect {
        let anchor = Anchor {
            column_left: emu(area.left),
            column_width: emu(area.width()),
            character: emu(area.left),
            paragraph_top: emu(y),
            line_top: emu(y),
            line_height: emu(12 * PT),
        };
        self.spec.place(mode, &page(area, number), &anchor)
    }
}
/// The page around a text area.
pub(crate) fn page(area: Area, number: i64) -> Page {
    Page {
        size: Size {
            width: emu(area.page_width),
            height: emu(area.page_height),
        },
        text: Rect {
            left: emu(area.left),
            right: emu(area.right),
            top: emu(sp(area.top)),
            bottom: emu(sp(area.bottom)),
        },
        even: number % 2 == 0,
    }
}
#[derive(Clone)]
struct Obstacle {
    area: Rect,
    wrap: Wrap,
    side: WrapSide,
    distances: Distances,
    polygon: Rc<[(i64, i64)]>,
}
#[derive(Default)]
pub(crate) struct Obstacles {
    occupied_boxes: BoundedVec<Rect>,
    text_exclusions: BoundedVec<Obstacle>,
}
pub(crate) fn bbox(r: Rect) -> Result<BboxSp> {
    Ok(BboxSp::new(
        Sp(from_emu(r.left)),
        Sp(from_emu(r.top)),
        Sp(from_emu(r.width())),
        Sp(from_emu(r.height())),
    )?)
}
/// A rectangle at a distance in scaled points.
pub(crate) fn moved(r: Rect, dx: i64, dy: i64) -> Rect {
    Rect {
        left: r.left + emu(dx),
        top: r.top + emu(dy),
        right: r.right + emu(dx),
        bottom: r.bottom + emu(dy),
    }
}
impl Obstacles {
    pub fn move_text(&self) -> bool {
        !self.text_exclusions.is_empty()
    }
    pub fn copy(&self, f: &mut Fuel) -> Result<Self> {
        let mut copy = Self::default();
        copy.occupied_boxes
            .extend_from_slice(&self.occupied_boxes, f)?;
        f.step(self.occupied_boxes.len())?;
        for item in self.text_exclusions.iter() {
            f.step(1)?;
            copy.text_exclusions.push(item.clone(), f)?;
        }
        Ok(copy)
    }
    pub fn resolve(&self, mut r: Rect, overlap: bool, f: &mut Fuel) -> Result<Rect> {
        if !overlap {
            let height = r.height();
            for prev in self.occupied_boxes.iter() {
                f.step(1)?;
                if prev.top >= r.bottom {
                    break;
                }
                if r.left < prev.right && prev.left < r.right && prev.bottom > r.top {
                    r.top = prev.bottom;
                    r.bottom = r.top + height;
                }
            }
        }
        Ok(r)
    }
    pub fn drawing_rect(&self, d: &Drawing, rect: Rect, f: &mut Fuel) -> Result<Rect> {
        self.resolve(rect, d.overlap, f)
    }
    fn add(&mut self, o: Obstacle, f: &mut Fuel) -> Result<()> {
        f.step(self.occupied_boxes.len() + 1)?;
        let pos = self
            .occupied_boxes
            .partition_point(|r| (r.top, r.left) <= (o.area.top, o.area.left));
        self.occupied_boxes.push(o.area, f)?;
        self.occupied_boxes[pos..].rotate_right(1);
        if o.wrap.moves_text() {
            self.text_exclusions.push(o, f)?;
        }
        Ok(())
    }
    pub fn drawing(&mut self, area: Rect, d: &Drawing, f: &mut Fuel) -> Result<()> {
        self.add(
            Obstacle {
                area,
                wrap: d.spec.wrap,
                side: d.side,
                distances: d.spec.distances,
                polygon: d.polygon.clone(),
            },
            f,
        )
    }
    pub fn table(&mut self, area: Rect, distances: Distances, f: &mut Fuel) -> Result<()> {
        self.add(
            Obstacle {
                area,
                wrap: Wrap::Square,
                side: WrapSide::Both,
                distances,
                polygon: Rc::from([]),
            },
            f,
        )
    }
    /// The place of a line of the height `h` in the column from `x` with the width `w`, at `y`
    /// or below it. An indent can leave less room than a picture needs beside it, and then the
    /// line goes below the picture.
    pub fn band(
        &self,
        (x, w): (i64, i64),
        y: i64,
        h: i64,
        rtl: bool,
        f: &mut Fuel,
    ) -> Result<(i64, i64, i64)> {
        if self.text_exclusions.is_empty() {
            return Ok((x, y, w));
        }
        let mut exclusions = BoundedVec::new();
        let mut cost = 0usize;
        for o in self.text_exclusions.iter() {
            f.step(1)?;
            let n = o.polygon.len() + 1;
            cost = cost
                .checked_add(n.checked_mul(n).ok_or(BudgetError::Overflow)?)
                .ok_or(BudgetError::Overflow)?;
            exclusions.push(
                Exclusion {
                    area: o.area,
                    wrap: o.wrap,
                    side: o.side,
                    distances: o.distances,
                    polygon: &o.polygon,
                },
                f,
            )?;
        }
        let column = Interval {
            left: emu(x),
            right: emu(x + w),
        };
        let least = LEAST_WIDTH.min(column.right - column.left);
        let mut free = Vec::new();
        let mut top = emu(y);
        loop {
            f.step(cost.checked_mul(32).ok_or(BudgetError::Overflow)?)?;
            reserve(f, cost, 192)?;
            let bottom = top + emu(h).max(Emu(1));
            free_parts(top, bottom, column, &exclusions, least, &mut free);
            if let Some(gap) = if rtl { free.last() } else { free.first() } {
                let left = if gap.left == column.left {
                    x
                } else {
                    from_emu(gap.left)
                };
                let right = if gap.right == column.right {
                    x + w
                } else {
                    from_emu(gap.right)
                };
                return Ok((left, from_emu(top).max(y), (right - left).max(1)));
            }
            let next = exclusions
                .iter()
                .filter(|e| e.blocked(top, bottom, column).is_some())
                .map(|e| e.area.bottom + e.distances.bottom)
                .filter(|&b| b > top)
                .min();
            let Some(next) = next else {
                return Ok((x, from_emu(top).max(y), w));
            };
            top = next;
        }
    }
}
