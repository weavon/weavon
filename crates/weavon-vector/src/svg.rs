//! Pure-Rust SVG subset parser built on `weavon-tagsoup`.

use weavon_ast::sort::SortCold;

use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::Arc;

use weavon_tagsoup::{BorrowedTokenKind, tokenize_borrowed};

/// Global upper bound on emitted [`Item`]s in a parsed [`Scene`].
pub const MAX_SCENE_ITEMS: usize = 50_000;

/// Maximum number of `<stop>` entries retained for a single SVG gradient.
pub const MAX_GRADIENT_STOPS: usize = 256;

/// Upper bound on total text bytes emitted across all [`TextItem`]s in a [`Scene`].
const MAX_SCENE_TEXT_BYTES: usize = 4 * 1024 * 1024;

use crate::scene::{
    ClipPath, Color, Fill, FillRule, GradientStop, GradientUnits, Item, LineCap, LineJoin,
    LinearGradient, Paint, PathSeg, RadialGradient, Scene, SpreadMethod, Stroke, TextAnchor,
    TextChunk, TextItem, TextSpan, Transform,
};
use crate::svg_path::{
    Cursor, ellipse_path, parse_path_data, parse_points, parse_transform, path_bounds, rect_path,
};
use crate::{BoxVecErr, SvgLimits, UnsupportedFeature, VecResult, VectorError};

#[cold]
#[inline(never)]
fn limit_err(limit: &'static str) -> BoxVecErr {
    BoxVecErr(Box::new(VectorError::LimitExceeded(limit)))
}

/// One node in the flat SVG DOM arena.
struct Node {
    tag: String,
    attrs: Vec<(String, String)>,
    children: Vec<Child>,
}

enum Child {
    Element(usize),
    Text(String),
}

impl Node {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn href(&self) -> Option<&str> {
        self.attr("href").or_else(|| self.attr("xlink:href"))
    }
}

/// CSS rule parsed from `<style>` blocks.
struct CssRule {
    selector: Selector,
    decls: Arc<[(String, String)]>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Combinator {
    Descendant,
    Child,
}

enum SimpleSelector {
    Tag(String),
    Class(String),
    TagClass(String, String),
    Id(String),
}

impl SimpleSelector {
    fn specificity(&self) -> (u16, u16, u16) {
        match self {
            SimpleSelector::Tag(_) => (0, 0, 1),
            SimpleSelector::Class(_) => (0, 1, 0),
            SimpleSelector::TagClass(_, _) => (0, 1, 1),
            SimpleSelector::Id(_) => (1, 0, 0),
        }
    }

    fn matches(&self, node: &Node) -> bool {
        match self {
            SimpleSelector::Tag(t) => node.tag.eq_ignore_ascii_case(t),
            SimpleSelector::Class(c) => node
                .attr("class")
                .is_some_and(|classes| classes.split_ascii_whitespace().any(|tok| tok == c)),
            SimpleSelector::TagClass(t, c) => {
                node.tag.eq_ignore_ascii_case(t)
                    && node
                        .attr("class")
                        .is_some_and(|classes| classes.split_ascii_whitespace().any(|tok| tok == c))
            }
            SimpleSelector::Id(id) => node.attr("id").is_some_and(|nid| nid == id),
        }
    }
}

struct Selector {
    /// Ordered from leftmost to rightmost; `parts[i].0` is the combinator
    /// connecting `parts[i - 1]` to `parts[i]`.
    parts: Vec<(Option<Combinator>, SimpleSelector)>,
}

impl Selector {
    fn specificity(&self) -> (u16, u16, u16) {
        let mut ids = 0u16;
        let mut classes = 0u16;
        let mut tags = 0u16;
        for (_, part) in &self.parts {
            let (i, c, t) = part.specificity();
            ids = ids.saturating_add(i);
            classes = classes.saturating_add(c);
            tags = tags.saturating_add(t);
        }
        (ids, classes, tags)
    }

    fn matches(&self, node: &Node, nodes: &[Node], ancestors: &[usize]) -> bool {
        let Some((last_comb, last_sel)) = self.parts.last() else {
            return false;
        };
        if !last_sel.matches(node) {
            return false;
        }
        if self.parts.len() == 1 {
            return true;
        }
        let mut anc_end = ancestors.len();
        let mut comb = *last_comb;
        for idx in (0..self.parts.len() - 1).rev() {
            let (prev_comb, sel) = &self.parts[idx];
            match comb {
                Some(Combinator::Child) => {
                    if anc_end == 0 {
                        return false;
                    }
                    anc_end -= 1;
                    let Some(anc) = nodes.get(ancestors[anc_end]) else {
                        return false;
                    };
                    if !sel.matches(anc) {
                        return false;
                    }
                }
                Some(Combinator::Descendant) | None => {
                    let mut found = None;
                    for pos in (0..anc_end).rev() {
                        if let Some(anc) = nodes.get(ancestors[pos])
                            && sel.matches(anc)
                        {
                            found = Some(pos);
                            break;
                        }
                    }
                    let Some(pos) = found else {
                        return false;
                    };
                    anc_end = pos;
                }
            }
            comb = *prev_comb;
        }
        true
    }
}

/// Inherited SVG presentation state during traversal.
#[derive(Clone)]
struct StyleState {
    color: Color,
    fill: Option<PaintSpec>,
    fill_opacity: f64,
    fill_rule: FillRule,
    stroke: Option<PaintSpec>,
    stroke_width: f64,
    stroke_opacity: f64,
    stroke_linecap: LineCap,
    stroke_linejoin: LineJoin,
    stroke_miterlimit: f64,
    stroke_dasharray: Vec<f64>,
    stroke_dashoffset: f64,
    opacity: f64,
    font_family: String,
    font_size: f64,
    bold: bool,
    italic: bool,
    text_anchor: TextAnchor,
    dominant_baseline: BaselineAlign,
    baseline_shift: f64,
    preserve_space: bool,
    visible: bool,
    clip: Option<Arc<[ClipPath]>>,
}

#[derive(Clone, Copy)]
enum BaselineAlign {
    Auto,
    Central,
    Hanging,
    TextAfterEdge,
}

#[derive(Clone)]
enum PaintSpec {
    Color(Color),
    CurrentColor,
    Url(String, Option<Color>),
}

/// The font size that the SVG initial value gives to `em` and `ex` units.
const ROOT_FONT_SIZE: f64 = 16.0;

impl Default for StyleState {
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
            font_family: "sans-serif".to_owned(),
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

/// Parses an SVG byte slice into a [`Scene`] and a list of non-fatal
/// [`UnsupportedFeature`] notices, enforcing all limits in `limits`.
///
/// # Errors
///
/// Returns [`VectorError`] if the input exceeds `limits.max_bytes`,
/// `limits.max_elements`, `limits.max_depth`, `limits.max_path_segments`, or
/// `limits.max_use_expansions`, contains invalid UTF-8, lacks a root `<svg>`
/// element, or contains a cyclic `<use>` reference.
pub fn parse_svg(
    bytes: &[u8],
    limits: &SvgLimits,
) -> Result<(Scene, Vec<UnsupportedFeature>), VectorError> {
    if bytes.len() > limits.max_bytes {
        return Err(VectorError::LimitExceeded("max_bytes"));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| VectorError::InvalidUtf8)?;
    let (nodes, root_id) = build_dom(text, limits)?;
    let svg_id = find_svg_root(&nodes, root_id)
        .ok_or_else(|| VectorError::InvalidSvg("missing <svg> root element".to_owned()))?;

    let mut parser = SvgParser::new(nodes, limits);
    parser.index_dom(svg_id);
    let scene = parser.build_scene(svg_id)?;
    Ok((scene, parser.unsupported))
}

fn local_tag_name(raw: &str) -> &str {
    raw.rsplit_once(':').map_or(raw, |(_, local)| local)
}

fn build_dom(text: &str, limits: &SvgLimits) -> VecResult<(Vec<Node>, usize)> {
    let tokens = tokenize_borrowed(text);
    let mut nodes = vec![Node {
        tag: String::new(),
        attrs: Vec::new(),
        children: Vec::new(),
    }];
    let mut stack: Vec<usize> = vec![0];
    let mut element_count: usize = 0;

    for tok in &tokens.tokens {
        match &tok.kind {
            BorrowedTokenKind::Open(raw_name, attr_range) => {
                // Skip XML processing instructions (`?xml`) and declarations (`!DOCTYPE`).
                if raw_name.starts_with('?') || raw_name.starts_with('!') {
                    continue;
                }
                element_count = element_count.saturating_add(1);
                if element_count > limits.max_elements {
                    return Err(limit_err("max_elements"));
                }
                let depth = stack.len(); // 0 is synthetic document root
                if depth > limits.max_depth {
                    return Err(limit_err("max_depth"));
                }
                let tag = local_tag_name(raw_name).to_owned();
                let attrs = tokens
                    .attrs(*attr_range)
                    .iter()
                    .map(|(k, v)| (k.as_ref().to_owned(), v.as_ref().to_owned()))
                    .collect();
                let id = nodes.len();
                nodes.push(Node {
                    tag,
                    attrs,
                    children: Vec::new(),
                });
                if let Some(&parent) = stack.last()
                    && let Some(parent_node) = nodes.get_mut(parent)
                {
                    parent_node.children.push(Child::Element(id));
                }
                stack.push(id);
            }
            BorrowedTokenKind::Close(raw_name) => {
                if raw_name.starts_with('?') || raw_name.starts_with('!') {
                    continue;
                }
                let name = local_tag_name(raw_name);
                if let Some(pos) = stack
                    .iter()
                    .enumerate()
                    .skip(1)
                    .rev()
                    .find(|(_, id)| {
                        nodes
                            .get(**id)
                            .is_some_and(|n| n.tag.eq_ignore_ascii_case(name))
                    })
                    .map(|(idx, _)| idx)
                {
                    stack.truncate(pos);
                }
            }
            BorrowedTokenKind::Text(t) => {
                if let Some(&parent) = stack.last()
                    && let Some(parent_node) = nodes.get_mut(parent)
                {
                    parent_node
                        .children
                        .push(Child::Text(t.as_ref().to_owned()));
                }
            }
            BorrowedTokenKind::Comment(_) => {}
        }
    }
    Ok((nodes, 0))
}

fn find_svg_root(nodes: &[Node], node_id: usize) -> Option<usize> {
    let mut queue = vec![node_id];
    let mut head = 0;
    while head < queue.len() {
        let cur = queue[head];
        head += 1;
        let node = nodes.get(cur)?;
        if node.tag.eq_ignore_ascii_case("svg") {
            return Some(cur);
        }
        for child in &node.children {
            if let Child::Element(cid) = *child {
                queue.push(cid);
            }
        }
    }
    None
}

type CachedClip = Option<(Arc<[(Vec<PathSeg>, FillRule)]>, Transform, bool)>;
type ViewportCacheKey = (usize, u64, u64);

struct SvgParser<'a> {
    nodes: Vec<Node>,
    limits: &'a SvgLimits,
    ids: HashMap<String, usize>,
    css_rules: Vec<CssRule>,
    unsupported: Vec<UnsupportedFeature>,
    total_segments: usize,
    total_items: usize,
    total_text_bytes: usize,
    visited_elements: usize,
    use_expansions: usize,
    use_stack: Vec<usize>,
    ancestors: Vec<usize>,
    clip_cache: Vec<(ViewportCacheKey, CachedClip)>,
    gradient_cache: Vec<(ViewportCacheKey, Option<Paint>)>,
    viewport_w: f64,
    viewport_h: f64,
}

impl<'a> SvgParser<'a> {
    fn new(nodes: Vec<Node>, limits: &'a SvgLimits) -> Self {
        Self {
            nodes,
            limits,
            ids: HashMap::new(),
            css_rules: Vec::new(),
            unsupported: Vec::new(),
            total_segments: 0,
            total_items: 0,
            total_text_bytes: 0,
            visited_elements: 0,
            use_expansions: 0,
            use_stack: Vec::new(),
            ancestors: Vec::new(),
            clip_cache: Vec::new(),
            gradient_cache: Vec::new(),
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

    fn note_unsupported(&mut self, feature: &str, detail: impl Into<String>) {
        self.unsupported.push(UnsupportedFeature {
            feature: feature.to_owned(),
            detail: detail.into(),
        });
    }

    /// Indexes all `id` attributes and parses `<style>` stylesheets across the SVG tree.
    fn index_dom(&mut self, root_id: usize) {
        let mut stack = vec![root_id];
        let mut style_blocks = Vec::new();
        while let Some(id) = stack.pop() {
            let Some(node) = self.nodes.get(id) else {
                continue;
            };
            if let Some(elem_id) = node.attr("id")
                && !elem_id.is_empty()
            {
                self.ids.entry(elem_id.to_owned()).or_insert(id);
            }
            if node.tag.eq_ignore_ascii_case("style") {
                let mut css = String::new();
                for child in &node.children {
                    if let Child::Text(t) = child {
                        css.push_str(t);
                    }
                }
                if !css.is_empty() {
                    style_blocks.push(css);
                }
            }
            for child in node.children.iter().rev() {
                if let Child::Element(cid) = *child {
                    stack.push(cid);
                }
            }
        }
        for css in style_blocks {
            self.parse_stylesheet(&css);
        }
    }

    fn parse_stylesheet(&mut self, css: &str) {
        let stripped = strip_css_comments(css);
        let mut rest = stripped.as_str();
        while !rest.is_empty() {
            rest = rest.trim_start();
            if rest.is_empty() {
                break;
            }
            if rest.starts_with('@') {
                let is_font_face = rest
                    .get(..10)
                    .is_some_and(|s| s.eq_ignore_ascii_case("@font-face"));
                if is_font_face {
                    self.note_unsupported("@font-face", "CSS @font-face rule ignored");
                }
                rest = skip_css_at_rule(rest);
                continue;
            }
            let Some((selectors_str, after_open)) = rest.split_once('{') else {
                break;
            };
            let Some((body, tail)) = after_open.split_once('}') else {
                break;
            };
            rest = tail;

            let decls = parse_style_decls(body);
            if decls.is_empty() {
                continue;
            }
            let shared_decls: Arc<[(String, String)]> = Arc::from(decls);
            for sel_raw in selectors_str.split(',') {
                if self.css_rules.len() >= 16_384 {
                    break;
                }
                if let Some(selector) = parse_simple_selector(sel_raw) {
                    self.css_rules.push(CssRule {
                        selector,
                        decls: Arc::clone(&shared_decls),
                    });
                }
            }
        }
    }

    fn build_scene(&mut self, svg_id: usize) -> VecResult<Scene> {
        let (view_box, width, height) = {
            let root = self.nodes.get(svg_id).ok_or_else(|| {
                BoxVecErr(Box::new(VectorError::InvalidSvg(
                    "invalid root node".to_owned(),
                )))
            })?;
            let view_box = root.attr("viewBox").and_then(parse_view_box);
            let default_w = view_box.map_or(300.0, |vb| vb[2]);
            let default_h = view_box.map_or(150.0, |vb| vb[3]);
            let width = root
                .attr("width")
                .and_then(|v| parse_length(v, default_w, 16.0))
                .filter(|&v| v > 0.0)
                .unwrap_or(default_w);
            let height = root
                .attr("height")
                .and_then(|v| parse_length(v, default_h, 16.0))
                .filter(|&v| v > 0.0)
                .unwrap_or(default_h);
            (view_box, width, height)
        };
        self.viewport_w = view_box.map_or(width, |vb| vb[2]);
        self.viewport_h = view_box.map_or(height, |vb| vb[3]);

        let mut items = Vec::new();
        let base_style = StyleState::default();
        self.visit_element(
            svg_id,
            &base_style,
            Transform::identity(),
            0,
            true,
            &mut items,
        )?;

        let baseline = self.root_baseline(svg_id, height);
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
    fn root_baseline(&self, svg_id: usize, height: f64) -> Option<f64> {
        let props = self.collect_properties(svg_id);
        let lower = props.get("vertical-align")?.trim().to_ascii_lowercase();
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
        node_id: usize,
        parent_style: &StyleState,
        parent_xform: Transform,
        depth: usize,
        is_root_svg: bool,
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        if depth > self.limits.max_depth {
            return Err(limit_err("max_depth"));
        }
        self.charge_visit()?;
        let Some(node) = self.nodes.get(node_id) else {
            return Ok(());
        };
        let tag = node.tag.clone();

        // Check `display: none` before descending into children.
        let props = self.collect_properties(node_id);
        if props
            .get("display")
            .is_some_and(|v| v.eq_ignore_ascii_case("none"))
        {
            return Ok(());
        }

        // Record unsupported attributes on visible elements.
        if let Some(f) = props.get("filter")
            && !f.eq_ignore_ascii_case("none")
        {
            self.note_unsupported("filter", format!("filter=\"{f}\""));
        }
        if let Some(m) = props.get("mask")
            && !m.eq_ignore_ascii_case("none")
        {
            self.note_unsupported("mask", format!("mask=\"{m}\""));
        }

        // Handle non-rendered container or unsupported element tags.
        match tag.to_ascii_lowercase().as_str() {
            "defs" | "style" | "title" | "desc" | "metadata" | "clippath" | "lineargradient"
            | "radialgradient" | "marker" => return Ok(()),
            // A symbol is drawn only as the target of a `<use>` element.
            "symbol" if self.use_stack.last() != Some(&node_id) => return Ok(()),
            "filter" => {
                self.note_unsupported("filter", "<filter> element is not supported");
                return Ok(());
            }
            "mask" => {
                self.note_unsupported("mask", "<mask> element is not supported");
                return Ok(());
            }
            "pattern" => {
                self.note_unsupported("pattern", "<pattern> element is not supported");
                return Ok(());
            }
            "foreignobject" => {
                self.note_unsupported("foreignObject", "<foreignObject> element is not supported");
                return Ok(());
            }
            "image" => {
                let href = self
                    .nodes
                    .get(node_id)
                    .and_then(Node::href)
                    .unwrap_or("")
                    .to_owned();
                self.note_unsupported(
                    "image",
                    format!("<image> reference \"{href}\" is not supported"),
                );
                return Ok(());
            }
            _ => {}
        }

        let local_xform = self
            .nodes
            .get(node_id)
            .and_then(|n| n.attr("transform"))
            .map(parse_transform)
            .unwrap_or_default();
        let mut xform = parent_xform.multiply(local_xform);

        let mut style = apply_properties(parent_style, &props);

        // Resolve element-level clip-path (in post-transform user space).
        let mut bbox_clip_id: Option<String> = None;
        if let Some(clip_attr) = props.get("clip-path")
            && let Some(cid) = extract_url_id(clip_attr)
            && let Some((clip_paths, clip_xform, is_obb)) = self.resolve_clip_path(&cid, depth)?
        {
            if is_obb {
                bbox_clip_id = Some(cid);
            } else {
                style.clip = Some(push_clip(
                    &style.clip,
                    ClipPath {
                        paths: clip_paths,
                        transform: xform.multiply(clip_xform),
                    },
                ));
            }
        }

        match tag.to_ascii_lowercase().as_str() {
            "svg" => {
                let parent_viewport = (self.viewport_w, self.viewport_h);
                if !is_root_svg {
                    let Some(node) = self.nodes.get(node_id) else {
                        return Ok(());
                    };
                    let length = |name, reference| {
                        node.attr(name)
                            .and_then(|v| parse_length(v, reference, style.font_size))
                    };
                    let x = length("x", self.viewport_w).unwrap_or(0.0);
                    let y = length("y", self.viewport_h).unwrap_or(0.0);
                    let width = length("width", self.viewport_w).unwrap_or(self.viewport_w);
                    let height = length("height", self.viewport_h).unwrap_or(self.viewport_h);
                    if width <= 0.0 || height <= 0.0 {
                        return Ok(());
                    }
                    xform = xform.multiply(Transform::translate(x, y));
                    let view_box = node.attr("viewBox").and_then(parse_view_box);
                    if view_box.is_some() {
                        let sub = Scene {
                            width,
                            height,
                            view_box,
                            baseline: None,
                            items: Vec::new(),
                        };
                        xform = xform.multiply(sub.view_box_transform());
                    }
                    self.viewport_w = view_box.map_or(width, |vb| vb[2]);
                    self.viewport_h = view_box.map_or(height, |vb| vb[3]);
                }
                let children = self.element_children(node_id);
                self.ancestors.push(node_id);
                let mut res = Ok(());
                for cid in children {
                    if let Err(err) =
                        self.visit_element(cid, &style, xform, depth + 1, false, items)
                    {
                        res = Err(err);
                        break;
                    }
                }
                self.ancestors.pop();
                (self.viewport_w, self.viewport_h) = parent_viewport;
                res?;
            }
            "g" | "a" | "symbol" => {
                if bbox_clip_id.is_some() {
                    self.note_unsupported(
                        "clipPathUnits",
                        "objectBoundingBox clips on containers and text are not supported",
                    );
                }
                let children = self.element_children(node_id);
                self.ancestors.push(node_id);
                let mut res = Ok(());
                for cid in children {
                    if let Err(err) =
                        self.visit_element(cid, &style, xform, depth + 1, false, items)
                    {
                        res = Err(err);
                        break;
                    }
                }
                self.ancestors.pop();
                res?;
            }
            "use" => {
                let (href, ux, uy) = self
                    .nodes
                    .get(node_id)
                    .map(|n| {
                        let href = n.href().map(str::to_owned);
                        let ux = n
                            .attr("x")
                            .and_then(|v| parse_length(v, self.viewport_w, style.font_size))
                            .unwrap_or(0.0);
                        let uy = n
                            .attr("y")
                            .and_then(|v| parse_length(v, self.viewport_h, style.font_size))
                            .unwrap_or(0.0);
                        (href, ux, uy)
                    })
                    .unwrap_or((None, 0.0, 0.0));
                if let Some(href) = href
                    && let Some(target_name) = href.trim().strip_prefix('#')
                    && let Some(&target_id) = self.ids.get(target_name)
                {
                    if self.use_stack.contains(&target_id) {
                        return Err(BoxVecErr(Box::new(VectorError::UseCycle(
                            target_name.to_owned(),
                        ))));
                    }
                    self.use_expansions = self.use_expansions.saturating_add(1);
                    if self.use_expansions > self.limits.max_use_expansions {
                        return Err(limit_err("max_use_expansions"));
                    }
                    let mut use_xform = xform.multiply(Transform::translate(ux, uy));
                    let parent_viewport = (self.viewport_w, self.viewport_h);
                    if let Some(symbol) = self
                        .nodes
                        .get(target_id)
                        .filter(|n| n.tag.eq_ignore_ascii_case("symbol"))
                    {
                        // The symbol is drawn like a nested `<svg>`. Its width and height come
                        // from the `<use>` element, or else fill the current viewport.
                        let size = |name, reference| {
                            self.nodes
                                .get(node_id)
                                .and_then(|n| n.attr(name))
                                .and_then(|v| parse_length(v, reference, style.font_size))
                                .unwrap_or(reference)
                        };
                        let width = size("width", self.viewport_w);
                        let height = size("height", self.viewport_h);
                        if width <= 0.0 || height <= 0.0 {
                            return Ok(());
                        }
                        let view_box = symbol.attr("viewBox").and_then(parse_view_box);
                        let viewport = Scene {
                            width,
                            height,
                            view_box,
                            baseline: None,
                            items: Vec::new(),
                        };
                        use_xform = use_xform.multiply(viewport.view_box_transform());
                        self.viewport_w = view_box.map_or(width, |vb| vb[2]);
                        self.viewport_h = view_box.map_or(height, |vb| vb[3]);
                    }
                    self.use_stack.push(target_id);
                    let res =
                        self.visit_element(target_id, &style, use_xform, depth + 1, false, items);
                    self.use_stack.pop();
                    (self.viewport_w, self.viewport_h) = parent_viewport;
                    res?;
                }
            }
            "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "path" => {
                if !style.visible {
                    return Ok(());
                }
                let segs = self.extract_shape_path(node_id, &tag, style.font_size)?;
                if segs.is_empty() {
                    return Ok(());
                }
                let clip = if let Some(cid) = bbox_clip_id {
                    match self.resolve_obb_clip(&cid, &segs, xform, depth)? {
                        Some(obb_clip) => Some(push_clip(&style.clip, obb_clip)),
                        None => style.clip.clone(),
                    }
                } else {
                    style.clip.clone()
                };
                let fill = self.resolve_fill(&style);
                let stroke = self.resolve_stroke(&style);
                let stroke_w = stroke.as_ref().map_or(1.0, |s| s.width);
                let marker_start = props
                    .get("marker-start")
                    .and_then(|v| extract_url_id(v))
                    .and_then(|ms| path_endpoint_tangent(&segs, true).map(|ep| (ms, ep)));
                let marker_end = props
                    .get("marker-end")
                    .and_then(|v| extract_url_id(v))
                    .and_then(|me| path_endpoint_tangent(&segs, false).map(|ep| (me, ep)));
                if fill.is_some() || stroke.is_some() {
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
                if let Some((ms, ep)) = marker_start {
                    self.emit_marker(&ms, ep, true, stroke_w, &style, xform, depth, items)?;
                }
                if let Some((me, ep)) = marker_end {
                    self.emit_marker(&me, ep, false, stroke_w, &style, xform, depth, items)?;
                }
            }
            "text" => {
                if bbox_clip_id.is_some() {
                    self.note_unsupported(
                        "clipPathUnits",
                        "objectBoundingBox clips on containers and text are not supported",
                    );
                }
                if !style.visible {
                    return Ok(());
                }
                self.emit_text_element(node_id, &style, xform, depth, items)?;
            }
            _ => {
                // Unknown container element: still traverse children gracefully.
                let children = self.element_children(node_id);
                self.ancestors.push(node_id);
                let mut res = Ok(());
                for cid in children {
                    if let Err(err) =
                        self.visit_element(cid, &style, xform, depth + 1, false, items)
                    {
                        res = Err(err);
                        break;
                    }
                }
                self.ancestors.pop();
                res?;
            }
        }
        Ok(())
    }

    fn element_children(&self, node_id: usize) -> Vec<usize> {
        self.nodes
            .get(node_id)
            .map(|n| {
                n.children
                    .iter()
                    .filter_map(|c| match *c {
                        Child::Element(id) => Some(id),
                        Child::Text(_) => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Computes cascaded style properties for `node_id`:
    /// presentation attributes < `<style>` rules (by specificity) < inline `style="..."`.
    fn collect_properties(&self, node_id: usize) -> HashMap<String, String> {
        let mut map = HashMap::new();
        let Some(node) = self.nodes.get(node_id) else {
            return map;
        };
        // 1. Presentation attributes (lowest precedence).
        for (k, v) in &node.attrs {
            let lower = k.to_ascii_lowercase();
            if lower != "style" && lower != "class" && lower != "id" && lower != "transform" {
                map.insert(lower, v.trim().to_owned());
            }
        }
        // 2. `<style>` rules ordered by specificity then source order.
        let mut matched: Vec<_> = self
            .css_rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.selector.matches(node, &self.nodes, &self.ancestors))
            .map(|(idx, rule)| (rule.selector.specificity(), idx, &*rule.decls))
            .collect();
        matched.sort_cold_by_key(|&(spec, idx, _)| (spec, idx));
        for (_, _, decls) in matched {
            for (k, v) in decls {
                map.insert(k.clone(), v.clone());
            }
        }
        // 3. Inline `style="..."` (highest precedence).
        if let Some(inline) = node.attr("style") {
            for (k, v) in parse_style_decls(inline) {
                map.insert(k, v);
            }
        }
        map
    }

    fn extract_shape_path(
        &mut self,
        node_id: usize,
        tag: &str,
        font_size: f64,
    ) -> VecResult<Vec<PathSeg>> {
        let Some(node) = self.nodes.get(node_id) else {
            return Ok(Vec::new());
        };
        let vw = self.viewport_w;
        let vh = self.viewport_h;
        let diag = (vw * vw + vh * vh).sqrt() / std::f64::consts::SQRT_2;
        let get_len = |name: &str, ref_len: f64| -> Option<f64> {
            node.attr(name)
                .and_then(|v| parse_length(v, ref_len, font_size))
        };

        let segs = match tag.to_ascii_lowercase().as_str() {
            "rect" => {
                let x = get_len("x", vw).unwrap_or(0.0);
                let y = get_len("y", vh).unwrap_or(0.0);
                let w = get_len("width", vw).unwrap_or(0.0);
                let h = get_len("height", vh).unwrap_or(0.0);
                let rx_opt = get_len("rx", vw);
                let ry_opt = get_len("ry", vh);
                let (rx, ry) = match (rx_opt, ry_opt) {
                    (Some(rx), Some(ry)) => (rx, ry),
                    (Some(rx), None) => (rx, rx),
                    (None, Some(ry)) => (ry, ry),
                    (None, None) => (0.0, 0.0),
                };
                if w > 0.0 && h > 0.0 {
                    let needed = if rx > 0.0 && ry > 0.0 { 10 } else { 5 };
                    self.charge_segments(needed)?;
                    rect_path(x, y, w, h, rx, ry)
                } else {
                    Vec::new()
                }
            }
            "circle" => {
                let cx = get_len("cx", vw).unwrap_or(0.0);
                let cy = get_len("cy", vh).unwrap_or(0.0);
                let r = get_len("r", diag).unwrap_or(0.0);
                if r > 0.0 {
                    self.charge_segments(6)?;
                    ellipse_path(cx, cy, r, r)
                } else {
                    Vec::new()
                }
            }
            "ellipse" => {
                let cx = get_len("cx", vw).unwrap_or(0.0);
                let cy = get_len("cy", vh).unwrap_or(0.0);
                let rx = get_len("rx", vw).unwrap_or(0.0);
                let ry = get_len("ry", vh).unwrap_or(0.0);
                if rx > 0.0 && ry > 0.0 {
                    self.charge_segments(6)?;
                    ellipse_path(cx, cy, rx, ry)
                } else {
                    Vec::new()
                }
            }
            "line" => {
                let x1 = get_len("x1", vw).unwrap_or(0.0);
                let y1 = get_len("y1", vh).unwrap_or(0.0);
                let x2 = get_len("x2", vw).unwrap_or(0.0);
                let y2 = get_len("y2", vh).unwrap_or(0.0);
                self.charge_segments(2)?;
                vec![PathSeg::MoveTo(x1, y1), PathSeg::LineTo(x2, y2)]
            }
            "polyline" => {
                let pts = node.attr("points").unwrap_or("").to_owned();
                parse_points(&pts, false, self.limits, &mut self.total_segments)?
            }
            "polygon" => {
                let pts = node.attr("points").unwrap_or("").to_owned();
                parse_points(&pts, true, self.limits, &mut self.total_segments)?
            }
            "path" => {
                let d = node.attr("d").unwrap_or("").to_owned();
                parse_path_data(&d, self.limits, &mut self.total_segments)?
            }
            _ => Vec::new(),
        };
        Ok(segs)
    }

    fn charge_segments(&mut self, count: usize) -> VecResult<()> {
        self.total_segments = self.total_segments.saturating_add(count);
        if self.total_segments > self.limits.max_path_segments {
            return Err(limit_err("max_path_segments"));
        }
        Ok(())
    }

    fn resolve_paint(&mut self, spec: &PaintSpec, current_color: Color) -> Option<Paint> {
        match spec {
            PaintSpec::Color(c) => Some(Paint::Solid(*c)),
            PaintSpec::CurrentColor => Some(Paint::Solid(current_color)),
            PaintSpec::Url(id, fallback) => {
                if let Some(paint) = self.resolve_gradient(id) {
                    Some(paint)
                } else {
                    if let Some(&target_id) = self.ids.get(id)
                        && let Some(node) = self.nodes.get(target_id)
                        && node.tag.eq_ignore_ascii_case("pattern")
                    {
                        self.note_unsupported(
                            "pattern",
                            format!("pattern paint server url(#{id}) is not supported"),
                        );
                    }
                    fallback.map(Paint::Solid)
                }
            }
        }
    }

    fn resolve_fill(&mut self, style: &StyleState) -> Option<Fill> {
        let spec = style.fill.as_ref()?.clone();
        let paint = self.resolve_paint(&spec, style.color)?;
        Some(Fill {
            paint,
            rule: style.fill_rule,
            opacity: style.fill_opacity,
        })
    }

    fn resolve_stroke(&mut self, style: &StyleState) -> Option<Stroke> {
        if !(style.stroke_width > 0.0 && style.stroke_width.is_finite()) {
            return None;
        }
        let spec = style.stroke.as_ref()?.clone();
        let paint = self.resolve_paint(&spec, style.color)?;
        Some(Stroke {
            paint,
            width: style.stroke_width,
            cap: style.stroke_linecap,
            join: style.stroke_linejoin,
            miter_limit: style.stroke_miterlimit,
            dash_array: style.stroke_dasharray.clone(),
            dash_offset: style.stroke_dashoffset,
            opacity: style.stroke_opacity,
        })
    }

    fn viewport_cache_key(&self, node_id: usize) -> ViewportCacheKey {
        (
            node_id,
            self.viewport_w.to_bits(),
            self.viewport_h.to_bits(),
        )
    }

    fn resolve_gradient(&mut self, id: &str) -> Option<Paint> {
        let &node_id = self.ids.get(id)?;
        let key = self.viewport_cache_key(node_id);
        if let Some((_, cached)) = self.gradient_cache.iter().find(|(k, _)| *k == key) {
            return cached.clone();
        }
        let paint = self.resolve_gradient_uncached(node_id);
        self.gradient_cache.push((key, paint.clone()));
        paint
    }

    fn resolve_gradient_uncached(&self, node_id: usize) -> Option<Paint> {
        let node = self.nodes.get(node_id)?;
        let is_linear = node.tag.eq_ignore_ascii_case("linearGradient");
        let is_radial = node.tag.eq_ignore_ascii_case("radialGradient");
        if !is_linear && !is_radial {
            return None;
        }

        // Collect href inheritance chain (derived -> base), guarded against cycles.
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
                .and_then(Node::href)
                .and_then(|h| h.trim().strip_prefix('#'))
                .and_then(|name| self.ids.get(name).copied());
        }

        let attr_chain = |name: &str| -> Option<&str> {
            chain
                .iter()
                .find_map(|&cid| self.nodes.get(cid)?.attr(name))
        };

        let units = match attr_chain("gradientUnits") {
            Some(v) if v.eq_ignore_ascii_case("userSpaceOnUse") => GradientUnits::UserSpaceOnUse,
            _ => GradientUnits::ObjectBoundingBox,
        };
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
                if !snode.tag.eq_ignore_ascii_case("stop") {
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
                Some(raw) => match units {
                    GradientUnits::ObjectBoundingBox => parse_fraction(raw).unwrap_or(default_val),
                    GradientUnits::UserSpaceOnUse => {
                        parse_length(raw, ref_len, 16.0).unwrap_or(default_val)
                    }
                },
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

    fn resolve_clip_path(&mut self, id: &str, depth: usize) -> VecResult<CachedClip> {
        let Some(&node_id) = self.ids.get(id) else {
            return Ok(None);
        };
        let key = self.viewport_cache_key(node_id);
        if let Some((_, cached)) = self.clip_cache.iter().find(|(k, _)| *k == key) {
            return Ok(cached.clone());
        }
        let (is_clip, clip_xform, is_obb, children) = {
            let Some(node) = self.nodes.get(node_id) else {
                return Ok(None);
            };
            let is_clip = node.tag.eq_ignore_ascii_case("clipPath");
            let clip_xform = node
                .attr("transform")
                .map(parse_transform)
                .unwrap_or_default();
            let is_obb = node
                .attr("clipPathUnits")
                .is_some_and(|u| u.eq_ignore_ascii_case("objectBoundingBox"));
            let children = self.element_children(node_id);
            (is_clip, clip_xform, is_obb, children)
        };
        if !is_clip {
            self.clip_cache.push((key, None));
            return Ok(None);
        }
        let mut paths = Vec::new();
        for cid in children {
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

    fn resolve_obb_clip(
        &mut self,
        id: &str,
        segs: &[PathSeg],
        item_xform: Transform,
        depth: usize,
    ) -> VecResult<Option<ClipPath>> {
        let Some([min_x, min_y, max_x, max_y]) = path_bounds(segs) else {
            return Ok(None);
        };
        let Some((paths, clip_xform, _)) = self.resolve_clip_path(id, depth)? else {
            return Ok(None);
        };
        let obb = Transform([max_x - min_x, 0.0, 0.0, max_y - min_y, min_x, min_y]);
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
        let (tag, local_xform, clip_rule, href) = {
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
                node.attr("transform")
                    .map(parse_transform)
                    .unwrap_or_default(),
                rule,
                node.href().map(str::to_owned),
            )
        };
        let xform = parent_xform.multiply(local_xform);
        match tag.to_ascii_lowercase().as_str() {
            "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "path" => {
                let mut segs = self.extract_shape_path(node_id, &tag, 16.0)?;
                if !segs.is_empty() {
                    if !xform.is_identity() {
                        transform_path(&mut segs, xform);
                    }
                    out.push((segs, clip_rule));
                }
            }
            "use" => {
                if let Some(href) = href
                    && let Some(name) = href.trim().strip_prefix('#')
                    && let Some(&tid) = self.ids.get(name)
                    && !self.use_stack.contains(&tid)
                {
                    self.use_expansions = self.use_expansions.saturating_add(1);
                    if self.use_expansions > self.limits.max_use_expansions {
                        return Err(limit_err("max_use_expansions"));
                    }
                    self.use_stack.push(tid);
                    let res = self.collect_clip_shapes(tid, xform, depth + 1, out);
                    self.use_stack.pop();
                    res?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "a marker takes its end point and the stroke width, the style and the transform of its parent path"
    )]
    fn emit_marker(
        &mut self,
        marker_id: &str,
        endpoint: (f64, f64, f64),
        at_start: bool,
        stroke_width: f64,
        parent_style: &StyleState,
        parent_xform: Transform,
        depth: usize,
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        let Some(&node_id) = self.ids.get(marker_id) else {
            return Ok(());
        };
        let (px, py, angle) = endpoint;
        let (is_marker, view_box, ref_x, ref_y, mw, mh, orient, user_space, children) = {
            let Some(node) = self.nodes.get(node_id) else {
                return Ok(());
            };
            let is_marker = node.tag.eq_ignore_ascii_case("marker");
            let vb = node.attr("viewBox").and_then(parse_view_box);
            let ref_x = node
                .attr("refX")
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            let ref_y = node
                .attr("refY")
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            let mw = node
                .attr("markerWidth")
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(3.0);
            let mh = node
                .attr("markerHeight")
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(3.0);
            let orient = node.attr("orient").unwrap_or("0").trim().to_owned();
            let user_space = node
                .attr("markerUnits")
                .is_some_and(|v| v.eq_ignore_ascii_case("userSpaceOnUse"));
            let children = self.element_children(node_id);
            (
                is_marker, vb, ref_x, ref_y, mw, mh, orient, user_space, children,
            )
        };
        if !is_marker {
            return Ok(());
        }
        let rot = if orient.eq_ignore_ascii_case("auto") {
            angle
        } else if orient.eq_ignore_ascii_case("auto-start-reverse") {
            if at_start { angle + PI } else { angle }
        } else {
            orient.parse::<f64>().unwrap_or(0.0).to_radians()
        };
        let unit_scale = if user_space { 1.0 } else { stroke_width };
        let (sx, sy) = match view_box {
            Some([_, _, vw, vh]) if vw > 0.0 && vh > 0.0 => {
                ((mw * unit_scale) / vw, (mh * unit_scale) / vh)
            }
            _ => (unit_scale, unit_scale),
        };
        let marker_xform = parent_xform
            .multiply(Transform::translate(px, py))
            .multiply(Transform::rotate(rot))
            .multiply(Transform::scale(sx, sy))
            .multiply(Transform::translate(-ref_x, -ref_y));

        let marker_style = StyleState {
            stroke_width: 1.0,
            stroke_dasharray: Vec::new(),
            stroke_dashoffset: 0.0,
            clip: parent_style.clip.clone(),
            ..StyleState::default()
        };
        for cid in children {
            self.visit_element(cid, &marker_style, marker_xform, depth + 1, false, items)?;
        }
        Ok(())
    }

    fn emit_text_element(
        &mut self,
        node_id: usize,
        style: &StyleState,
        xform: Transform,
        depth: usize,
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        let (base_x, base_y) = {
            let Some(node) = self.nodes.get(node_id) else {
                return Ok(());
            };
            let x = node
                .attr("x")
                .and_then(|v| parse_first_length(v, self.viewport_w, style.font_size))
                .unwrap_or(0.0);
            let y = node
                .attr("y")
                .and_then(|v| parse_first_length(v, self.viewport_h, style.font_size))
                .unwrap_or(0.0);
            let dx = node
                .attr("dx")
                .and_then(|v| parse_first_length(v, self.viewport_w, style.font_size))
                .unwrap_or(0.0);
            let dy = node
                .attr("dy")
                .and_then(|v| parse_first_length(v, self.viewport_h, style.font_size))
                .unwrap_or(0.0);
            (x + dx, y + dy)
        };
        let mut builder = TextChunkBuilder {
            chunk_x: base_x,
            chunk_y: base_y,
            chunk_anchor: style.text_anchor,
            cur_dy: 0.0,
            pending_dx: 0.0,
            spans: Vec::new(),
            prev_ws: false,
            has_text: false,
        };
        self.visit_text_children(node_id, style, depth, &mut builder, xform, items)?;
        self.flush_text_chunk(&mut builder, style.clip.clone(), xform, items)
    }

    fn visit_text_children(
        &mut self,
        node_id: usize,
        style: &StyleState,
        depth: usize,
        builder: &mut TextChunkBuilder,
        xform: Transform,
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        let child_count = self.nodes.get(node_id).map_or(0, |n| n.children.len());
        self.ancestors.push(node_id);
        let mut res = Ok(());
        for child_idx in 0..child_count {
            let child_kind = match self
                .nodes
                .get(node_id)
                .and_then(|n| n.children.get(child_idx))
            {
                Some(Child::Text(_)) => EitherText::TextIndex(child_idx),
                Some(Child::Element(id)) => EitherText::Elem(*id),
                None => continue,
            };
            match child_kind {
                EitherText::TextIndex(idx) => {
                    if !style.visible {
                        continue;
                    }
                    let normalized = {
                        let Some(Child::Text(raw)) =
                            self.nodes.get(node_id).and_then(|n| n.children.get(idx))
                        else {
                            continue;
                        };
                        match normalize_chunk_text(
                            raw,
                            style.preserve_space,
                            !builder.has_text,
                            builder.prev_ws,
                            self.remaining_text_bytes(),
                        ) {
                            Ok(s) => s,
                            Err(err) => {
                                res = Err(err);
                                break;
                            }
                        }
                    };
                    if normalized.is_empty() {
                        continue;
                    }
                    let y_offset =
                        builder.cur_dy + baseline_align_offset(style) + style.baseline_shift;
                    let dx = std::mem::take(&mut builder.pending_dx);
                    let fill = self.resolve_fill(style).map(|mut f| {
                        f.opacity *= style.opacity;
                        f
                    });
                    let stroke = self.resolve_stroke(style).map(|mut s| {
                        s.opacity *= style.opacity;
                        s
                    });
                    builder.has_text = true;
                    builder.prev_ws = !style.preserve_space && normalized.ends_with(' ');
                    builder.spans.push(RawTextSpan {
                        span: TextSpan {
                            text: normalized,
                            dx,
                            y_offset,
                            font_family: style.font_family.clone(),
                            font_size: style.font_size,
                            bold: style.bold,
                            italic: style.italic,
                            fill,
                            stroke,
                        },
                        preserve_space: style.preserve_space,
                    });
                }
                EitherText::Elem(cid) => {
                    let is_inline_text = self.nodes.get(cid).is_some_and(|n| {
                        n.tag.eq_ignore_ascii_case("tspan") || n.tag.eq_ignore_ascii_case("a")
                    });
                    if !is_inline_text {
                        continue;
                    }
                    if depth + 1 > self.limits.max_depth {
                        res = Err(limit_err("max_depth"));
                        break;
                    }
                    if let Err(err) = self.charge_visit() {
                        res = Err(err);
                        break;
                    }
                    let tprops = self.collect_properties(cid);
                    if tprops
                        .get("display")
                        .is_some_and(|v| v.eq_ignore_ascii_case("none"))
                    {
                        continue;
                    }
                    let tstyle = apply_properties(style, &tprops);
                    let (explicit_x, explicit_y, dx, dy) = {
                        let Some(tnode) = self.nodes.get(cid) else {
                            continue;
                        };
                        let x = tnode
                            .attr("x")
                            .and_then(|v| parse_first_length(v, self.viewport_w, tstyle.font_size));
                        let y = tnode
                            .attr("y")
                            .and_then(|v| parse_first_length(v, self.viewport_h, tstyle.font_size));
                        let dx = tnode
                            .attr("dx")
                            .and_then(|v| parse_first_length(v, self.viewport_w, tstyle.font_size))
                            .unwrap_or(0.0);
                        let dy = tnode
                            .attr("dy")
                            .and_then(|v| parse_first_length(v, self.viewport_h, tstyle.font_size))
                            .unwrap_or(0.0);
                        (x, y, dx, dy)
                    };
                    if explicit_x.is_some() || explicit_y.is_some() {
                        if let Err(err) =
                            self.flush_text_chunk(builder, style.clip.clone(), xform, items)
                        {
                            res = Err(err);
                            break;
                        }
                        let next_x = explicit_x.unwrap_or(builder.chunk_x) + dx;
                        let next_y = explicit_y.unwrap_or(builder.chunk_y + builder.cur_dy) + dy;
                        builder.chunk_x = next_x;
                        builder.chunk_y = next_y;
                        builder.chunk_anchor = tstyle.text_anchor;
                        builder.cur_dy = 0.0;
                        builder.pending_dx = 0.0;
                        builder.has_text = false;
                        builder.prev_ws = false;
                    } else {
                        builder.pending_dx += dx;
                        builder.cur_dy += dy;
                    }
                    if let Err(err) =
                        self.visit_text_children(cid, &tstyle, depth + 1, builder, xform, items)
                    {
                        res = Err(err);
                        break;
                    }
                }
            }
        }
        self.ancestors.pop();
        res
    }

    fn flush_text_chunk(
        &mut self,
        builder: &mut TextChunkBuilder,
        clip: Option<Arc<[ClipPath]>>,
        xform: Transform,
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        let mut raw_spans = std::mem::take(&mut builder.spans);
        // Trim trailing collapsible whitespace at the end of the text chunk.
        while let Some(last) = raw_spans.last_mut() {
            if last.preserve_space {
                break;
            }
            let trimmed_len = last
                .span
                .text
                .trim_end_matches(|c: char| c.is_ascii_whitespace())
                .len();
            if trimmed_len == 0 {
                raw_spans.pop();
            } else {
                last.span.text.truncate(trimmed_len);
                break;
            }
        }
        if raw_spans.is_empty() {
            return Ok(());
        }
        self.charge_item()?;
        for raw in &raw_spans {
            self.charge_text_bytes(raw.span.text.len())?;
        }
        if raw_spans.len() == 1 {
            let single = raw_spans.remove(0).span;
            items.push(Item::Text(TextItem {
                text: single.text,
                x: builder.chunk_x + single.dx,
                y: builder.chunk_y + single.y_offset,
                font_family: single.font_family,
                font_size: single.font_size,
                bold: single.bold,
                italic: single.italic,
                anchor: builder.chunk_anchor,
                fill: single.fill,
                stroke: single.stroke,
                transform: xform,
                clip,
            }));
        } else {
            items.push(Item::TextChunk(TextChunk {
                x: builder.chunk_x,
                y: builder.chunk_y,
                anchor: builder.chunk_anchor,
                spans: raw_spans.into_iter().map(|r| r.span).collect(),
                transform: xform,
                clip,
            }));
        }
        Ok(())
    }
}

struct RawTextSpan {
    span: TextSpan,
    preserve_space: bool,
}

struct TextChunkBuilder {
    chunk_x: f64,
    chunk_y: f64,
    chunk_anchor: TextAnchor,
    cur_dy: f64,
    pending_dx: f64,
    spans: Vec<RawTextSpan>,
    prev_ws: bool,
    has_text: bool,
}

fn baseline_align_offset(style: &StyleState) -> f64 {
    match style.dominant_baseline {
        BaselineAlign::Auto => 0.0,
        BaselineAlign::Central => style.font_size * 0.35,
        BaselineAlign::Hanging => style.font_size * 0.8,
        BaselineAlign::TextAfterEdge => -style.font_size * 0.2,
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

enum EitherText {
    TextIndex(usize),
    Elem(usize),
}

fn normalize_chunk_text(
    raw: &str,
    preserve_space: bool,
    strip_leading: bool,
    mut prev_ws: bool,
    max_bytes: usize,
) -> VecResult<String> {
    if raw.is_empty() {
        return Ok(String::new());
    }
    let mut out = String::with_capacity(raw.len().min(max_bytes.min(4096)));
    if preserve_space {
        let mut chars = raw.chars().peekable();
        while let Some(ch) = chars.next() {
            let mapped = if ch == '\r' {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                ' '
            } else if ch == '\n' || ch == '\t' {
                ' '
            } else {
                ch
            };
            if out.len().saturating_add(mapped.len_utf8()) > max_bytes {
                return Err(limit_err("max_text_bytes"));
            }
            out.push(mapped);
        }
        return Ok(out);
    }
    let mut started = !strip_leading;
    for ch in raw.chars() {
        if ch.is_ascii_whitespace() {
            if !started || prev_ws {
                continue;
            }
            if out.len() >= max_bytes {
                return Err(limit_err("max_text_bytes"));
            }
            out.push(' ');
            prev_ws = true;
        } else {
            if out.len().saturating_add(ch.len_utf8()) > max_bytes {
                return Err(limit_err("max_text_bytes"));
            }
            out.push(ch);
            started = true;
            prev_ws = false;
        }
    }
    Ok(out)
}

fn apply_properties(parent: &StyleState, props: &HashMap<String, String>) -> StyleState {
    let mut s = parent.clone();

    if let Some(v) = props.get("color")
        && let Some(c) = Color::parse(v)
    {
        s.color = c;
    }
    if let Some(v) = props.get("font-family")
        && !v.is_empty()
    {
        s.font_family = v.clone();
    }
    if let Some(v) = props.get("font-size")
        && let Some(sz) = parse_length(v, parent.font_size, parent.font_size)
        && sz > 0.0
    {
        s.font_size = sz;
    }
    if let Some(v) = props.get("font-weight") {
        let lower = v.to_ascii_lowercase();
        s.bold = match lower.as_str() {
            "bold" | "bolder" => true,
            "normal" | "lighter" => false,
            _ => lower.parse::<u32>().is_ok_and(|w| w >= 600),
        };
    }
    if let Some(v) = props.get("font-style") {
        let lower = v.to_ascii_lowercase();
        s.italic = matches!(lower.as_str(), "italic" | "oblique");
    }
    if let Some(v) = props.get("text-anchor") {
        match v.to_ascii_lowercase().as_str() {
            "start" => s.text_anchor = TextAnchor::Start,
            "middle" => s.text_anchor = TextAnchor::Middle,
            "end" => s.text_anchor = TextAnchor::End,
            _ => {}
        }
    }
    if let Some(v) = props.get("dominant-baseline") {
        match v.to_ascii_lowercase().as_str() {
            "central" | "middle" | "mathematical" => s.dominant_baseline = BaselineAlign::Central,
            "hanging" | "text-before-edge" => s.dominant_baseline = BaselineAlign::Hanging,
            "text-after-edge" | "ideographic" => s.dominant_baseline = BaselineAlign::TextAfterEdge,
            "auto" | "alphabetic" | "baseline" => s.dominant_baseline = BaselineAlign::Auto,
            _ => {}
        }
    }
    if let Some(v) = props.get("baseline-shift") {
        let lower = v.trim().to_ascii_lowercase();
        let shift = match lower.as_str() {
            "baseline" => Some(0.0),
            "sub" => Some(s.font_size * 0.28),
            "super" => Some(-s.font_size * 0.4),
            _ => parse_length(&lower, s.font_size, s.font_size).map(|len| -len),
        };
        if let Some(delta) = shift {
            if lower == "baseline" {
                s.baseline_shift = 0.0;
            } else {
                s.baseline_shift += delta;
            }
        }
    }
    if let Some(v) = props.get("xml:space") {
        match v.trim().to_ascii_lowercase().as_str() {
            "preserve" => s.preserve_space = true,
            "default" => s.preserve_space = false,
            _ => {}
        }
    }
    if let Some(v) = props.get("white-space") {
        match v.trim().to_ascii_lowercase().as_str() {
            "pre" | "pre-wrap" | "break-spaces" => s.preserve_space = true,
            "normal" | "nowrap" => s.preserve_space = false,
            _ => {}
        }
    }
    if let Some(v) = props.get("visibility") {
        match v.to_ascii_lowercase().as_str() {
            "hidden" | "collapse" => s.visible = false,
            "visible" => s.visible = true,
            _ => {}
        }
    }
    if let Some(v) = props.get("fill") {
        s.fill = parse_paint_spec(v);
    }
    if let Some(v) = props.get("fill-opacity")
        && let Some(op) = parse_fraction(v)
    {
        s.fill_opacity = op.clamp(0.0, 1.0);
    }
    if let Some(v) = props.get("fill-rule") {
        match v.to_ascii_lowercase().as_str() {
            "evenodd" => s.fill_rule = FillRule::EvenOdd,
            "nonzero" => s.fill_rule = FillRule::NonZero,
            _ => {}
        }
    }
    if let Some(v) = props.get("stroke") {
        s.stroke = parse_paint_spec(v);
    }
    if let Some(v) = props.get("stroke-width")
        && let Some(w) = parse_length(v, 100.0, s.font_size)
        && w >= 0.0
    {
        s.stroke_width = w;
    }
    if let Some(v) = props.get("stroke-opacity")
        && let Some(op) = parse_fraction(v)
    {
        s.stroke_opacity = op.clamp(0.0, 1.0);
    }
    if let Some(v) = props.get("stroke-linecap") {
        match v.to_ascii_lowercase().as_str() {
            "butt" => s.stroke_linecap = LineCap::Butt,
            "round" => s.stroke_linecap = LineCap::Round,
            "square" => s.stroke_linecap = LineCap::Square,
            _ => {}
        }
    }
    if let Some(v) = props.get("stroke-linejoin") {
        match v.to_ascii_lowercase().as_str() {
            "miter" => s.stroke_linejoin = LineJoin::Miter,
            "round" => s.stroke_linejoin = LineJoin::Round,
            "bevel" => s.stroke_linejoin = LineJoin::Bevel,
            _ => {}
        }
    }
    if let Some(v) = props.get("stroke-miterlimit")
        && let Ok(ml) = v.trim().parse::<f64>()
        && ml.is_finite()
        && ml >= 1.0
    {
        s.stroke_miterlimit = ml;
    }
    if let Some(v) = props.get("stroke-dasharray") {
        if v.eq_ignore_ascii_case("none") {
            s.stroke_dasharray.clear();
        } else {
            let mut cur = Cursor::new(v);
            let mut dashes = Vec::new();
            let mut valid = true;
            while let Some(d) = cur.next_number() {
                if !d.is_finite() || d < 0.0 {
                    valid = false;
                    break;
                }
                dashes.push(d);
                if dashes.len() >= 128 {
                    break;
                }
            }
            if valid && !dashes.is_empty() && dashes.iter().sum::<f64>() > 0.0 {
                s.stroke_dasharray = dashes;
            } else if !valid {
                s.stroke_dasharray.clear();
            }
        }
    }
    if let Some(v) = props.get("stroke-dashoffset")
        && let Some(off) = parse_length(v, 100.0, s.font_size)
    {
        s.stroke_dashoffset = off;
    }
    if let Some(v) = props.get("opacity")
        && let Some(op) = parse_fraction(v)
    {
        s.opacity = (parent.opacity * op.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    }
    s
}

fn parse_paint_spec(raw: &str) -> Option<PaintSpec> {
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

fn extract_url_id(raw: &str) -> Option<String> {
    let (prefix, after) = raw.trim().split_once('(')?;
    if !prefix.trim().eq_ignore_ascii_case("url") {
        return None;
    }
    let (inner, _) = after.split_once(')')?;
    let inner = inner.trim().trim_matches(|c| c == '\'' || c == '"');
    inner.strip_prefix('#').map(str::to_owned)
}

fn parse_view_box(raw: &str) -> Option<[f64; 4]> {
    let mut cur = Cursor::new(raw);
    let x = cur.next_number()?;
    let y = cur.next_number()?;
    let w = cur.next_number()?;
    let h = cur.next_number()?;
    (w > 0.0 && h > 0.0).then_some([x, y, w, h])
}

fn parse_first_length(raw: &str, ref_len: f64, font_size: f64) -> Option<f64> {
    let first = raw
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .find(|s| !s.is_empty())?;
    parse_length(first, ref_len, font_size)
}

fn parse_length(raw: &str, ref_len: f64, font_size: f64) -> Option<f64> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(s) = t.strip_suffix('%') {
        let val: f64 = s.trim().parse().ok()?;
        let out = (val / 100.0) * ref_len;
        return out.is_finite().then_some(out);
    }
    let (num_str, factor) = if let Some(s) = t.strip_suffix("px") {
        (s, 1.0)
    } else if let Some(s) = t.strip_suffix("pt") {
        (s, 96.0 / 72.0)
    } else if let Some(s) = t.strip_suffix("pc") {
        (s, 16.0)
    } else if let Some(s) = t.strip_suffix("in") {
        (s, 96.0)
    } else if let Some(s) = t.strip_suffix("cm") {
        (s, 96.0 / 2.54)
    } else if let Some(s) = t.strip_suffix("mm") {
        (s, 96.0 / 25.4)
    } else if let Some(s) = t.strip_suffix("em") {
        (s, font_size)
    } else if let Some(s) = t.strip_suffix("ex") {
        (s, font_size * 0.5)
    } else {
        (t, 1.0)
    };
    let val: f64 = num_str.trim().parse().ok()?;
    let out = val * factor;
    out.is_finite().then_some(out)
}

fn parse_fraction(raw: &str) -> Option<f64> {
    let t = raw.trim();
    let val = if let Some(pct) = t.strip_suffix('%') {
        pct.trim().parse::<f64>().ok()? / 100.0
    } else {
        t.parse::<f64>().ok()?
    };
    val.is_finite().then_some(val)
}

fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some((before, after)) = rest.split_once("/*") {
        out.push_str(before);
        if let Some((_, tail)) = after.split_once("*/") {
            rest = tail;
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn skip_css_at_rule(rest: &str) -> &str {
    let mut depth = 0usize;
    for (i, &b) in rest.as_bytes().iter().enumerate() {
        match b {
            b';' if depth == 0 => return rest.get(i + 1..).unwrap_or(""),
            b'{' => depth += 1,
            b'}' => {
                if depth <= 1 {
                    return rest.get(i + 1..).unwrap_or("");
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    ""
}

fn parse_style_decls(input: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for decl in input.split(';') {
        let Some((k, v)) = decl.split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        let val = val
            .strip_suffix("!important")
            .map_or(val, str::trim)
            .to_owned();
        if !key.is_empty() && !val.is_empty() {
            out.push((key, val));
        }
    }
    out
}

fn parse_atom_selector(raw: &str) -> Option<SimpleSelector> {
    let sel = raw.trim();
    if sel.is_empty()
        || sel
            .contains(|c: char| c.is_ascii_whitespace() || matches!(c, '>' | '+' | '~' | '[' | ':'))
    {
        return None;
    }
    if let Some(id) = sel.strip_prefix('#') {
        return (!id.is_empty()).then(|| SimpleSelector::Id(id.to_owned()));
    }
    if let Some(cls) = sel.strip_prefix('.') {
        return (!cls.is_empty()).then(|| SimpleSelector::Class(cls.to_owned()));
    }
    if let Some((tag, cls)) = sel.split_once('.') {
        if !tag.is_empty() && !cls.is_empty() && !cls.contains('.') {
            return Some(SimpleSelector::TagClass(tag.to_owned(), cls.to_owned()));
        }
        return None;
    }
    Some(SimpleSelector::Tag(sel.to_owned()))
}

fn parse_simple_selector(raw: &str) -> Option<Selector> {
    let sel = raw.trim();
    if sel.is_empty() || sel.contains(['+', '~', '[', ':']) {
        return None;
    }
    let mut parts: Vec<(Option<Combinator>, SimpleSelector)> = Vec::new();
    let mut pending_comb: Option<Combinator> = None;
    let mut token = String::new();
    let flush = |token: &mut String,
                 pending_comb: &mut Option<Combinator>,
                 parts: &mut Vec<(Option<Combinator>, SimpleSelector)>|
     -> Option<()> {
        if token.is_empty() {
            return Some(());
        }
        let atom = parse_atom_selector(token)?;
        token.clear();
        let comb = if parts.is_empty() {
            None
        } else {
            Some(pending_comb.take().unwrap_or(Combinator::Descendant))
        };
        parts.push((comb, atom));
        Some(())
    };
    for ch in sel.chars() {
        if ch == '>' {
            flush(&mut token, &mut pending_comb, &mut parts)?;
            if parts.is_empty() || pending_comb == Some(Combinator::Child) {
                return None;
            }
            pending_comb = Some(Combinator::Child);
        } else if ch.is_ascii_whitespace() {
            flush(&mut token, &mut pending_comb, &mut parts)?;
            if !parts.is_empty() && pending_comb.is_none() {
                pending_comb = Some(Combinator::Descendant);
            }
        } else {
            token.push(ch);
        }
    }
    flush(&mut token, &mut pending_comb, &mut parts)?;
    if parts.is_empty() || pending_comb == Some(Combinator::Child) {
        return None;
    }
    Some(Selector { parts })
}

fn transform_path(segs: &mut [PathSeg], xform: Transform) {
    for seg in segs {
        match seg {
            PathSeg::MoveTo(x, y) | PathSeg::LineTo(x, y) => {
                (*x, *y) = xform.apply(*x, *y);
            }
            PathSeg::QuadTo(x1, y1, x, y) => {
                (*x1, *y1) = xform.apply(*x1, *y1);
                (*x, *y) = xform.apply(*x, *y);
            }
            PathSeg::CubicTo(x1, y1, x2, y2, x, y) => {
                (*x1, *y1) = xform.apply(*x1, *y1);
                (*x2, *y2) = xform.apply(*x2, *y2);
                (*x, *y) = xform.apply(*x, *y);
            }
            PathSeg::Close => {}
        }
    }
}

/// Computes the endpoint position and tangent angle (radians) at the start or
/// end of a path, for orienting SVG markers.
fn path_endpoint_tangent(segs: &[PathSeg], at_start: bool) -> Option<(f64, f64, f64)> {
    let mut points = Vec::new();
    let mut cur = (0.0, 0.0);
    let mut start = (0.0, 0.0);
    for &seg in segs {
        match seg {
            PathSeg::MoveTo(x, y) => {
                cur = (x, y);
                start = (x, y);
                points.push((x, y));
            }
            PathSeg::LineTo(x, y) => {
                cur = (x, y);
                points.push((x, y));
            }
            PathSeg::QuadTo(x1, y1, x, y) => {
                points.push((x1, y1));
                cur = (x, y);
                points.push((x, y));
            }
            PathSeg::CubicTo(x1, y1, x2, y2, x, y) => {
                points.push((x1, y1));
                points.push((x2, y2));
                cur = (x, y);
                points.push((x, y));
            }
            PathSeg::Close => {
                cur = start;
                points.push(start);
            }
        }
    }
    let _ = cur;
    if points.len() < 2 {
        return None;
    }
    if at_start {
        let p0 = points[0];
        let p1 = points
            .iter()
            .skip(1)
            .copied()
            .find(|p| (p.0 - p0.0).hypot(p.1 - p0.1) > 1e-9)?;
        Some((p0.0, p0.1, (p1.1 - p0.1).atan2(p1.0 - p0.0)))
    } else {
        let pn = *points.last()?;
        let prev = points
            .iter()
            .rev()
            .skip(1)
            .copied()
            .find(|p| (pn.0 - p.0).hypot(pn.1 - p.1) > 1e-9)?;
        Some((pn.0, pn.1, (pn.1 - prev.1).atan2(pn.0 - prev.0)))
    }
}
