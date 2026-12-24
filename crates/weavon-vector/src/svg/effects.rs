use std::collections::HashMap;

use crate::VecResult;
use crate::scene::{
    ClipPath, Color, CompositeOperator, Extent, FillRule, Filter, FilterEffect, FilterInput,
    FilterPrimitive, GradientUnits, Group, Item, Mask, MaskKind, Transform, items_bounds,
};
use crate::svg_path::{Cursor, obb_transform, rect_path};

use super::paint::{server_length, units_or};
use super::style::{StyleState, apply_properties, extract_url_id, parse_fraction};
use super::{Node, SvgParser, is_none, push_clip};

const MAX_FILTER_PRIMITIVES: usize = 64;

pub(super) struct Effects {
    filter: Option<usize>,
    mask: Option<usize>,
    bbox_clip_id: Option<String>,
}

impl Effects {
    fn owns_style(&self) -> bool {
        self.filter.is_some() || self.mask.is_some()
    }

    pub(super) fn content_style(&self, style: &StyleState) -> StyleState {
        let mut style = style.clone();
        if self.owns_style() {
            style.clip = None;
            style.opacity = 1.0;
        }
        style
    }
}

impl SvgParser<'_> {
    pub(super) fn element_effects(
        &mut self,
        tag: &str,
        props: &HashMap<String, String>,
        bbox_clip_id: Option<&str>,
    ) -> Option<Effects> {
        let filter = self.effect_element(props, "filter");
        let mask = self.effect_element(props, "mask");
        let is_shape = matches!(
            tag,
            "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "path"
        );
        let clip = bbox_clip_id
            .filter(|_| !is_shape || filter.is_some() || mask.is_some())
            .map(str::to_owned);
        (filter.is_some() || mask.is_some() || clip.is_some()).then_some(Effects {
            filter,
            mask,
            bbox_clip_id: clip,
        })
    }

    fn effect_element(&mut self, props: &HashMap<String, String>, name: &str) -> Option<usize> {
        let value = props.get(name).filter(|_| !is_none(props, name))?;
        let target = extract_url_id(value)
            .and_then(|id| self.ids.get(&id).copied())
            .filter(|&id| {
                self.draws_effects && self.nodes.get(id).is_some_and(|node| node.tag == name)
            });
        if target.is_none() {
            self.note_unsupported(name, &weavon_ast::join_text!(name, "=\"", value, "\""));
        }
        target
    }

    pub(super) fn group(
        &mut self,
        effects: &Effects,
        items: Vec<Item>,
        style: &StyleState,
        xform: Transform,
        depth: usize,
    ) -> VecResult<Option<Item>> {
        let Some(user_from_scene) = xform.inverse().filter(|_| !items.is_empty()) else {
            return Ok(None);
        };
        let bounds = items_bounds(&items, user_from_scene, Extent::Geometry);
        let mut group = Group {
            items,
            filter: None,
            clip: None,
            mask: None,
            opacity: 1.0,
        };
        if effects.owns_style() {
            group.clip = style.clip.clone();
            group.opacity = style.opacity;
        }
        if let Some(id) = &effects.bbox_clip_id
            && let Some(clip) = self.resolve_obb_clip(id, bounds, xform, depth)?
        {
            group.clip = Some(push_clip(&group.clip, clip));
        }
        if let Some(id) = effects.filter {
            group.filter = self.resolve_filter(id, xform, bounds);
            if let Some(filter) = &group.filter {
                group.clip = Some(push_clip(&group.clip, rect_clip(filter.region, xform)));
            }
        }
        if let Some(id) = effects.mask
            && let Some((mask, region)) = self.resolve_mask(id, xform, bounds, depth)?
        {
            group.clip = Some(push_clip(&group.clip, rect_clip(region, xform)));
            group.mask = Some(mask);
        }
        self.charge_item()?;
        Ok(Some(Item::Group(group)))
    }

    fn resolve_mask(
        &mut self,
        node_id: usize,
        xform: Transform,
        bounds: Option<[f64; 4]>,
        depth: usize,
    ) -> VecResult<Option<(Mask, [f64; 4])>> {
        if self.mask_stack.contains(&node_id) {
            return Ok(None);
        }
        let Some(node) = self.nodes.get(node_id) else {
            return Ok(None);
        };
        let region = self.effect_region(node, "maskUnits", bounds);
        let content_units = units_or(node.attr("maskContentUnits"), GradientUnits::UserSpaceOnUse);
        let content_xform = xform.multiply(obb_transform(content_units, bounds));
        let props = self.collect_properties(node_id);
        let kind = match props.get("mask-type").map(String::as_str) {
            Some("alpha") => MaskKind::Alpha,
            _ => MaskKind::Luminance,
        };
        let mut style = apply_properties(&StyleState::default(), &props);
        style.opacity = 1.0;
        let bbox_clip = self.apply_clip_path(&props, xform, depth, &mut style)?;

        self.mask_stack.push(node_id);
        let ancestors = std::mem::take(&mut self.ancestors);
        let mut items = Vec::new();
        let mut res = self.visit_children(node_id, &style, content_xform, depth, &mut items);
        let mask = self.effect_element(&props, "mask");
        if res.is_ok() && (mask.is_some() || bbox_clip.is_some()) {
            let effects = Effects {
                filter: None,
                mask,
                bbox_clip_id: bbox_clip,
            };
            style.clip = None;
            match self.group(
                &effects,
                std::mem::take(&mut items),
                &style,
                xform,
                depth + 1,
            ) {
                Ok(group) => items.extend(group),
                Err(error) => res = Err(error),
            }
        }
        self.ancestors = ancestors;
        self.mask_stack.pop();
        res?;
        Ok(Some((Mask { items, kind }, region)))
    }

    fn effect_region(&self, node: &Node, units: &str, bounds: Option<[f64; 4]>) -> [f64; 4] {
        let units = units_or(node.attr(units), GradientUnits::ObjectBoundingBox);
        let defaults = ["-10%", "-10%", "120%", "120%"];
        self.region(node, units, bounds, |index| {
            server_length(defaults.get(index)?, units, self.viewport_length(index))
        })
    }

    fn viewport_length(&self, index: usize) -> f64 {
        if index.is_multiple_of(2) {
            self.viewport_w
        } else {
            self.viewport_h
        }
    }

    fn region(
        &self,
        node: &Node,
        units: GradientUnits,
        bounds: Option<[f64; 4]>,
        default: impl Fn(usize) -> Option<f64>,
    ) -> [f64; 4] {
        let mut index = 0;
        let [x, y, w, h] = ["x", "y", "width", "height"].map(|name| {
            let value = node
                .attr(name)
                .and_then(|raw| server_length(raw, units, self.viewport_length(index)))
                .or_else(|| default(index));
            index += 1;
            value.unwrap_or(0.0)
        });
        let [sx, _, _, sy, dx, dy] = obb_transform(units, bounds).0;
        [dx + x * sx, dy + y * sy, w * sx, h * sy]
    }

    fn resolve_filter(
        &mut self,
        node_id: usize,
        xform: Transform,
        bounds: Option<[f64; 4]>,
    ) -> Option<Filter> {
        let node = self.nodes.get(node_id)?;
        let mut chain = FilterChain {
            region: self.effect_region(node, "filterUnits", bounds),
            units: units_or(node.attr("primitiveUnits"), GradientUnits::UserSpaceOnUse),
            bounds,
            names: Vec::new(),
            primitives: Vec::new(),
        };
        let inherited = self.collect_properties(node_id);
        for child in self.element_children(node_id) {
            if self.add_primitive(&mut chain, child, &inherited).is_none() {
                let tag = self.nodes.get(child).map(|n| n.tag.clone());
                self.note_unsupported(
                    "filter",
                    &weavon_ast::join_text!(
                        "the filter primitive <",
                        tag.unwrap_or_default(),
                        "> or one of its values is not supported"
                    ),
                );
                return None;
            }
        }
        if chain.primitives.is_empty() {
            self.note_unsupported("filter", "a filter without primitives is not supported");
            return None;
        }
        Some(Filter {
            region: chain.region,
            transform: xform,
            primitives: chain.primitives,
        })
    }

    fn add_primitive(
        &self,
        chain: &mut FilterChain,
        node_id: usize,
        inherited: &HashMap<String, String>,
    ) -> Option<()> {
        let node = self.nodes.get(node_id)?;
        if matches!(node.tag.as_str(), "title" | "desc" | "metadata") {
            return Some(());
        }
        if chain.primitives.len() >= MAX_FILTER_PRIMITIVES {
            return None;
        }
        let props = self.collect_properties(node_id);
        let space = "color-interpolation-filters";
        let space = props.get(space).or_else(|| inherited.get(space));
        let linear = !space.is_some_and(|space| space.eq_ignore_ascii_case("sRGB"));
        let has_region = ["x", "y", "width", "height"].map(|name| node.attr(name).is_some());
        let region = has_region.contains(&true).then(|| {
            let [x, y, w, h] = chain.region;
            let [sx, _, _, sy, dx, dy] = obb_transform(chain.units, chain.bounds).0;
            let default = [(x - dx) / sx, (y - dy) / sy, w / sx, h / sy];
            self.region(node, chain.units, chain.bounds, |index| {
                default.get(index).copied()
            })
        });
        let number = |name| -> Option<f64> {
            let value: f64 = node.attr(name)?.trim().parse().ok()?;
            value.is_finite().then_some(value)
        };
        let flood = || {
            let color = props.get("flood-color").and_then(|v| Color::parse(v));
            let opacity = props.get("flood-opacity").and_then(|v| parse_fraction(v));
            let color = color.unwrap_or(Color::BLACK);
            FilterEffect::Flood(color.with_opacity(opacity.unwrap_or(1.0)))
        };
        let offset = |default| {
            chain.lengths([
                number("dx").unwrap_or(default),
                number("dy").unwrap_or(default),
            ])
        };
        let deviation = |default| {
            let mut numbers = Cursor::new(node.attr("stdDeviation").unwrap_or(""));
            let x = numbers.next_number().unwrap_or(default);
            let y = numbers.next_number().unwrap_or(x);
            chain.lengths([x, y]).map(|v| v.max(0.0))
        };
        let input = chain.input(node.attr("in"));
        let effect = weavon_ast::match_name! { node.tag.as_str(),
            "fegaussianblur" => FilterEffect::Blur(input?, deviation(0.0)),
            "feoffset" => FilterEffect::Offset(input?, offset(0.0)),
            "fecolormatrix" => FilterEffect::ColorMatrix(input?, color_matrix(node)?),
            "feflood" => flood(),
            "fecomposite" | "feblend" => {
                let backdrop = chain.input(node.attr("in2"))?;
                composite(node, input?, backdrop, number)?
            },
            "femerge" => {
                let nodes = self.element_children(node_id);
                let inputs = nodes.iter().filter_map(|id| self.nodes.get(*id));
                let inputs = inputs.map(|node| chain.input(node.attr("in")));
                FilterEffect::Merge(inputs.collect::<Option<_>>()?)
            },
            "fedropshadow" => {
                let (deviation, offset) = (deviation(2.0), offset(2.0));
                let shape = chain.push(FilterEffect::Blur(input?, deviation), linear, None);
                let shape = chain.push(FilterEffect::Offset(shape, offset), linear, None);
                let color = chain.push(flood(), linear, None);
                let operator = CompositeOperator::In;
                let shadow = chain.push(
                    FilterEffect::Composite { input: color, backdrop: shape, operator },
                    linear,
                    None,
                );
                FilterEffect::Merge(vec![shadow, input?])
            },
            _ => return None,
        };
        let result = chain.push(effect, linear, region);
        if let Some(name) = node.attr("result") {
            chain.names.push((name.to_owned(), result));
        }
        Some(())
    }
}

struct FilterChain {
    region: [f64; 4],
    units: GradientUnits,
    bounds: Option<[f64; 4]>,
    names: Vec<(String, FilterInput)>,
    primitives: Vec<FilterPrimitive>,
}

impl FilterChain {
    fn push(
        &mut self,
        effect: FilterEffect,
        linear_rgb: bool,
        region: Option<[f64; 4]>,
    ) -> FilterInput {
        self.primitives.push(FilterPrimitive {
            effect,
            linear_rgb,
            region,
        });
        FilterInput::Result(self.primitives.len() - 1)
    }

    fn lengths(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let [sx, _, _, sy, ..] = obb_transform(self.units, self.bounds).0;
        [x * sx, y * sy]
    }

    /// An unknown name means the previous result.
    fn input(&self, name: Option<&str>) -> Option<FilterInput> {
        let previous = match self.primitives.len() {
            0 => FilterInput::SourceGraphic,
            count => FilterInput::Result(count - 1),
        };
        let name = name.unwrap_or("").trim();
        match name {
            "SourceGraphic" => Some(FilterInput::SourceGraphic),
            "SourceAlpha" => Some(FilterInput::SourceAlpha),
            "BackgroundImage" | "BackgroundAlpha" | "FillPaint" | "StrokePaint" => None,
            _ => {
                let known = self.names.iter().rev().find(|(known, _)| known == name);
                Some(known.map_or(previous, |(_, result)| *result))
            }
        }
    }
}

fn composite(
    node: &Node,
    input: FilterInput,
    backdrop: FilterInput,
    number: impl Fn(&'static str) -> Option<f64>,
) -> Option<FilterEffect> {
    let name = if node.tag == "feblend" {
        "mode"
    } else {
        "operator"
    };
    let operator = weavon_ast::match_name! { node.attr(name).unwrap_or("over").trim(),
        "over" | "normal" => return Some(FilterEffect::Merge(vec![backdrop, input])),
        "in" => CompositeOperator::In,
        "out" => CompositeOperator::Out,
        "atop" => CompositeOperator::Atop,
        "xor" => CompositeOperator::Xor,
        "lighter" => CompositeOperator::Lighter,
        "arithmetic" => {
            let k = ["k1", "k2", "k3", "k4"].map(|name| number(name).unwrap_or(0.0));
            CompositeOperator::Arithmetic(k)
        },
        _ => return None,
    };
    Some(FilterEffect::Composite {
        input,
        backdrop,
        operator,
    })
}

/// The share of each channel in the luminance, as SVG rounds it for `feColorMatrix`.
const LUMINANCE: [f64; 3] = [0.213, 0.715, 0.072];

fn color_matrix(node: &Node) -> Option<[f64; 20]> {
    let mut values = Cursor::new(node.attr("values").unwrap_or(""));
    weavon_ast::match_name! { node.attr("type").unwrap_or("matrix").trim(),
        "matrix" => {
            let mut matrix = [0.0; 20];
            if values.is_eof() {
                return Some(hue_and_saturation(1.0, 0.0));
            }
            for value in &mut matrix {
                *value = values.next_number()?;
            }
            Some(matrix)
        },
        "saturate" => Some(hue_and_saturation(values.next_number().unwrap_or(1.0), 0.0)),
        "hueRotate" => {
            let (sin, cos) = values.next_number().unwrap_or(0.0).to_radians().sin_cos();
            Some(hue_and_saturation(cos, sin))
        },
        "luminanceToAlpha" => {
            let mut matrix = [0.0; 20];
            [matrix[15], matrix[16], matrix[17]] = [0.2125, 0.7154, 0.0721];
            Some(matrix)
        },
        _ => None,
    }
}

/// Returns `luminance + cos * (identity - luminance) + sin * rotation`. With
/// `sin` at 0, `cos` is the saturation.
fn hue_and_saturation(cos: f64, sin: f64) -> [f64; 20] {
    const ROTATION: [[f64; 3]; 3] = [
        [-0.213, -0.715, 0.928],
        [0.143, 0.140, -0.283],
        [-0.787, 0.715, 0.072],
    ];
    let mut matrix = [0.0; 20];
    let (rows, _) = matrix.as_chunks_mut::<5>();
    for (index, (row, rotation)) in rows.iter_mut().zip(ROTATION).enumerate() {
        for (column, (cell, share)) in row.iter_mut().zip(LUMINANCE).enumerate() {
            let same = if index == column { 1.0 } else { 0.0 };
            let turn = rotation.get(column).copied().unwrap_or(0.0);
            *cell = share + cos * (same - share) + sin * turn;
        }
    }
    matrix[18] = 1.0;
    matrix
}

pub(super) fn rect_clip([x, y, w, h]: [f64; 4], transform: Transform) -> ClipPath {
    ClipPath {
        paths: [(rect_path(x, y, w, h, 0.0, 0.0), FillRule::NonZero)].into(),
        transform,
    }
}
