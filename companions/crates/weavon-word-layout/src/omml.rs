use super::*;
use crate::xml::El;
use weavon_office_metrics::FontMetrics;
use weavon_opc_kernel::xml_ns::XmlDoc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MathBox {
    pub width_sp: Sp,
    pub ascent_sp: Sp,
    pub descent_sp: Sp,
    pub italic_corr_sp: Sp,
    pub axis_sp: Sp,
}
#[derive(Clone, Copy, Debug)]
pub struct MathConstants {
    pub axis: i64,
    pub numerator: i64,
    pub denominator: i64,
    pub rule: i64,
    pub radical_gap: i64,
    pub sup: i64,
    pub sub: i64,
    pub upper_gap: i64,
    pub lower_gap: i64,
    pub display_min: i64,
    pub script_percent: i64,
}
impl MathConstants {
    pub fn scaled(size: Sp) -> Self {
        let em = size.0.clamp(1, MAX_LENGTH);
        Self {
            axis: em / 4,
            numerator: em * 2 / 3,
            denominator: em * 2 / 3,
            rule: em / 20,
            radical_gap: em / 8,
            sup: em * 2 / 5,
            sub: em / 4,
            upper_gap: em / 8,
            lower_gap: em / 8,
            display_min: em * 3 / 2,
            script_percent: 70,
        }
    }
    pub fn from_face(face: &FontMetrics<'_>, size: Sp) -> Option<Self> {
        let t = face.math_table()?;
        let read = |off: usize| Some(u16::from_be_bytes(*t.get(off..)?.first_chunk()?));
        let pos = usize::from(read(4)?);
        if read(0)? != 1 || pos < 10 {
            return None;
        }
        let scale = |u: i64| {
            weavon_office_layout_rules::units::Emu(size.0)
                .scale(u, i64::from(face.units_per_em.get()))
                .0
                .clamp(0, MAX_LENGTH)
        };
        let val = |i: usize| Some(scale(i64::from(read(pos + 8 + 4 * i)? as i16)));
        Some(Self {
            axis: val(1)?,
            numerator: val(28)?,
            denominator: val(30)?,
            rule: val(34)?,
            radical_gap: val(45)?,
            sup: val(7)?,
            sub: val(4)?,
            upper_gap: val(14)?,
            lower_gap: val(16)?,
            display_min: scale(i64::from(read(pos + 6)?)),
            script_percent: i64::from(read(pos)?).clamp(1, 100),
        })
    }
}
pub fn measure(xml: &str, size: Sp, shaper: &mut dyn Shaper, f: &mut Fuel) -> Result<MathBox> {
    let doc = XmlDoc::parse(xml.as_bytes(), f)?;
    let root = El::root(&doc);
    if !matches!(root.name(), "oMath" | "oMathPara") {
        return Err(WordLayoutError::Invalid("equation"));
    }
    equation(root, size, shaper, f)
}
pub(crate) fn equation(
    root: El<'_>,
    size: Sp,
    shaper: &mut dyn Shaper,
    f: &mut Fuel,
) -> Result<MathBox> {
    if !(1..=MAX_LENGTH).contains(&size.0) {
        return Err(WordLayoutError::Invalid("math size"));
    }
    if root.raw().starts_with("<m:") {
        reserve(f, root.raw().len(), 4)?;
        f.step(root.raw().len())?;
        weavon_scene_docx::Omml::new(root.raw()).map_err(|_| WordLayoutError::Invalid("OMML"))?;
    }
    row(root, size.0, shaper, 0, f)
}
fn constants(shaper: &dyn Shaper, em: i64) -> Result<MathConstants> {
    let c = shaper.math_constants(Sp(em));
    let lengths = [
        c.axis,
        c.numerator,
        c.denominator,
        c.rule,
        c.radical_gap,
        c.sup,
        c.sub,
        c.upper_gap,
        c.lower_gap,
        c.display_min,
    ];
    if lengths.iter().all(|v| (0..=MAX_LENGTH).contains(v)) {
        Ok(c)
    } else {
        Err(WordLayoutError::Invalid("MATH constant"))
    }
}
/// The number of structures that an equation can nest. A cell of a matrix counts as three.
const DEPTH: u8 = 64;

/// The size of a part of an equation, before the check of its range.
#[derive(Clone, Copy, Default)]
struct Extent {
    w: i64,
    a: i64,
    d: i64,
    italic: i64,
}
impl Extent {
    fn new(b: MathBox) -> Self {
        Self {
            w: b.width_sp.0,
            a: b.ascent_sp.0,
            d: b.descent_sp.0,
            italic: b.italic_corr_sp.0,
        }
    }
    fn height(self) -> i64 {
        self.a + self.d
    }
    /// The parts side by side.
    fn join(self, next: Self) -> Self {
        Self {
            w: self.w.saturating_add(next.w),
            a: self.a.max(next.a),
            d: self.d.max(next.d),
            italic: next.italic,
        }
    }
    fn finish(self, axis: i64) -> Result<MathBox> {
        if [self.w, self.a, self.d]
            .iter()
            .any(|v| !(0..=MAX_LENGTH).contains(v))
        {
            return Err(BudgetError::Overflow.into());
        }
        Ok(MathBox {
            width_sp: Sp(self.w),
            ascent_sp: Sp(self.a),
            descent_sp: Sp(self.d),
            italic_corr_sp: Sp(self.italic),
            axis_sp: Sp(axis),
        })
    }
}
/// The content of an element from left to right.
fn row(e: El<'_>, em: i64, shaper: &mut dyn Shaper, depth: u8, f: &mut Fuel) -> Result<MathBox> {
    if depth >= DEPTH {
        return Err(BudgetError::DepthExceeded.into());
    }
    nested(f, |f| {
        let c = constants(shaper, em)?;
        let mut out = Extent::default();
        for k in e.children() {
            f.step(1)?;
            if k.name().ends_with("Pr") || matches!(k.name(), "del" | "moveFrom") {
                continue;
            }
            out = out.join(Extent::new(structure(k, em, shaper, depth, f)?));
        }
        out.finish(c.axis)
    })
}
fn structure(
    e: El<'_>,
    em: i64,
    shaper: &mut dyn Shaper,
    depth: u8,
    f: &mut Fuel,
) -> Result<MathBox> {
    let c = constants(shaper, em)?;
    let props = e
        .children()
        .find(|k| k.name().ends_with("Pr"))
        .unwrap_or_default();
    let script = (em * c.script_percent.clamp(1, 100) / 100).max(1);
    let mut part = |name: &str, em: i64, f: &mut Fuel| -> Result<Extent> {
        let part = e.child(name);
        if !part.present() {
            return Ok(Extent::default());
        }
        row(part, em, shaper, depth + 1, f).map(Extent::new)
    };
    let out = match e.name() {
        "r" => return run(e, em, shaper, f),
        "m" => return matrix(e, em, shaper, depth, f),
        "eqArr" => {
            let mut out = Extent::default();
            let mut height = 0i64;
            for k in e.children().filter(|k| k.name() == "e") {
                f.step(1)?;
                let line = Extent::new(row(k, em, shaper, depth + 1, f)?);
                out.w = out.w.max(line.w);
                height = height.saturating_add(line.height() + em / 6);
            }
            out.a = (height / 2 + c.axis).min(height);
            out.d = height - out.a;
            out
        }
        "d" => delimiters(e, props, em, shaper, depth, f)?,
        "f" => {
            let (n, d) = (part("num", em, f)?, part("den", em, f)?);
            let kind = props.child("type").val();
            if matches!(kind, Some("lin" | "skw")) {
                let mut out = n.join(d);
                out.w += em / 3;
                if kind == Some("skw") {
                    out.a += c.sup;
                    out.d += c.sub;
                }
                out
            } else {
                let gap = if kind == Some("noBar") { 0 } else { c.rule * 2 };
                Extent {
                    w: n.w.max(d.w) + em / 6,
                    a: n.a + c.numerator.max(n.d + c.axis + gap),
                    d: d.d + c.denominator.max(d.a - c.axis + gap),
                    italic: 0,
                }
            }
        }
        "rad" => {
            let base = part("e", em, f)?;
            let degree = if props.child("degHide").on() {
                Extent::default()
            } else {
                part("deg", script, f)?
            };
            let a = base.a + c.radical_gap + c.rule;
            let raised = degree.height() + (a + base.d) * 3 / 5 - base.d;
            Extent {
                w: degree.w + base.w + em / 2,
                a: if degree.w > 0 { a.max(raised) } else { a },
                d: base.d,
                italic: 0,
            }
        }
        "sSup" | "sSub" | "sSubSup" | "sPre" => {
            let base = part("e", em, f)?;
            let (up, down) = (part("sup", script, f)?, part("sub", script, f)?);
            Extent {
                w: base.w + base.italic + up.w.max(down.w),
                a: if up.w > 0 {
                    base.a.max(up.a + c.sup)
                } else {
                    base.a
                },
                d: if down.w > 0 {
                    base.d.max(down.d + c.sub)
                } else {
                    base.d
                },
                italic: 0,
            }
        }
        "nary" => {
            let base = part("e", em, f)?;
            let mut limit = |name: &str, hide: &str, f: &mut Fuel| {
                if props.child(hide).on() {
                    Ok(Extent::default())
                } else {
                    part(name, script, f)
                }
            };
            let (up, down) = (limit("sup", "supHide", f)?, limit("sub", "subHide", f)?);
            let half = c.display_min.max(em) / 2;
            let sign = props.child("chr").val().unwrap_or("\u{222b}");
            let integral = sign.starts_with(|c| matches!(c, '\u{222b}'..='\u{2233}'));
            let stacked = match props.child("limLoc").val() {
                Some(place) => place != "subSup",
                None => !integral,
            };
            let limits = up.w.max(down.w);
            let room = |limit: Extent, gap: i64| match (limit.w > 0, stacked) {
                (false, _) => 0,
                (true, true) => gap + limit.height(),
                (true, false) => limit.height() / 2,
            };
            Extent {
                w: base.w + if stacked { em.max(limits) } else { em + limits },
                a: base.a.max(half + c.axis + room(up, c.upper_gap)),
                d: base.d.max(half - c.axis + room(down, c.lower_gap)),
                italic: 0,
            }
        }
        "limLow" | "limUpp" => {
            let (base, limit) = (part("e", em, f)?, part("lim", script, f)?);
            let mut out = Extent {
                w: base.w.max(limit.w),
                ..base
            };
            if e.name() == "limLow" {
                out.d += limit.height() + c.lower_gap;
            } else {
                out.a += limit.height() + c.upper_gap;
            }
            out
        }
        "func" => {
            let mut out = part("fName", em, f)?.join(part("e", em, f)?);
            out.w += em / 6;
            out
        }
        "phant" => {
            let mut out = part("e", em, f)?;
            for (key, side) in [
                ("zeroWid", &mut out.w),
                ("zeroAsc", &mut out.a),
                ("zeroDesc", &mut out.d),
            ] {
                if props.child(key).on() {
                    *side = 0;
                }
            }
            out
        }
        "groupChr" => {
            let mut out = part("e", em, f)?;
            if props.child("chr").val() != Some("") {
                if props.child("pos").val() == Some("top") {
                    out.a += em / 4 + c.upper_gap;
                } else {
                    out.d += em / 4 + c.lower_gap;
                }
            }
            out
        }
        "borderBox" => {
            let mut out = part("e", em, f)?;
            let side = |key| {
                if props.child(key).on() {
                    0
                } else {
                    c.rule + em / 10
                }
            };
            out.w += side("hideLeft") + side("hideRight");
            out.a += side("hideTop");
            out.d += side("hideBot");
            out
        }
        "bar" if props.child("pos").val() == Some("bot") => {
            let mut out = part("e", em, f)?;
            out.d += c.rule + c.lower_gap;
            out
        }
        "acc" | "bar" => {
            let mut out = part("e", em, f)?;
            out.a += c.rule + c.upper_gap;
            out
        }
        "box" => {
            let mut out = part("e", em, f)?;
            if props.child("opEmu").on() {
                out.w += em / 3;
            }
            out
        }
        _ => return row(e, em, shaper, depth + 1, f),
    };
    out.finish(c.axis)
}
fn run(e: El<'_>, em: i64, shaper: &mut dyn Shaper, f: &mut Fuel) -> Result<MathBox> {
    let axis = constants(shaper, em)?.axis;
    let props = e.child("rPr");
    let upright = if props.child("nor").on() { "p" } else { "i" };
    let sty = props.child("sty").val().unwrap_or(upright);
    let style = TextStyle {
        family: "Cambria Math",
        size: pts(em),
        bold: matches!(sty, "b" | "bi"),
        italic: matches!(sty, "i" | "bi"),
    };
    let bounds = shaper.line_box(&style, &Default::default(), false, f)?;
    let mut w = 0i64;
    for t in e.children().filter(|k| k.name() == "t") {
        let glyphs = shaper.shape_segment(&t.text(), &style, TextDirection::Ltr, None, f)?;
        f.step(glyphs.len())?;
        for g in glyphs.iter() {
            w = w
                .checked_add(g.x_advance_sp.0)
                .ok_or(BudgetError::Overflow)?;
        }
    }
    let out = Extent {
        w,
        a: sp(bounds.above),
        d: sp(bounds.below),
        italic: if style.italic { em / 16 } else { 0 },
    };
    out.finish(axis)
}
fn delimiters(
    e: El<'_>,
    props: El<'_>,
    em: i64,
    shaper: &mut dyn Shaper,
    depth: u8,
    f: &mut Fuel,
) -> Result<Extent> {
    let c = constants(shaper, em)?;
    let mut out = Extent::default();
    let mut count = 0i64;
    for k in e.children().filter(|k| k.name() == "e") {
        f.step(1)?;
        out = out.join(Extent::new(row(k, em, shaper, depth + 1, f)?));
        count += 1;
    }
    let shown = |key| i64::from(props.child(key).val() != Some(""));
    let marks = shown("begChr") + shown("endChr") + shown("sepChr") * (count - 1).max(0);
    if marks > 0 {
        let least = em / 2;
        let half = if props.child("grow").flag("val", true) {
            (out.a - c.axis).max(out.d + c.axis).max(least)
        } else {
            least
        };
        out.w = out.w.saturating_add((half / 3).saturating_mul(marks));
        out.a = out.a.max(half + c.axis);
        out.d = out.d.max(half - c.axis);
    }
    out.italic = 0;
    Ok(out)
}
fn matrix(e: El<'_>, em: i64, shaper: &mut dyn Shaper, depth: u8, f: &mut Fuel) -> Result<MathBox> {
    let axis = constants(shaper, em)?.axis;
    let mut columns = BoundedVec::<i64>::new();
    let mut height = 0i64;
    for line in e.children().filter(|k| k.name() == "mr") {
        f.step(1)?;
        let mut out = Extent::default();
        for (i, cell) in line.children().filter(|k| k.name() == "e").enumerate() {
            f.step(1)?;
            let cell = Extent::new(row(cell, em, shaper, depth + 3, f)?);
            out = out.join(cell);
            if i == columns.len() {
                columns.push(0, f)?;
            }
            columns[i] = columns[i].max(cell.w);
        }
        height = height.saturating_add(out.height() + em / 6);
    }
    let gaps = columns.len().saturating_sub(1) as i64;
    let start = gaps.saturating_mul(em / 2);
    let a = (height / 2 + axis).min(height);
    let out = Extent {
        w: columns.iter().fold(start, |w, col| w.saturating_add(*col)),
        a,
        d: height - a,
        italic: 0,
    };
    out.finish(axis)
}
