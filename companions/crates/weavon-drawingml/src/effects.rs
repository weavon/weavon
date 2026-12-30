use crate::{
    Angle60k, Color, EvaluatedDrawing, Fuel, Result, ThemePalette,
    units::{LIMIT, Rect, round, union},
    xml::Node,
};
use core::ops::Range;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectKind {
    OuterShadow,
    InnerShadow,
    Glow,
    SoftEdge,
}
#[derive(Debug, PartialEq, Eq)]
pub struct PaintItem {
    pub kind: EffectKind,
    pub path_range: Range<usize>,
    pub radius: i64,
    pub offset: (i64, i64),
    pub color: Option<Color>,
    pub bounds_emu: Rect,
}
pub(crate) fn apply(
    props: Node<'_>,
    first: usize,
    bounds: Rect,
    theme: &ThemePalette,
    out: &mut EvaluatedDrawing,
    f: &mut Fuel,
) -> Result<Rect> {
    let mut total = bounds;
    let [x, y, w, h] = bounds;
    let Some(list) = props
        .child("effectLst")
        .or_else(|| props.child("effectDag"))
    else {
        return Ok(total);
    };
    for e in list.all() {
        f.step(1)?;
        let kind = match e.name() {
            "outerShdw" => EffectKind::OuterShadow,
            "innerShdw" => EffectKind::InnerShadow,
            "glow" => EffectKind::Glow,
            "softEdge" => EffectKind::SoftEdge,
            _ => continue,
        };
        let radius = e.int("rad", e.int("blurRad", 0)).clamp(0, LIMIT);
        let (s, c) = Angle60k::new(e.int("dir", 0)).sin_cos();
        let distance = e.int("dist", 0).clamp(0, LIMIT) as f64;
        let offset = (round(distance * c), round(distance * s));
        let rect = if kind == EffectKind::InnerShadow {
            bounds
        } else {
            [
                x + offset.0 - radius,
                y + offset.1 - radius,
                w + 2 * radius,
                h + 2 * radius,
            ]
        };
        total = union(total, rect);
        out.effects.push(
            PaintItem {
                kind,
                path_range: first..out.paths.len(),
                radius,
                offset,
                color: theme.paint(e, f)?,
                bounds_emu: rect,
            },
            f,
        )?;
    }
    Ok(total)
}
