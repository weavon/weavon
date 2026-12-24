//! Pure-Rust SVG subset parser built on `weavon-tagsoup`.

use weavon_ast::sort::SortCold;

use std::sync::Arc;

use weavon_tagsoup::tokenize_borrowed;

/// Global upper bound on emitted [`Item`]s in a parsed [`Scene`].
pub const MAX_SCENE_ITEMS: usize = 50_000;

/// Maximum number of `<stop>` entries retained for a single SVG gradient.
pub const MAX_GRADIENT_STOPS: usize = 256;

/// Maximum number of patterns that paint inside the tile of another pattern.
const MAX_PATTERN_NESTING: usize = 8;

const MAX_PATTERN_ITEMS: usize = 500_000;

/// Upper bound on total text bytes emitted across all [`TextItem`]s in a [`Scene`].
const MAX_SCENE_TEXT_BYTES: usize = 4 * 1024 * 1024;

use crate::scene::{ClipPath, FillRule, Item, Paint, PathSeg, Scene, Transform, fit_view_box};
use crate::svg_path::path_bounds;
use crate::{BoxVecErr, SvgLimits, UnsupportedFeature, VecResult, VectorError};

mod css;
mod dom;
mod effects;
mod image;
mod paint;
mod shape;
mod style;
mod text;

use css::{Prop, Props, Stylesheet, strip_css_comments, style_decls};
use dom::{Child, Node, Tag, build_dom};
use shape::path_endpoint_tangent;
use style::{ROOT_FONT_SIZE, StyleState, apply_properties, extract_url_id, parse_length};

#[cold]
#[inline(never)]
fn limit_err(limit: &'static str) -> BoxVecErr {
    BoxVecErr(Box::new(VectorError::LimitExceeded(limit)))
}

/// Parses an SVG byte slice into a [`Scene`] and a list of non-fatal
/// [`UnsupportedFeature`] notices, enforcing all limits in `limits`.
///
/// # Errors
///
/// Returns [`VectorError`] if the input exceeds `limits.max_bytes`,
/// `limits.max_elements`, `limits.max_depth`, `limits.max_path_segments`, or
/// `limits.max_use_expansions`, contains invalid UTF-8, lacks a root `<svg>`
/// element, or contains a cyclic `<use>` reference.
///
/// The scene has no masks, filters or images, and the notices name them. Use
/// [`parse_svg_with_effects`] for an output that draws them.
pub fn parse_svg(
    bytes: &[u8],
    limits: &SvgLimits,
) -> Result<(Scene, Vec<UnsupportedFeature>), VectorError> {
    parse(bytes, limits, false)
}

/// Parses an SVG byte slice like [`parse_svg`], and adds its masks, filters
/// and embedded images to the scene. [`render`](crate::render) and
/// [`emit_pdf_with_effects`](crate::emit_pdf_with_effects) draw them.
///
/// # Errors
///
/// Returns the same errors as [`parse_svg`].
pub fn parse_svg_with_effects(
    bytes: &[u8],
    limits: &SvgLimits,
) -> Result<(Scene, Vec<UnsupportedFeature>), VectorError> {
    parse(bytes, limits, true)
}

fn parse(
    bytes: &[u8],
    limits: &SvgLimits,
    effects: bool,
) -> Result<(Scene, Vec<UnsupportedFeature>), VectorError> {
    if bytes.len() > limits.max_bytes {
        return Err(VectorError::LimitExceeded("max_bytes"));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| VectorError::InvalidUtf8)?;
    let tokens = tokenize_borrowed(text);
    let nodes = build_dom(&tokens, limits)?;
    let roots = nodes.iter().filter(|node| node.is(Tag::Svg));
    let svg = roots
        .min_by_key(|node| node.depth)
        .ok_or_else(|| VectorError::InvalidSvg("missing <svg> root element".to_owned()))?;
    let inside = nodes.iter().skip(svg.id + 1);
    let inside = inside.take_while(|node| node.depth > svg.depth);
    let styles: Vec<String> = inside
        .clone()
        .filter(|node| node.is(Tag::Style))
        .map(style_text)
        .collect();

    let mut parser = SvgParser::new(&nodes, limits, effects);
    for node in std::iter::once(svg).chain(inside) {
        let id = node.attr("id").filter(|id| !id.is_empty());
        parser.ids.extend(id.map(|id| (id, node)));
    }
    parser.ids.sort_cold_by_key(|&(id, _)| id);
    for css in &styles {
        for _ in 0..parser.stylesheet.add(css) {
            parser.note_unsupported("@font-face", "CSS @font-face rule ignored");
        }
    }
    parser.stylesheet.sort();
    let scene = parser.build_scene(svg)?;
    Ok((scene, parser.unsupported))
}

fn style_text(node: &Node<'_>) -> String {
    let mut css = String::new();
    for child in &node.children {
        if let Child::Text(text) = child {
            css.push_str(text);
        }
    }
    strip_css_comments(&css)
}

type CachedClip = Option<(Arc<[(Vec<PathSeg>, FillRule)]>, Transform, bool)>;
type ViewportCacheKey = (usize, u64, u64);

struct SvgParser<'a> {
    nodes: &'a [Node<'a>],
    limits: &'a SvgLimits,
    /// Sorted by the `id`. The first element in the document with an `id` has it.
    ids: Vec<(&'a str, &'a Node<'a>)>,
    stylesheet: Stylesheet<'a>,
    unsupported: Vec<UnsupportedFeature>,
    total_segments: usize,
    total_items: usize,
    total_text_bytes: usize,
    visited_elements: usize,
    use_expansions: usize,
    use_stack: Vec<usize>,
    ancestors: Vec<&'a Node<'a>>,
    clip_cache: Vec<(ViewportCacheKey, CachedClip)>,
    paint_cache: Vec<(ViewportCacheKey, Option<Paint>, usize)>,
    pattern_items: usize,
    pattern_stack: Vec<usize>,
    draws_effects: bool,
    mask_stack: Vec<usize>,
    images: image::ImageCache,
    viewport_w: f64,
    viewport_h: f64,
}

impl<'a> SvgParser<'a> {
    fn new(nodes: &'a [Node<'a>], limits: &'a SvgLimits, effects: bool) -> Self {
        Self {
            nodes,
            limits,
            ids: Vec::new(),
            stylesheet: Stylesheet::default(),
            unsupported: Vec::new(),
            total_segments: 0,
            total_items: 0,
            total_text_bytes: 0,
            visited_elements: 0,
            use_expansions: 0,
            use_stack: Vec::new(),
            ancestors: Vec::new(),
            clip_cache: Vec::new(),
            paint_cache: Vec::new(),
            pattern_items: 0,
            pattern_stack: Vec::new(),
            draws_effects: effects,
            mask_stack: Vec::new(),
            images: image::ImageCache::default(),
            viewport_w: 300.0,
            viewport_h: 150.0,
        }
    }

    fn charge_visit(&mut self) -> VecResult<()> {
        self.visited_elements = self.visited_elements.saturating_add(1);
        let limit = self
            .limits
            .max_elements
            .saturating_mul(4)
            .max(MAX_SCENE_ITEMS);
        if self.visited_elements > limit {
            return Err(limit_err("max_scene_items"));
        }
        Ok(())
    }

    fn charge_use(&mut self) -> VecResult<()> {
        self.use_expansions = self.use_expansions.saturating_add(1);
        if self.use_expansions > self.limits.max_use_expansions {
            return Err(limit_err("max_use_expansions"));
        }
        Ok(())
    }

    fn charge_item(&mut self) -> VecResult<()> {
        self.total_items = self.total_items.saturating_add(1);
        if self.total_items > MAX_SCENE_ITEMS {
            return Err(limit_err("max_scene_items"));
        }
        Ok(())
    }

    fn charge_text_bytes(&mut self, bytes: usize) -> VecResult<()> {
        let limit = self.limits.max_bytes.min(MAX_SCENE_TEXT_BYTES);
        self.total_text_bytes = self.total_text_bytes.saturating_add(bytes);
        if self.total_text_bytes > limit {
            return Err(limit_err("max_text_bytes"));
        }
        Ok(())
    }

    fn remaining_text_bytes(&self) -> usize {
        self.limits
            .max_bytes
            .min(MAX_SCENE_TEXT_BYTES)
            .saturating_sub(self.total_text_bytes)
    }

    fn note_unsupported(&mut self, feature: &str, detail: &str) {
        self.unsupported.push(UnsupportedFeature {
            feature: feature.to_owned(),
            detail: detail.to_owned(),
        });
    }

    /// Returns the element that a reference names.
    fn by_id(&self, id: &str) -> Option<&'a Node<'a>> {
        let index = self.ids.partition_point(|(known, _)| *known < id);
        let &(known, node) = self.ids.get(index)?;
        (known == id).then_some(node)
    }

    /// Returns the child elements of `node`.
    fn elements(&self, node: &'a Node<'a>) -> impl Iterator<Item = &'a Node<'a>> + use<'a> {
        let nodes = self.nodes;
        node.children.iter().filter_map(move |child| match child {
            Child::Element(id) => nodes.get(*id),
            Child::Text(_) => None,
        })
    }

    fn build_scene(&mut self, svg: &'a Node<'a>) -> VecResult<Scene> {
        let view_box = svg.view_box();
        let [_, _, default_w, default_h] = view_box.unwrap_or([0.0, 0.0, 300.0, 150.0]);
        let [width, height] = [("width", default_w), ("height", default_h)].map(|(name, len)| {
            svg.length(name, len, ROOT_FONT_SIZE, parse_length)
                .filter(|&v| v > 0.0)
                .unwrap_or(len)
        });
        (self.viewport_w, self.viewport_h) = view_box.map_or((width, height), |vb| (vb[2], vb[3]));

        let mut items = Vec::new();
        self.visit_element(
            svg,
            &StyleState::default(),
            Transform::identity(),
            0,
            true,
            &mut items,
        )?;

        let baseline = self.root_baseline(svg, height);
        Ok(Scene {
            width,
            height,
            view_box,
            baseline,
            items,
        })
    }

    /// The root `vertical-align` in the units of `height`, measured from the
    /// bottom edge. A negative value puts the baseline above the bottom edge,
    /// which is how MathJax reports the depth of a formula. A percentage, or
    /// a shift larger than `height`, gives no baseline.
    fn root_baseline(&self, svg: &'a Node<'a>, height: f64) -> Option<f64> {
        let props = self.collect_properties(svg);
        let lower = props.get(Prop::VerticalAlign)?.trim().to_ascii_lowercase();
        let shift = match lower.as_str() {
            "baseline" => 0.0,
            "sub" => -0.28 * ROOT_FONT_SIZE,
            "super" => 0.4 * ROOT_FONT_SIZE,
            // CSS resolves a percentage against the line height, which an
            // SVG image does not know.
            _ if lower.ends_with('%') => return None,
            _ => parse_length(&lower, height, ROOT_FONT_SIZE)?,
        };
        (shift.abs() <= height).then_some(-shift)
    }

    fn visit_element(
        &mut self,
        node: &'a Node<'a>,
        parent_style: &StyleState<'a>,
        parent_xform: Transform,
        depth: usize,
        is_root_svg: bool,
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        if depth > self.limits.max_depth {
            return Err(limit_err("max_depth"));
        }
        self.charge_visit()?;
        let xform = parent_xform.multiply(node.transform("transform"));
        let props = self.collect_properties(node);
        if self.skip_element(node, &props) {
            return Ok(());
        }

        let mut style = apply_properties(parent_style, &props);
        let bbox_clip_id = self.apply_clip_path(&props, xform, depth, &mut style)?;
        let place = (xform, depth, is_root_svg);
        let Some(effects) = self.element_effects(node, &props, bbox_clip_id) else {
            return self.draw_element(node, &props, &style, bbox_clip_id, place, items);
        };
        let content_style = effects.content_style(&style);
        let mut content = Vec::new();
        self.draw_element(node, &props, &content_style, None, place, &mut content)?;
        items.extend(self.group(&effects, content, &style, xform, depth)?);
        Ok(())
    }

    fn draw_element(
        &mut self,
        node: &'a Node<'a>,
        props: &Props<'a>,
        style: &StyleState<'a>,
        bbox_clip_id: Option<&'a str>,
        (xform, depth, is_root_svg): (Transform, usize, bool),
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        match node.tag {
            Some(Tag::Svg) => self.visit_svg_element(node, style, xform, depth, is_root_svg, items),
            Some(Tag::Use) => self.visit_use(node, style, xform, depth, items),
            Some(tag) if tag.is_shape() => {
                self.draw_shape(node, props, style, bbox_clip_id, (xform, depth), items)
            }
            Some(Tag::Text) => self.emit_text_element(node, style, xform, depth, items),
            Some(Tag::Image) => self.emit_image(node, style, xform, items),
            // A container, or an unknown element with children to draw.
            _ => self.visit_children(node, style, xform, depth, items),
        }
    }

    fn draw_shape(
        &mut self,
        node: &'a Node<'a>,
        props: &Props<'a>,
        style: &StyleState<'a>,
        bbox_clip_id: Option<&'a str>,
        (xform, depth): (Transform, usize),
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        if !style.visible {
            return Ok(());
        }
        let segs = self.extract_shape_path(node, style.font_size)?;
        if segs.is_empty() {
            return Ok(());
        }
        let mut clip = style.clip.clone();
        if let Some(id) = bbox_clip_id
            && let Some(obb_clip) = self.resolve_obb_clip(id, path_bounds(&segs), xform, depth)?
        {
            clip = Some(push_clip(&clip, obb_clip));
        }
        let fill = self.resolve_fill(style, depth)?;
        let stroke = self.resolve_stroke(style, depth)?;
        let stroke_w = stroke.as_ref().map_or(1.0, |s| s.width);
        let markers =
            [(Prop::MarkerStart, true), (Prop::MarkerEnd, false)].map(|(prop, at_start)| {
                let id = extract_url_id(props.get(prop)?)?;
                Some((id, path_endpoint_tangent(&segs, at_start)?, at_start))
            });
        // A shape without paint is part of the box that an effect of a container uses.
        if fill.is_some() || stroke.is_some() || self.draws_effects {
            self.charge_item()?;
            items.push(Item::Path {
                segs,
                fill,
                stroke,
                transform: xform,
                clip,
                opacity: style.opacity,
            });
        }
        // Expand `marker-start` / `marker-end` (used by Weavon diagrams).
        for (id, endpoint, at_start) in markers.into_iter().flatten() {
            self.emit_marker(id, endpoint, at_start, stroke_w, style, xform, depth, items)?;
        }
        Ok(())
    }

    fn skip_element(&mut self, node: &Node<'_>, props: &Props<'_>) -> bool {
        // Check `display: none` before descending into children.
        if props.is_none(Prop::Display) {
            return true;
        }

        // Handle non-rendered container or unsupported element tags.
        let (feature, detail) = match node.tag {
            Some(
                Tag::Defs
                | Tag::Style
                | Tag::Title
                | Tag::Desc
                | Tag::Metadata
                | Tag::ClipPath
                | Tag::LinearGradient
                | Tag::RadialGradient
                | Tag::Marker
                | Tag::Pattern,
            ) => return true,
            // A symbol is drawn only as the target of a `<use>` element.
            Some(Tag::Symbol) => return self.use_stack.last() != Some(&node.id),
            Some(Tag::Filter | Tag::Mask) if self.draws_effects => return true,
            Some(Tag::Filter) => ("filter", "<filter> element is not supported"),
            Some(Tag::Mask) => ("mask", "<mask> element is not supported"),
            Some(Tag::ForeignObject) => {
                ("foreignObject", "<foreignObject> element is not supported")
            }
            _ => return false,
        };
        self.note_unsupported(feature, detail);
        true
    }

    fn apply_clip_path(
        &mut self,
        props: &Props<'a>,
        xform: Transform,
        depth: usize,
        style: &mut StyleState<'a>,
    ) -> VecResult<Option<&'a str>> {
        if let Some(id) = props.get(Prop::ClipPath).and_then(extract_url_id)
            && let Some((paths, clip_xform, is_obb)) = self.resolve_clip_path(id, depth)?
        {
            if is_obb {
                return Ok(Some(id));
            }
            let transform = xform.multiply(clip_xform);
            style.clip = Some(push_clip(&style.clip, ClipPath { paths, transform }));
        }
        Ok(None)
    }

    fn visit_children(
        &mut self,
        node: &'a Node<'a>,
        style: &StyleState<'a>,
        xform: Transform,
        depth: usize,
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        self.ancestors.push(node);
        let mut children = self.elements(node);
        let res = children
            .try_for_each(|child| self.visit_element(child, style, xform, depth + 1, false, items));
        self.ancestors.pop();
        res
    }

    fn visit_svg_element(
        &mut self,
        node: &'a Node<'a>,
        style: &StyleState<'a>,
        mut xform: Transform,
        depth: usize,
        is_root_svg: bool,
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        let parent_viewport = (self.viewport_w, self.viewport_h);
        if !is_root_svg {
            let [x, y, width, height] = self.axis_lengths(
                node,
                ["x", "y", "width", "height"],
                style.font_size,
                parse_length,
            );
            let width = width.unwrap_or(self.viewport_w);
            let height = height.unwrap_or(self.viewport_h);
            if width <= 0.0 || height <= 0.0 {
                return Ok(());
            }
            let view_box = node.view_box();
            xform = xform.multiply(Transform::translate(x.unwrap_or(0.0), y.unwrap_or(0.0)));
            xform = self.enter_viewport(xform, width, height, view_box);
        }
        let res = self.visit_children(node, style, xform, depth, items);
        (self.viewport_w, self.viewport_h) = parent_viewport;
        res
    }

    /// Makes the content of a viewport the current coordinate system, and
    /// returns `xform` with the fit of `view_box` into the viewport.
    fn enter_viewport(
        &mut self,
        xform: Transform,
        width: f64,
        height: f64,
        view_box: Option<[f64; 4]>,
    ) -> Transform {
        (self.viewport_w, self.viewport_h) = view_box.map_or((width, height), |vb| (vb[2], vb[3]));
        xform.multiply(fit_view_box(view_box, width, height))
    }

    fn visit_use(
        &mut self,
        node: &'a Node<'a>,
        style: &StyleState<'a>,
        xform: Transform,
        depth: usize,
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        let Some(id) = node.href_id() else {
            return Ok(());
        };
        let Some(target) = self.by_id(id) else {
            return Ok(());
        };
        let [x, y, width, height] = self.axis_lengths(
            node,
            ["x", "y", "width", "height"],
            style.font_size,
            parse_length,
        );
        if self.use_stack.contains(&target.id) {
            return Err(VectorError::UseCycle(id.to_owned()).into());
        }
        self.charge_use()?;
        let mut use_xform =
            xform.multiply(Transform::translate(x.unwrap_or(0.0), y.unwrap_or(0.0)));
        let parent_viewport = (self.viewport_w, self.viewport_h);
        if target.is(Tag::Symbol) {
            // The symbol is drawn like a nested `<svg>`. Its width and height come
            // from the `<use>` element, or else fill the current viewport.
            let width = width.unwrap_or(self.viewport_w);
            let height = height.unwrap_or(self.viewport_h);
            if width <= 0.0 || height <= 0.0 {
                return Ok(());
            }
            use_xform = self.enter_viewport(use_xform, width, height, target.view_box());
        }
        self.use_stack.push(target.id);
        let res = self.visit_element(target, style, use_xform, depth + 1, false, items);
        self.use_stack.pop();
        (self.viewport_w, self.viewport_h) = parent_viewport;
        res
    }

    /// Computes the cascaded style properties of `node`:
    /// presentation attributes < `<style>` rules (by specificity) < inline `style="..."`.
    fn collect_properties(&self, node: &'a Node<'a>) -> Props<'a> {
        let mut props = Props::new();
        for (name, value) in node.attrs {
            if let Some(prop) = Prop::from_name(name) {
                props.set(prop, value.trim());
            }
        }
        self.stylesheet.apply(node, &self.ancestors, &mut props);
        for (name, value) in style_decls(node.attr("style").unwrap_or_default()) {
            if let Some(prop) = Prop::from_name(name) {
                props.set(prop, value);
            }
        }
        props
    }
}

fn push_clip(existing: &Option<Arc<[ClipPath]>>, clip: ClipPath) -> Arc<[ClipPath]> {
    match existing {
        Some(prev) => {
            let mut list = Vec::with_capacity(prev.len() + 1);
            list.extend(prev.iter().cloned());
            list.push(clip);
            Arc::from(list)
        }
        None => Arc::from([clip]),
    }
}
