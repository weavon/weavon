use std::sync::Arc;

use crate::VecResult;
use crate::scene::{
    ClipPath, Color, Fill, FillRule, GradientStop, GradientUnits, LinearGradient, Paint, PathSeg,
    Pattern, RadialGradient, SpreadMethod, Stroke, Transform,
};
use crate::svg_path::{obb_transform, parse_transform, path_bounds, transform_seg};

use super::style::{
    PaintSpec, StyleState, apply_properties, parse_fraction, parse_length, parse_view_box,
};
use super::{
    CachedClip, Child, MAX_GRADIENT_STOPS, MAX_PATTERN_ITEMS, MAX_PATTERN_NESTING, Node, SvgParser,
    ViewportCacheKey, limit_err,
};

impl SvgParser<'_> {
    fn resolve_paint(
        &mut self,
        spec: &PaintSpec,
        current_color: Color,
        depth: usize,
    ) -> VecResult<Option<Paint>> {
        Ok(match spec {
            PaintSpec::Color(c) => Some(Paint::Solid(*c)),
            PaintSpec::CurrentColor => Some(Paint::Solid(current_color)),
            PaintSpec::Url(id, fallback) => self
                .resolve_paint_server(id, depth)?
                .or(fallback.map(Paint::Solid)),
        })
    }

    pub(super) fn resolve_fill(
        &mut self,
        style: &StyleState,
        depth: usize,
    ) -> VecResult<Option<Fill>> {
        let Some(spec) = &style.fill else {
            return Ok(None);
        };
        Ok(self
            .resolve_paint(spec, style.color, depth)?
            .map(|paint| Fill {
                paint,
                rule: style.fill_rule,
                opacity: style.fill_opacity,
            }))
    }

    pub(super) fn resolve_stroke(
        &mut self,
        style: &StyleState,
        depth: usize,
    ) -> VecResult<Option<Stroke>> {
        if !(style.stroke_width > 0.0 && style.stroke_width.is_finite()) {
            return Ok(None);
        }
        let Some(spec) = &style.stroke else {
            return Ok(None);
        };
        Ok(self
            .resolve_paint(spec, style.color, depth)?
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

    fn viewport_cache_key(&self, node_id: usize) -> ViewportCacheKey {
        (
            node_id,
            self.viewport_w.to_bits(),
            self.viewport_h.to_bits(),
        )
    }

    /// Resolves `url(#id)` to a gradient or a pattern. A missing server, or
    /// a pattern that refers to itself through its content, gives `None`.
    fn resolve_paint_server(&mut self, id: &str, depth: usize) -> VecResult<Option<Paint>> {
        let Some(&node_id) = self.ids.get(id) else {
            return Ok(None);
        };
        let key = self.viewport_cache_key(node_id);
        if let Some((_, cached, items)) = self.paint_cache.iter().find(|(k, ..)| *k == key) {
            let (paint, items) = (cached.clone(), *items);
            return Ok(self.count_pattern_items(paint, items));
        }
        let is_pattern = self.nodes.get(node_id).is_some_and(|n| n.tag == "pattern");
        let (paint, items) = if !is_pattern {
            (self.resolve_gradient(node_id), 0)
        } else if self.pattern_stack.contains(&node_id) {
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
            self.pattern_stack.push(node_id);
            let outer = std::mem::take(&mut self.pattern_items);
            let paint = self.resolve_pattern(node_id, depth);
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

    /// Adds the `items` of one use of `paint` to the total. Returns `None`
    /// when the total is more than [`MAX_PATTERN_ITEMS`].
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

    /// Returns `node_id` and the paint servers that it inherits from through
    /// `href`, nearest first, without cycles.
    fn href_chain(&self, node_id: usize) -> Vec<usize> {
        let mut chain = Vec::new();
        let mut cur = Some(node_id);
        while let Some(cid) = cur {
            if chain.contains(&cid) || chain.len() >= 16 {
                break;
            }
            chain.push(cid);
            cur = self
                .nodes
                .get(cid)
                .and_then(Node::href_id)
                .and_then(|id| self.ids.get(id).copied());
        }
        chain
    }

    fn chain_attr<'s>(&'s self, chain: &[usize], name: &str) -> Option<&'s str> {
        chain
            .iter()
            .find_map(|&cid| self.nodes.get(cid)?.attr(name))
    }

    fn resolve_pattern(&mut self, node_id: usize, depth: usize) -> VecResult<Option<Paint>> {
        let chain = self.href_chain(node_id);
        let attr = |name| self.chain_attr(&chain, name);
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
            .copied()
            .find(|&cid| !self.element_children(cid).is_empty());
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

    fn resolve_gradient(&self, node_id: usize) -> Option<Paint> {
        let node = self.nodes.get(node_id)?;
        let is_linear = node.tag == "lineargradient";
        if !is_linear && node.tag != "radialgradient" {
            return None;
        }

        let chain = self.href_chain(node_id);
        let attr_chain = |name: &str| self.chain_attr(&chain, name);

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
        for &cid in &chain {
            let Some(gnode) = self.nodes.get(cid) else {
                continue;
            };
            for child in &gnode.children {
                let Child::Element(sid) = *child else {
                    continue;
                };
                let Some(snode) = self.nodes.get(sid) else {
                    continue;
                };
                if snode.tag != "stop" {
                    continue;
                }
                if stops.len() >= MAX_GRADIENT_STOPS {
                    break;
                }
                let sprops = self.collect_properties(sid);
                let offset = sprops
                    .get("offset")
                    .and_then(|v| parse_fraction(v))
                    .unwrap_or(0.0)
                    .clamp(previous_offset, 1.0);
                previous_offset = offset;
                let color = sprops
                    .get("stop-color")
                    .and_then(|v| Color::parse(v))
                    .unwrap_or(Color::BLACK);
                let stop_opacity = sprops
                    .get("stop-opacity")
                    .and_then(|v| parse_fraction(v))
                    .unwrap_or(1.0);
                stops.push(GradientStop {
                    offset,
                    color: color.with_opacity(stop_opacity),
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
        let Some(&node_id) = self.ids.get(id) else {
            return Ok(None);
        };
        let key = self.viewport_cache_key(node_id);
        if let Some((_, cached)) = self.clip_cache.iter().find(|(k, _)| *k == key) {
            return Ok(cached.clone());
        }
        let Some(node) = self.nodes.get(node_id).filter(|n| n.tag == "clippath") else {
            self.clip_cache.push((key, None));
            return Ok(None);
        };
        let clip_xform = node.transform("transform");
        let is_obb = units_or(node.attr("clipPathUnits"), GradientUnits::UserSpaceOnUse)
            == GradientUnits::ObjectBoundingBox;
        let mut paths = Vec::new();
        for cid in self.element_children(node_id) {
            self.collect_clip_shapes(cid, Transform::identity(), depth + 1, &mut paths)?;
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
        segs: &[PathSeg],
        item_xform: Transform,
        depth: usize,
    ) -> VecResult<Option<ClipPath>> {
        let Some(bounds) = path_bounds(segs) else {
            return Ok(None);
        };
        let Some((paths, clip_xform, _)) = self.resolve_clip_path(id, depth)? else {
            return Ok(None);
        };
        let obb = obb_transform(GradientUnits::ObjectBoundingBox, Some(bounds));
        Ok(Some(ClipPath {
            paths,
            transform: item_xform.multiply(obb).multiply(clip_xform),
        }))
    }

    fn collect_clip_shapes(
        &mut self,
        node_id: usize,
        parent_xform: Transform,
        depth: usize,
        out: &mut Vec<(Vec<PathSeg>, FillRule)>,
    ) -> VecResult<()> {
        if depth > self.limits.max_depth {
            return Err(limit_err("max_depth"));
        }
        let (tag, local_xform, clip_rule, target) = {
            let Some(node) = self.nodes.get(node_id) else {
                return Ok(());
            };
            let props = self.collect_properties(node_id);
            let rule = match props.get("clip-rule").map(String::as_str) {
                Some(r) if r.eq_ignore_ascii_case("evenodd") => FillRule::EvenOdd,
                _ => FillRule::NonZero,
            };
            (
                node.tag.clone(),
                node.transform("transform"),
                rule,
                node.href_id().and_then(|id| self.ids.get(id).copied()),
            )
        };
        let xform = parent_xform.multiply(local_xform);
        weavon_ast::match_name! { tag.as_str(),
            "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "path" => {
                let mut segs = self.extract_shape_path(node_id, 16.0)?;
                if !segs.is_empty() {
                    if !xform.is_identity() {
                        for seg in &mut segs {
                            *seg = transform_seg(*seg, xform);
                        }
                    }
                    out.push((segs, clip_rule));
                }
            },
            "use" => {
                if let Some(tid) = target
                    && !self.use_stack.contains(&tid)
                {
                    self.charge_use()?;
                    self.use_stack.push(tid);
                    let res = self.collect_clip_shapes(tid, xform, depth + 1, out);
                    self.use_stack.pop();
                    res?;
                }
            },
            _ => {}
        }
        Ok(())
    }
}

fn units_or(attr: Option<&str>, default: GradientUnits) -> GradientUnits {
    match attr {
        Some(v) if v.eq_ignore_ascii_case("userSpaceOnUse") => GradientUnits::UserSpaceOnUse,
        Some(v) if v.eq_ignore_ascii_case("objectBoundingBox") => GradientUnits::ObjectBoundingBox,
        _ => default,
    }
}

/// Parses a coordinate of a gradient or a pattern in `units`.
fn server_length(raw: &str, units: GradientUnits, reference: f64) -> Option<f64> {
    match units {
        GradientUnits::ObjectBoundingBox => parse_fraction(raw),
        GradientUnits::UserSpaceOnUse => parse_length(raw, reference, 16.0),
    }
}
