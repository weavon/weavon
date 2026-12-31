use super::*;
use axes::Axis;

const GAP: i64 = 25400;
pub(super) fn font_size(role: Role) -> i32 {
    match role {
        Role::Title => 1400,
        Role::AxisTitle => 1100,
        _ => 1000,
    }
}
fn manual(n: Node<'_>) -> Option<Node<'_>> {
    n.child("layout")?.child("manualLayout")
}
fn place(n: Node<'_>, [_, _, w, h]: Rect, [x, y, dx, dy]: Rect) -> Rect {
    let start = |key, mode, origin, span: i64| {
        let Some(v) = number(n.val(key)) else {
            return origin;
        };
        let offset = round(v.clamp(-1., 1.) * span as f64);
        if n.val(mode) == "factor" {
            origin + offset
        } else {
            offset
        }
    };
    let l = start("x", "xMode", x, w).clamp(0, w);
    let t = start("y", "yMode", y, h).clamp(0, h);
    let length = |k, m, d, span: i64, origin| {
        let Some(v) = number(n.val(k)) else { return d };
        let len = round(v.clamp(0., 1.) * span as f64);
        if n.val(m) == "edge" {
            len - origin
        } else {
            len
        }
    };
    [
        l,
        t,
        length("w", "wMode", dx, w, l).clamp(0, w - l),
        length("h", "hMode", dy, h, t).clamp(0, h - t),
    ]
}
fn dock(area: &mut Rect, side: &str, amount: i64, overlay: bool) -> Rect {
    let [x, y, w, h] = *area;
    let range = if matches!(side, "l" | "r" | "tr") {
        w
    } else {
        h
    };
    let len = amount.min(range);
    let used = if overlay { 0 } else { (len + GAP).min(range) };
    match side {
        "t" => {
            *area = [x, y + used, w, h - used];
            [x, y, w, len]
        }
        "b" => {
            *area = [x, y, w, h - used];
            [x, y + h - len, w, len]
        }
        "l" => {
            *area = [x + used, y, w - used, h];
            [x, y, len, h]
        }
        _ => {
            *area = [x, y, w - used, h];
            [x + w - len, y, len, h]
        }
    }
}
fn overlay(n: Node<'_>) -> bool {
    n.flag("overlay") || n.bool("overlay")
}
pub(super) fn overlaps([x, y, w, h]: Rect, [l, t, a, b]: Rect) -> bool {
    x < l + a && l < x + w && y < t + b && t < y + h
}
impl Axis<'_> {
    fn label_edge(&self) -> Option<&'static str> {
        match (
            self.node.map_or("", |n| n.val("tickLblPos")),
            self.vertical(),
        ) {
            ("high", true) => Some("r"),
            ("high", false) => Some("t"),
            ("low", true) => Some("l"),
            ("low", false) => Some("b"),
            _ => None,
        }
    }
}
impl Layout<'_> {
    fn measure(&mut self, text: &str, role: Role, rotation: i32, f: &mut Fuel) -> Result<Point> {
        f.step(1 + text.len())?;
        let (w, h) = self.measurer.measure_text_emu(
            text,
            "Calibri",
            font_size(role),
            role == Role::Title,
            false,
            f,
        )?;
        if !(0..=LIMIT).contains(&w) || !(0..=LIMIT).contains(&h) {
            return Err(InvalidChart("text extent"));
        }
        let (s, c) = math::sin_cos_degrees(rotation as f64 / 60000.);
        Ok((
            round(w as f64 * c.abs() + h as f64 * s.abs()),
            round(h as f64 * c.abs() + w as f64 * s.abs()),
        ))
    }
    pub(super) fn allocate(
        &mut self,
        chart: Node<'_>,
        plot: Node<'_>,
        groups: &[Group<'_>],
        axes: &[Axis<'_>],
        f: &mut Fuel,
    ) -> Result<()> {
        let [_, _, w, h] = self.frame;
        let pad = (2 * GAP).min(w / 2).min(h / 2);
        let mut area = [pad, pad, w - 2 * pad, h - 2 * pad];
        if let Some(title) = chart.child("title") {
            let text = title.words(f)?;
            let (width, height) = self.measure(&text, Role::Title, 0, f)?;
            let mut r = dock(&mut area, "t", height, overlay(title));
            r[0] += (r[2] - width).max(0) / 2;
            r[2] = width.min(r[2]);
            if let Some(layout) = manual(title) {
                r = place(layout, self.frame, r)
            }
            self.record(Role::Title, "title", r, Some(&text), 0, f)?;
        }
        if let Some(legend) = chart.child("legend") {
            let side = legend.val("legendPos");
            let mut width = 0;
            let mut height = 0;
            let mut items = BoundedVec::new();
            for g in groups {
                for s in g.series.iter() {
                    let mut item = |text: &str| -> Result<()> {
                        let (w, h) = self.measure(text, Role::Legend, 0, f)?;
                        let item_width = w + h + GAP;
                        if matches!(side, "t" | "b") {
                            width += item_width;
                            height = height.max(h)
                        } else {
                            width = width.max(item_width);
                            height += h + GAP
                        }
                        items.push((string(text, f)?, item_width, h), f)?;
                        Ok(())
                    };
                    if g.kind.round() {
                        for p in s.points.iter() {
                            item(if p.category.is_empty() {
                                &s.name
                            } else {
                                p.category
                            })?
                        }
                        break;
                    } else {
                        item(&s.name)?
                    }
                }
            }
            let horizontal = matches!(side, "t" | "b");
            let mut r = dock(
                &mut area,
                side,
                if horizontal { height } else { width },
                overlay(legend),
            );
            if horizontal {
                r[0] += (r[2] - width).max(0) / 2;
                r[2] = width.min(r[2])
            } else {
                if side != "tr" {
                    r[1] += (r[3] - height).max(0) / 2
                }
                r[3] = height.min(r[3])
            }
            if let Some(layout) = manual(legend) {
                r = place(layout, self.frame, r)
            }
            self.record(Role::Legend, "legend", r, None, 0, f)?;
            let mut cursor = (r[0], r[1]);
            for (text, w, h) in items.into_vec() {
                f.step(1)?;
                let rem = (r[0] + r[2] - cursor.0).max(0);
                let high = (r[1] + r[3] - cursor.1).max(0);
                if rem >= h && high >= h {
                    self.out.labels.push(
                        EvaluatedLabel {
                            text,
                            rect_emu: [
                                cursor.0 + h,
                                cursor.1,
                                (w - GAP).min(rem).saturating_sub(h).max(0),
                                h,
                            ],
                            size_hundredths_pt: 1000,
                            rotation_60k: 0,
                        },
                        f,
                    )?;
                }
                if horizontal {
                    cursor.0 += w
                } else {
                    cursor.1 += h + GAP
                }
            }
        }
        let m = manual(plot);
        if let Some(m) = m.filter(|n| n.val("layoutTarget") == "outer") {
            area = place(m, self.frame, area)
        }
        for a in axes.iter().filter(|a| !a.hidden) {
            f.step(1)?;
            if let Some(title) = a.node.and_then(|n| n.child("title")) {
                let text = title.words(f)?;
                let rotation = if a.vertical() { -5400000 } else { 0 };
                let (w, h) = self.measure(&text, Role::AxisTitle, rotation, f)?;
                let mut r = dock(
                    &mut area,
                    a.side,
                    if a.vertical() { w } else { h },
                    overlay(title),
                );
                let dim = usize::from(a.vertical());
                let size = if dim == 1 { h } else { w };
                r[dim] += (r[dim + 2] - size).max(0) / 2;
                r[dim + 2] = r[dim + 2].min(size);
                if let Some(layout) = manual(title) {
                    r = place(layout, self.frame, r)
                }
                self.record(Role::AxisTitle, a.id, r, Some(&text), rotation, f)?;
            }
            if a.node.is_some_and(|n| n.val("tickLblPos") == "none") {
                continue;
            }
            for row in core::iter::once(&a.ticks).chain(a.outer.iter()) {
                let mut extent = 0;
                for (_, s) in row.iter() {
                    let (w, h) = self.measure(s, Role::AxisLabel, a.rotation, f)?;
                    extent = extent.max(if a.vertical() { w } else { h });
                }
                dock(&mut area, a.label_edge().unwrap_or(a.side), extent, false);
            }
        }
        self.plot = m
            .filter(|m| m.val("layoutTarget") != "outer")
            .map_or(area, |m| place(m, self.frame, area));
        Ok(())
    }
    pub(super) fn draw_axes(&mut self, axes: &[Axis<'_>], f: &mut Fuel) -> Result<()> {
        let [x, y, w, h] = self.plot;
        for a in axes.iter().filter(|a| !a.hidden) {
            f.step(1 + axes.len())?;
            let cross = axes
                .iter()
                .find(|b| b.id == a.cross)
                .ok_or(InvalidChart("cross axis"))?;
            let origin = a.crossing(cross, self.plot);
            let line = if a.vertical() {
                [origin, y, 0, h]
            } else {
                [x, origin, w, 0]
            };
            self.record(Role::AxisLine, a.id, line, None, 0, f)?;
            self.line(
                (line[0], line[1]),
                (line[0] + line[2], line[1] + line[3]),
                Color::BLACK,
                f,
            )?;
            self.tick_marks(a, origin, f)?;
            if a.node.is_some_and(|n| n.val("tickLblPos") == "none") {
                continue;
            }
            let edge = a.label_edge();
            let side = edge.unwrap_or(a.side);
            let anchor = match edge {
                Some("l") => x,
                Some("r") => x + w,
                Some("t") => y,
                Some("b") => y + h,
                _ => origin,
            };
            let mut offset = GAP;
            let mut i = 0;
            for row in core::iter::once(&a.ticks).chain(a.outer.iter()) {
                let mut extent = 0;
                let mut previous = None;
                for (v, s) in row.iter() {
                    let (tw, th) = self.measure(s, Role::AxisLabel, a.rotation, f)?;
                    let pos = a.at(*v, self.plot);
                    extent = extent.max(if a.vertical() { tw } else { th });
                    let (tw, th) = (tw.min(self.frame[2]), th.min(self.frame[3]));
                    let (left, top) = match side {
                        "l" => (anchor - offset - tw, pos - th / 2),
                        "r" => (anchor + offset, pos - th / 2),
                        "t" => (pos - tw / 2, anchor - offset - th),
                        _ => (pos - tw / 2, anchor + offset),
                    };
                    let r = [
                        left.clamp(0, self.frame[2] - tw),
                        top.clamp(0, self.frame[3] - th),
                        tw,
                        th,
                    ];
                    if previous.is_some_and(|r0| overlaps(r, r0)) {
                        continue;
                    }
                    previous = Some(r);
                    f.reserve(64 + a.id.len() * 2)?;
                    self.record(
                        Role::AxisLabel,
                        &format!("{}:{i}", a.id),
                        r,
                        Some(s),
                        a.rotation,
                        f,
                    )?;
                    i += 1;
                }
                offset = (offset + extent + GAP).min(LIMIT);
            }
        }
        Ok(())
    }
    pub(super) fn data_label(
        &mut self,
        position: &str,
        layout: Option<Node<'_>>,
        id: &str,
        text: &str,
        [x, y, w, h]: Rect,
        f: &mut Fuel,
    ) -> Result<()> {
        let (a, b) = self.measure(text, Role::DataLabel, 0, f)?;
        let (a, b) = (a.min(self.frame[2]), b.min(self.frame[3]));
        let mut r = [x + w / 2 - a / 2, y + h / 2 - b / 2, a, b];
        match position {
            "t" | "outEnd" => r[1] = y - b - GAP,
            "b" => r[1] = y + h + GAP,
            "r" => r[0] = x + w + GAP,
            "l" => r[0] = x - a - GAP,
            _ => {}
        }
        if let Some(m) = layout {
            r = place(m, self.frame, r)
        } else {
            let [_, _, width, height] = self.frame;
            r[0] = r[0].clamp(0, (width - a).max(0));
            r[1] = r[1].clamp(0, (height - b).max(0));
            for i in 0..16 {
                let mut free = true;
                for &other in self.occupied.iter().rev().take(64) {
                    f.step(1)?;
                    if overlaps(other, r) {
                        free = false;
                        break;
                    }
                }
                if free {
                    break;
                }
                r[1] = (y + (i / 2 + 1) * (b + GAP) * if i % 2 == 0 { -1 } else { 1 })
                    .clamp(0, (height - b).max(0));
            }
        }
        self.occupied.push(r, f)?;
        self.record(Role::DataLabel, id, r, Some(text), 0, f)
    }
}
