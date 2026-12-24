use std::sync::Arc;

use crate::scene::{
    ClipPath, Color, Fill, FillRule, GradientStop, GradientUnits, LinearGradient, Paint, PathSeg,
    Pattern, RadialGradient, SpreadMethod, Stroke, Transform,
};
use crate::svg_path::{obb_transform, parse_transform, transform_seg};
use crate::{VecResult, limit_err};

use super::css::Prop;
use super::dom::{Node, Tag};
use super::style::{
    PaintSpec, StyleState, apply_properties, parse_fraction, parse_length, parse_view_box,
};
use super::{
    CachedClip, MAX_GRADIENT_STOPS, MAX_PATTERN_ITEMS, MAX_PATTERN_NESTING, SvgParser,
    ViewportCacheKey,
};

impl<'a> SvgParser<'a> {
    fn resolve_paint(
        &mut self,
        spec: Option<PaintSpec<'a>>,
        current_color: Color,
        depth: usize,
    ) -> VecResult<Option<Paint>> {
        Ok(match spec {
            None => None,
            Some(PaintSpec::Color(c)) => Some(Paint::Solid(c)),
            Some(PaintSpec::CurrentColor) => Some(Paint::Solid(current_color)),
            Some(PaintSpec::Url(id, fallback)) => self
                .resolve_paint_server(id, depth)?
                .or(fallback.map(Paint::Solid)),
        })
    }

    pub(super) fn resolve_fill(
        &mut self,
        style: &StyleState<'a>,
        depth: usize,
    ) -> VecResult<Option<Fill>> {
        Ok(self
            .resolve_paint(style.fill, style.color, depth)?
            .map(|paint| Fill {
                paint,
                rule: style.fill_rule,
                opacity: style.fill_opacity,
            }))
    }

    pub(super) fn resolve_stroke(
        &mut self,
        style: &StyleState<'a>,
        depth: usize,
    ) -> VecResult<Option<Stroke>> {
        if !(style.stroke_width > 0.0 && style.stroke_width.is_finite()) {
            return Ok(None);
        }
        Ok(self
            .resolve_paint(style.stroke, style.color, depth)?
            .map(|paint| Stroke {
                paint,
                width: style.stroke_width,
                cap: style.stroke_linecap,
                join: style.stroke_linejoin,
                miter_limit: style.stroke_miterlimit,
                dash_array: style.stroke_dasharray.clone(),
                dash_offset: style.stroke_dashoffset,
                opacity: style.stroke_opacity,
            }))
    }

    fn viewport_cache_key(&self, node: &Node<'_>) -> ViewportCacheKey {
        (
            node.id,
            self.viewport_w.to_bits(),
            self.viewport_h.to_bits(),
        )
    }

    /// Resolves `url(#id)` to a gradient or a pattern. A missing server, or
    /// a pattern that refers to itself through its content, gives `None`.
    fn resolve_paint_server(&mut self, id: &str, depth: usize) -> VecResult<Option<Paint>> {
        let Some(node) = self.by_id(id) else {
            return Ok(None);
        };
        let key = self.viewport_cache_key(node);
        if let Some((_, cached, items)) = self.paint_cache.iter().find(|(k, ..)| *k == key) {
            let (paint, items) = (cached.clone(), *items);
            return Ok(self.count_pattern_items(paint, items));
        }
        let (paint, items) = if !node.is(Tag::Pattern) {
            (self.resolve_gradient(node), 0)
        } else if self.pattern_stack.contains(&node.id) {
            return Ok(None);
        } else if self.pattern_stack.len() >= MAX_PATTERN_NESTING {
            self.note_unsupported(
                "pattern",
                &weavon_ast::join_text!(
                    "patterns nested more than ",
                    MAX_PATTERN_NESTING,
                    " levels deep are not drawn"
                ),
            );
            return Ok(None);
        } else {
            self.pattern_stack.push(node.id);
            let outer = std::mem::take(&mut self.pattern_items);
            let paint = self.resolve_pattern(node, depth);
            let nested = std::mem::replace(&mut self.pattern_items, outer);
            self.pattern_stack.pop();
            let paint = paint?;
            let own = match &paint {
                Some(Paint::Pattern(pattern)) => pattern.items.len(),
                _ => 0,
            };
            (paint, own + nested)
        };
        self.paint_cache.push((key, paint.clone(), items));
        Ok(self.count_pattern_items(paint, items))
    }

    fn count_pattern_items(&mut self, paint: Option<Paint>, items: usize) -> Option<Paint> {
        let total = self.pattern_items + items;
        if total > MAX_PATTERN_ITEMS {
            self.note_unsupported(
                "pattern",
                &weavon_ast::join_text!(
                    "patterns that paint more than ",
                    MAX_PATTERN_ITEMS,
                    " shapes in total are not drawn"
                ),
            );
            return None;
        }
        self.pattern_items = total;
        paint
    }

    /// Returns `node` and the paint servers that it inherits from through
    /// `href`, nearest first, without cycles.
    fn href_chain(&self, node: &'a Node<'a>) -> Vec<&'a Node<'a>> {
        let mut chain: Vec<&'a Node<'a>> = Vec::new();
        let mut next = Some(node);
        while let Some(node) = next {
            if chain.len() >= 16 || chain.iter().any(|known| known.id == node.id) {
                break;
            }
            chain.push(node);
            next = node.href_id().and_then(|id| self.by_id(id));
        }
        chain
    }

    fn resolve_pattern(&mut self, node: &'a Node<'a>, depth: usize) -> VecResult<Option<Paint>> {
        let chain = self.href_chain(node);
        let attr = |name| chain_attr(&chain, name);
        let units = units_or(attr("patternUnits"), GradientUnits::ObjectBoundingBox);
        let content_units = units_or(attr("patternContentUnits"), GradientUnits::UserSpaceOnUse);
        let length = |name, reference| {
            attr(name)
                .and_then(|raw| server_length(raw, units, reference))
                .unwrap_or(0.0)
        };
        let tile = [
            length("x", self.viewport_w),
            length("y", self.viewport_h),
            length("width", self.viewport_w),
            length("height", self.viewport_h),
        ];
        let transform = attr("patternTransform")
            .map(parse_transform)
            .unwrap_or_default();
        let view_box = attr("viewBox").and_then(parse_view_box);
        let content = chain
            .iter()
            .find(|node| self.elements(node).next().is_some());
        let mut items = Vec::new();
        if let Some(content) = content
            && tile[2] > 0.0
            && tile[3] > 0.0
        {
            let style = apply_properties(&StyleState::default(), &self.collect_properties(content));
            let ancestors = std::mem::take(&mut self.ancestors);
            let res =
                self.visit_children(content, &style, Transform::identity(), depth, &mut items);
            self.ancestors = ancestors;
            res?;
        }
        if items.is_empty() {
            return Ok(Some(Paint::Solid(Color::TRANSPARENT)));
        }
        Ok(Some(Paint::Pattern(Pattern {
            tile,
            units,
            content_units,
            view_box,
            transform,
            items: Arc::from(items),
        })))
    }

    fn resolve_gradient(&self, node: &'a Node<'a>) -> Option<Paint> {
        let is_linear = node.is(Tag::LinearGradient);
        if !is_linear && !node.is(Tag::RadialGradient) {
            return None;
        }

        let chain = self.href_chain(node);
        let attr_chain = |name: &str| chain_attr(&chain, name);

        let units = units_or(
            attr_chain("gradientUnits"),
            GradientUnits::ObjectBoundingBox,
        );
        let spread = match attr_chain("spreadMethod") {
            Some(v) if v.eq_ignore_ascii_case("reflect") => SpreadMethod::Reflect,
            Some(v) if v.eq_ignore_ascii_case("repeat") => SpreadMethod::Repeat,
            _ => SpreadMethod::Pad,
        };
        let transform = attr_chain("gradientTransform")
            .map(parse_transform)
            .unwrap_or_default();

        // First gradient in the chain that has `<stop>` children provides stops.
        let mut stops = Vec::new();
        let mut previous_offset = 0.0;
        for gradient in &chain {
            let children = self.elements(gradient);
            for stop in children
                .filter(|child| child.is(Tag::Stop))
                .take(MAX_GRADIENT_STOPS)
            {
                let props = self.collect_properties(stop);
                let fraction = |prop| props.get(prop).and_then(parse_fraction);
                let offset = fraction(Prop::Offset)
                    .unwrap_or(0.0)
                    .clamp(previous_offset, 1.0);
                previous_offset = offset;
                let color = props.get(Prop::StopColor).and_then(Color::parse);
                let opacity = fraction(Prop::StopOpacity).unwrap_or(1.0);
                stops.push(GradientStop {
                    offset,
                    color: color.unwrap_or(Color::BLACK).with_opacity(opacity),
                });
            }
            if !stops.is_empty() {
                break;
            }
        }

        let grad_coord = |name: &str, default_val: f64, ref_len: f64| -> f64 {
            match attr_chain(name) {
                Some(raw) => server_length(raw, units, ref_len).unwrap_or(default_val),
                None => match units {
                    GradientUnits::ObjectBoundingBox => default_val,
                    GradientUnits::UserSpaceOnUse => default_val * ref_len,
                },
            }
        };

        if is_linear {
            Some(Paint::LinearGradient(LinearGradient {
                x1: grad_coord("x1", 0.0, self.viewport_w),
                y1: grad_coord("y1", 0.0, self.viewport_h),
                x2: grad_coord("x2", 1.0, self.viewport_w),
                y2: grad_coord("y2", 0.0, self.viewport_h),
                units,
                spread,
                transform,
                stops,
            }))
        } else {
            let ref_r = (self.viewport_w * self.viewport_w + self.viewport_h * self.viewport_h)
                .sqrt()
                / std::f64::consts::SQRT_2;
            let cx = grad_coord("cx", 0.5, self.viewport_w);
            let cy = grad_coord("cy", 0.5, self.viewport_h);
            let r = grad_coord("r", 0.5, ref_r).max(0.0);
            let fx = attr_chain("fx")
                .map(|_| grad_coord("fx", 0.5, self.viewport_w))
                .unwrap_or(cx);
            let fy = attr_chain("fy")
                .map(|_| grad_coord("fy", 0.5, self.viewport_h))
                .unwrap_or(cy);
            Some(Paint::RadialGradient(RadialGradient {
                cx,
                cy,
                r,
                fx,
                fy,
                units,
                spread,
                transform,
                stops,
            }))
        }
    }

    pub(super) fn resolve_clip_path(&mut self, id: &str, depth: usize) -> VecResult<CachedClip> {
        let Some(node) = self.by_id(id) else {
            return Ok(None);
        };
        let key = self.viewport_cache_key(node);
        if let Some((_, cached)) = self.clip_cache.iter().find(|(k, _)| *k == key) {
            return Ok(cached.clone());
        }
        if !node.is(Tag::ClipPath) {
            self.clip_cache.push((key, None));
            return Ok(None);
        }
        let clip_xform = node.transform("transform");
        let is_obb = units_or(node.attr("clipPathUnits"), GradientUnits::UserSpaceOnUse)
            == GradientUnits::ObjectBoundingBox;
        let mut paths = Vec::new();
        for child in self.elements(node) {
            self.collect_clip_shapes(child, Transform::identity(), depth + 1, &mut paths)?;
        }
        let resolved = if paths.is_empty() {
            None
        } else {
            let shared: Arc<[(Vec<PathSeg>, FillRule)]> = Arc::from(paths);
            Some((shared, clip_xform, is_obb))
        };
        self.clip_cache.push((key, resolved.clone()));
        Ok(resolved)
    }

    pub(super) fn resolve_obb_clip(
        &mut self,
        id: &str,
        bounds: Option<[f64; 4]>,
        item_xform: Transform,
        depth: usize,
    ) -> VecResult<Option<ClipPath>> {
        if bounds.is_none() {
            return Ok(None);
        }
        let Some((paths, clip_xform, _)) = self.resolve_clip_path(id, depth)? else {
            return Ok(None);
        };
        let obb = obb_transform(GradientUnits::ObjectBoundingBox, bounds);
        Ok(Some(ClipPath {
            paths,
            transform: item_xform.multiply(obb).multiply(clip_xform),
        }))
    }

    fn collect_clip_shapes(
        &mut self,
        node: &'a Node<'a>,
        parent_xform: Transform,
        depth: usize,
        out: &mut Vec<(Vec<PathSeg>, FillRule)>,
    ) -> VecResult<()> {
        if depth > self.limits.max_depth {
            return Err(limit_err("max_depth"));
        }
        let xform = parent_xform.multiply(node.transform("transform"));
        if node.tag.is_some_and(Tag::is_shape) {
            let clip_rule = self.collect_properties(node).get(Prop::ClipRule);
            let clip_rule = match clip_rule {
                Some(rule) if rule.eq_ignore_ascii_case("evenodd") => FillRule::EvenOdd,
                _ => FillRule::NonZero,
            };
            let mut segs = self.extract_shape_path(node, 16.0)?;
            if !segs.is_empty() {
                if !xform.is_identity() {
                    for seg in &mut segs {
                        *seg = transform_seg(*seg, xform);
                    }
                }
                out.push((segs, clip_rule));
            }
        } else if node.is(Tag::Use)
            && let Some(target) = node.href_id().and_then(|id| self.by_id(id))
            && !self.use_stack.contains(&target.id)
        {
            self.charge_use()?;
            self.use_stack.push(target.id);
            let res = self.collect_clip_shapes(target, xform, depth + 1, out);
            self.use_stack.pop();
            res?;
        }
        Ok(())
    }
}

/// Returns the attribute of the nearest element that has it.
fn chain_attr<'a>(chain: &[&Node<'a>], name: &str) -> Option<&'a str> {
    chain.iter().find_map(|node| node.attr(name))
}

pub(super) fn units_or(attr: Option<&str>, default: GradientUnits) -> GradientUnits {
    match attr {
        Some(v) if v.eq_ignore_ascii_case("userSpaceOnUse") => GradientUnits::UserSpaceOnUse,
        Some(v) if v.eq_ignore_ascii_case("objectBoundingBox") => GradientUnits::ObjectBoundingBox,
        _ => default,
    }
}

/// Parses a coordinate of a gradient or a pattern in `units`.
pub(super) fn server_length(raw: &str, units: GradientUnits, reference: f64) -> Option<f64> {
    match units {
        GradientUnits::ObjectBoundingBox => parse_fraction(raw),
        GradientUnits::UserSpaceOnUse => parse_length(raw, reference, 16.0),
    }
}
