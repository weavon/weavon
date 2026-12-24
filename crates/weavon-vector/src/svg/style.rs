use std::sync::Arc;

use crate::scene::{ClipPath, Color, FillRule, LineCap, LineJoin, TextAnchor};
use crate::svg_path::Cursor;

use super::css::{Prop, Props};

/// Inherited SVG presentation state during traversal.
#[derive(Clone)]
pub(super) struct StyleState<'a> {
    pub(super) color: Color,
    pub(super) fill: Option<PaintSpec<'a>>,
    pub(super) fill_opacity: f64,
    pub(super) fill_rule: FillRule,
    pub(super) stroke: Option<PaintSpec<'a>>,
    pub(super) stroke_width: f64,
    pub(super) stroke_opacity: f64,
    pub(super) stroke_linecap: LineCap,
    pub(super) stroke_linejoin: LineJoin,
    pub(super) stroke_miterlimit: f64,
    pub(super) stroke_dasharray: Vec<f64>,
    pub(super) stroke_dashoffset: f64,
    pub(super) opacity: f64,
    pub(super) font_family: &'a str,
    pub(super) font_size: f64,
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) text_anchor: TextAnchor,
    pub(super) dominant_baseline: BaselineAlign,
    pub(super) baseline_shift: f64,
    pub(super) preserve_space: bool,
    pub(super) visible: bool,
    pub(super) clip: Option<Arc<[ClipPath]>>,
}

#[derive(Clone, Copy)]
pub(super) enum BaselineAlign {
    Auto,
    Central,
    Hanging,
    TextAfterEdge,
}

#[derive(Clone, Copy)]
pub(super) enum PaintSpec<'a> {
    Color(Color),
    CurrentColor,
    Url(&'a str, Option<Color>),
}

/// The font size that the SVG initial value gives to `em` and `ex` units.
pub(super) const ROOT_FONT_SIZE: f64 = 16.0;

impl Default for StyleState<'_> {
    fn default() -> Self {
        Self {
            color: Color::BLACK,
            fill: Some(PaintSpec::Color(Color::BLACK)),
            fill_opacity: 1.0,
            fill_rule: FillRule::NonZero,
            stroke: None,
            stroke_width: 1.0,
            stroke_opacity: 1.0,
            stroke_linecap: LineCap::Butt,
            stroke_linejoin: LineJoin::Miter,
            stroke_miterlimit: 4.0,
            stroke_dasharray: Vec::new(),
            stroke_dashoffset: 0.0,
            opacity: 1.0,
            font_family: "sans-serif",
            font_size: ROOT_FONT_SIZE,
            bold: false,
            italic: false,
            text_anchor: TextAnchor::Start,
            dominant_baseline: BaselineAlign::Auto,
            baseline_shift: 0.0,
            preserve_space: false,
            visible: true,
            clip: None,
        }
    }
}

pub(super) fn apply_properties<'a>(parent: &StyleState<'a>, props: &Props<'a>) -> StyleState<'a> {
    let mut s = parent.clone();
    let word = &mut String::new();
    let value = |prop| props.get(prop);
    let fraction = |prop| Some(parse_fraction(value(prop)?)?.clamp(0.0, 1.0));

    if let Some(c) = value(Prop::Color).and_then(Color::parse) {
        s.color = c;
    }
    if let Some(v) = value(Prop::FontFamily)
        && !v.is_empty()
    {
        s.font_family = v;
    }
    if let Some(v) = value(Prop::FontSize)
        && let Some(sz) = parse_length(v, parent.font_size, parent.font_size)
        && sz > 0.0
    {
        s.font_size = sz;
    }
    if value(Prop::FontWeight).is_some() {
        s.bold = match props.keyword(Prop::FontWeight, word) {
            "bold" | "bolder" => true,
            weight => weight.parse::<u32>().is_ok_and(|w| w >= 600),
        };
    }
    if value(Prop::FontStyle).is_some() {
        s.italic = matches!(props.keyword(Prop::FontStyle, word), "italic" | "oblique");
    }
    weavon_ast::match_name! { props.keyword(Prop::TextAnchor, word),
        "start" => s.text_anchor = TextAnchor::Start,
        "middle" => s.text_anchor = TextAnchor::Middle,
        "end" => s.text_anchor = TextAnchor::End,
        _ => {}
    }
    weavon_ast::match_name! { props.keyword(Prop::DominantBaseline, word),
        "central" | "middle" | "mathematical" => s.dominant_baseline = BaselineAlign::Central,
        "hanging" | "text-before-edge" => s.dominant_baseline = BaselineAlign::Hanging,
        "text-after-edge" | "ideographic" => s.dominant_baseline = BaselineAlign::TextAfterEdge,
        "auto" | "alphabetic" | "baseline" => s.dominant_baseline = BaselineAlign::Auto,
        _ => {}
    }
    weavon_ast::match_name! { props.keyword(Prop::BaselineShift, word),
        "baseline" => s.baseline_shift = 0.0,
        "sub" => s.baseline_shift += s.font_size * 0.28,
        "super" => s.baseline_shift += -s.font_size * 0.4,
        shift => {
            if let Some(len) = parse_length(shift, s.font_size, s.font_size) {
                s.baseline_shift += -len;
            }
        }
    }
    match props.keyword(Prop::XmlSpace, word) {
        "preserve" => s.preserve_space = true,
        "default" => s.preserve_space = false,
        _ => {}
    }
    weavon_ast::match_name! { props.keyword(Prop::WhiteSpace, word),
        "pre" | "pre-wrap" | "break-spaces" => s.preserve_space = true,
        "normal" | "nowrap" => s.preserve_space = false,
        _ => {}
    }
    weavon_ast::match_name! { props.keyword(Prop::Visibility, word),
        "hidden" | "collapse" => s.visible = false,
        "visible" => s.visible = true,
        _ => {}
    }
    if let Some(v) = value(Prop::Fill) {
        s.fill = parse_paint_spec(v);
    }
    if let Some(opacity) = fraction(Prop::FillOpacity) {
        s.fill_opacity = opacity;
    }
    match props.keyword(Prop::FillRule, word) {
        "evenodd" => s.fill_rule = FillRule::EvenOdd,
        "nonzero" => s.fill_rule = FillRule::NonZero,
        _ => {}
    }
    if let Some(v) = value(Prop::Stroke) {
        s.stroke = parse_paint_spec(v);
    }
    let stroke_length = |prop| parse_length(value(prop)?, 100.0, s.font_size);
    if let Some(width) = stroke_length(Prop::StrokeWidth)
        && width >= 0.0
    {
        s.stroke_width = width;
    }
    if let Some(offset) = stroke_length(Prop::StrokeDashoffset) {
        s.stroke_dashoffset = offset;
    }
    if let Some(opacity) = fraction(Prop::StrokeOpacity) {
        s.stroke_opacity = opacity;
    }
    weavon_ast::match_name! { props.keyword(Prop::StrokeLinecap, word),
        "butt" => s.stroke_linecap = LineCap::Butt,
        "round" => s.stroke_linecap = LineCap::Round,
        "square" => s.stroke_linecap = LineCap::Square,
        _ => {}
    }
    weavon_ast::match_name! { props.keyword(Prop::StrokeLinejoin, word),
        "miter" => s.stroke_linejoin = LineJoin::Miter,
        "round" => s.stroke_linejoin = LineJoin::Round,
        "bevel" => s.stroke_linejoin = LineJoin::Bevel,
        _ => {}
    }
    if let Some(v) = value(Prop::StrokeMiterlimit)
        && let Ok(ml) = v.parse::<f64>()
        && ml.is_finite()
        && ml >= 1.0
    {
        s.stroke_miterlimit = ml;
    }
    if let Some(dashes) = value(Prop::StrokeDasharray).and_then(parse_dashes) {
        s.stroke_dasharray = dashes;
    }
    if let Some(opacity) = fraction(Prop::Opacity) {
        s.opacity = (parent.opacity * opacity).clamp(0.0, 1.0);
    }
    s
}

/// Returns no dashes for `none` and for a list with a negative number, and
/// `None` for a list that keeps the inherited dashes.
fn parse_dashes(raw: &str) -> Option<Vec<f64>> {
    if raw.eq_ignore_ascii_case("none") {
        return Some(Vec::new());
    }
    let mut cur = Cursor::new(raw);
    let mut dashes = Vec::new();
    while dashes.len() < 128
        && let Some(d) = cur.next_number()
    {
        if d < 0.0 {
            return Some(Vec::new());
        }
        dashes.push(d);
    }
    (dashes.iter().sum::<f64>() > 0.0).then_some(dashes)
}

fn parse_paint_spec(raw: &str) -> Option<PaintSpec<'_>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return None;
    }
    if trimmed.eq_ignore_ascii_case("currentcolor") {
        return Some(PaintSpec::CurrentColor);
    }
    if let Some(id) = extract_url_id(trimmed) {
        let fallback = trimmed
            .find(')')
            .and_then(|idx| trimmed.get(idx + 1..))
            .and_then(Color::parse);
        return Some(PaintSpec::Url(id, fallback));
    }
    Color::parse(trimmed).map(PaintSpec::Color)
}

pub(super) fn extract_url_id(raw: &str) -> Option<&str> {
    let (prefix, after) = raw.trim().split_once('(')?;
    if !prefix.trim().eq_ignore_ascii_case("url") {
        return None;
    }
    let (inner, _) = after.split_once(')')?;
    let inner = inner.trim().trim_matches(|c| c == '\'' || c == '"');
    inner.strip_prefix('#')
}

pub(super) fn parse_view_box(raw: &str) -> Option<[f64; 4]> {
    let mut cur = Cursor::new(raw);
    let x = cur.next_number()?;
    let y = cur.next_number()?;
    let w = cur.next_number()?;
    let h = cur.next_number()?;
    (w > 0.0 && h > 0.0).then_some([x, y, w, h])
}

pub(super) fn parse_first_length(raw: &str, ref_len: f64, font_size: f64) -> Option<f64> {
    let first = raw
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .find(|s| !s.is_empty())?;
    parse_length(first, ref_len, font_size)
}

pub(super) fn parse_length(raw: &str, ref_len: f64, font_size: f64) -> Option<f64> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(s) = t.strip_suffix('%') {
        let val: f64 = s.trim().parse().ok()?;
        let out = (val / 100.0) * ref_len;
        return out.is_finite().then_some(out);
    }
    let (num_str, factor) = match t.len().checked_sub(2).and_then(|i| t.split_at_checked(i)) {
        Some((s, "px")) => (s, 1.0),
        Some((s, "pt")) => (s, 96.0 / 72.0),
        Some((s, "pc")) => (s, 16.0),
        Some((s, "in")) => (s, 96.0),
        Some((s, "cm")) => (s, 96.0 / 2.54),
        Some((s, "mm")) => (s, 96.0 / 25.4),
        Some((s, "em")) => (s, font_size),
        Some((s, "ex")) => (s, font_size * 0.5),
        _ => (t, 1.0),
    };
    let val: f64 = num_str.trim().parse().ok()?;
    let out = val * factor;
    out.is_finite().then_some(out)
}

pub(super) fn parse_fraction(raw: &str) -> Option<f64> {
    let t = raw.trim();
    let val = if let Some(pct) = t.strip_suffix('%') {
        pct.trim().parse::<f64>().ok()? / 100.0
    } else {
        t.parse::<f64>().ok()?
    };
    val.is_finite().then_some(val)
}
