//! Shapes, fills and lines.

use weavon_archive::xml::XmlElement;
use weavon_pptx_scene::Limits;
use weavon_pptx_scene::color::{ColorSource, ColorTransform, Rgb, SchemeColor};
use weavon_pptx_scene::geometry::{Angle, Emu, Flip, Point, Rect, Size, Xfrm};
use weavon_pptx_scene::source::*;
use weavon_pptx_scene::units::Percent;

use super::{Scope, flag, relation, table, text};

#[inline(never)]
pub(super) fn attr_i64(element: &XmlElement, name: &str) -> Option<i64> {
    element.attr_unqualified(name)?.trim().parse().ok()
}

#[inline(never)]
pub(super) fn attr_emu(element: &XmlElement, name: &str) -> Option<Emu> {
    Emu::parse(element.attr_unqualified(name)?).ok()
}

#[inline(never)]
pub(super) fn attr_angle(element: &XmlElement, name: &str) -> Option<Angle> {
    Angle::parse(element.attr_unqualified(name)?).ok()
}

#[inline(never)]
pub(super) fn attr_percent(element: &XmlElement, name: &str) -> Option<Percent> {
    Percent::parse(element.attr_unqualified(name)?).ok()
}

#[inline(never)]
pub(super) fn attr_u32(element: &XmlElement, name: &str) -> Option<u32> {
    u32::try_from(attr_i64(element, name)?).ok()
}

#[inline(never)]
pub(super) fn attr_i32(element: &XmlElement, name: &str) -> Option<i32> {
    i32::try_from(attr_i64(element, name)?).ok()
}

#[inline(never)]
pub(super) fn attr_u8(element: &XmlElement, name: &str) -> Option<u8> {
    u8::try_from(attr_i64(element, name)?).ok()
}

pub(super) fn size(source: &XmlElement) -> Size {
    Size::new(
        attr_emu(source, "cx").unwrap_or_default(),
        attr_emu(source, "cy").unwrap_or_default(),
    )
}

fn point(source: &XmlElement) -> Point {
    Point::new(
        attr_emu(source, "x").unwrap_or_default(),
        attr_emu(source, "y").unwrap_or_default(),
    )
}

/// The content of `mc:AlternateContent` to read. It is the fallback, because the
/// choice needs a feature that this reader does not have. Another element has no
/// alternatives.
fn shown(source: &XmlElement) -> &XmlElement {
    if &*source.name.local != "AlternateContent" {
        return source;
    }
    let fallback = source.child_local("Fallback");
    let usable = fallback.filter(|part| part.elements().next().is_some());
    let part = usable
        .or_else(|| source.child_local("Choice"))
        .unwrap_or(source);
    match part.child_local("oleObj") {
        Some(object) => object,
        None => part,
    }
}

/// The elements of a shape tree.
pub(super) fn elements(tree: &XmlElement, scope: &Scope<'_>, next: &mut u32) -> Vec<Element> {
    children(tree, scope, next, 0, false)
}

#[inline(never)]
fn children(
    tree: &XmlElement,
    scope: &Scope<'_>,
    next: &mut u32,
    depth: usize,
    in_diagram: bool,
) -> Vec<Element> {
    if depth > Limits::MAX_GROUP_DEPTH {
        return Vec::new();
    }
    let mut found = Vec::new();
    for child in tree.elements() {
        if &*child.name.local == "AlternateContent" {
            found.extend(children(shown(child), scope, next, depth + 1, in_diagram));
        } else {
            found.extend(element(child, scope, next, depth, in_diagram));
        }
    }
    found
}

#[inline(never)]
fn element(
    source: &XmlElement,
    scope: &Scope<'_>,
    next: &mut u32,
    depth: usize,
    in_diagram: bool,
) -> Option<Element> {
    let look = source
        .child_local("spPr")
        .or_else(|| source.child_local("grpSpPr"));
    let place = source
        .child_local("xfrm")
        .or_else(|| look?.child_local("xfrm"));
    let id = *next;
    *next = next.checked_add(1)?;
    let kind = match &*source.name.local {
        "sp" | "cxnSp" => ElementKind::Shape(Box::new(shape(source, scope))),
        "pic" => ElementKind::Picture(Box::new(Picture {
            image: image(source.child_local("blipFill")?, scope)?,
            geometry: look.and_then(|look| geometry(look, scope)),
            line: look
                .and_then(|look| look.child_local("ln"))
                .map(|own| line(own, scope)),
        })),
        "grpSp" => ElementKind::Group(Group {
            child_box: place.map(child_box).unwrap_or_default(),
            fill: look.and_then(|look| fill(look, scope)),
            children: children(source, scope, next, depth + 1, in_diagram),
        }),
        "graphicFrame" => graphic(source, place, scope, next, depth, in_diagram)?,
        _ => return None,
    };
    let mut info = None;
    let mut place_holder = None;
    for part in source.elements() {
        if info.is_none() {
            info = part.child_local("cNvPr");
        }
        if place_holder.is_none() {
            place_holder = part.child_local("nvPr").and_then(|nv| nv.child_local("ph"));
        }
    }
    let text = |name| {
        info.and_then(|info| info.attr_unqualified(name))
            .unwrap_or_default()
    };
    let (xfrm, inherited_bounds) = match place {
        Some(place) => {
            let (transform, inherited) = xfrm(place);
            (Some(transform), inherited)
        }
        None => (None, InheritedBounds::None),
    };
    Some(Element {
        source: id,
        name: text("name").to_owned(),
        description: text("descr").to_owned(),
        hidden: info
            .and_then(|info| flag(info, "hidden"))
            .unwrap_or_default(),
        placeholder: place_holder.map(|place| Placeholder {
            kind: place
                .attr_unqualified("type")
                .and_then(PlaceholderKind::from_name)
                .unwrap_or_default(),
            index: attr_u32(place, "idx").unwrap_or_default(),
        }),
        xfrm,
        inherited_bounds,
        kind,
    })
}

/// A table, the picture of an embedded object, or the drawing that PowerPoint
/// saved for a diagram.
#[inline(never)]
fn graphic(
    source: &XmlElement,
    place: Option<&XmlElement>,
    scope: &Scope<'_>,
    next: &mut u32,
    depth: usize,
    in_diagram: bool,
) -> Option<ElementKind> {
    let data = source.child_local("graphic")?.child_local("graphicData")?;
    if let Some(source) = data.child_local("tbl") {
        return Some(ElementKind::Table(table(source, scope)));
    }
    for part in data.elements() {
        if let Some(picture) = shown(part).child_local("pic") {
            return element(picture, scope, next, depth, in_diagram).map(|picture| picture.kind);
        }
    }
    if in_diagram {
        return None;
    }
    let id = relation(data.child_local("relIds")?, "dm")?;
    let (_, saved) = scope.diagrams.iter().find(|(known, _)| known == id)?;
    let extent = place.and_then(|place| place.child_local("ext")).map(size)?;
    Some(ElementKind::Group(Group {
        child_box: Rect::new(Point::default(), extent),
        fill: None,
        children: children(saved, scope, next, depth + 1, true),
    }))
}

#[inline(never)]
fn xfrm(source: &XmlElement) -> (Xfrm, InheritedBounds) {
    let offset = source.child_local("off").map(point);
    let extent = source.child_local("ext").map(size);
    let inherited = match (offset, extent) {
        (Some(_), Some(_)) => InheritedBounds::None,
        (None, Some(_)) => InheritedBounds::Position,
        (Some(_), None) => InheritedBounds::Size,
        (None, None) => InheritedBounds::Both,
    };
    let transform = Xfrm {
        rotation: attr_angle(source, "rot").unwrap_or_default(),
        flip: Flip {
            horizontal: flag(source, "flipH").unwrap_or_default(),
            vertical: flag(source, "flipV").unwrap_or_default(),
        },
        ..Xfrm::at(offset.unwrap_or_default(), extent.unwrap_or_default())
    };
    (transform, inherited)
}

/// A group with no `a:chOff` and no `a:chExt` does not scale its children.
fn child_box(source: &XmlElement) -> Rect {
    let part = |own, other| {
        source
            .child_local(own)
            .or_else(|| source.child_local(other))
    };
    Rect::new(
        part("chOff", "off").map(point).unwrap_or_default(),
        part("chExt", "ext").map(size).unwrap_or_default(),
    )
}

#[inline(never)]
fn shape(source: &XmlElement, scope: &Scope<'_>) -> Shape {
    let look = source.child_local("spPr");
    let style = source.child_local("style");
    let reference = |name| style.and_then(|style| style.child_local(name));
    Shape {
        geometry: look.and_then(|look| geometry(look, scope)),
        fill: look.and_then(|look| fill(look, scope)),
        line: look
            .and_then(|look| look.child_local("ln"))
            .map(|own| line(own, scope)),
        style: style.map(|_| ShapeStyle {
            fill: reference("fillRef").map(style_ref),
            line: reference("lnRef").map(style_ref),
            font: reference("fontRef").map(|font| FontRef {
                font: match font.attr_unqualified("idx") {
                    Some("major") => Some(ThemeFont::Major),
                    Some("minor") => Some(ThemeFont::Minor),
                    _ => None,
                },
                color: color(font),
            }),
        }),
        text: source
            .child_local("txBody")
            .map(|body| text::body(Some(body), scope)),
    }
}

#[inline(never)]
fn geometry(look: &XmlElement, scope: &Scope<'_>) -> Option<Geometry> {
    if let Some(source) = look.child_local("custGeom") {
        return Some(Geometry::Custom(custom(source, scope)));
    }
    let source = look.child_local("prstGeom")?;
    let mut adjust = Vec::new();
    for guide in guides(source, "avLst", None) {
        if let Some(value) = guide
            .formula
            .strip_prefix("val")
            .and_then(|v| v.trim().parse().ok())
        {
            adjust.push((guide.name, value));
        }
    }
    Some(Geometry::Preset(Preset {
        name: source.attr_unqualified("prst")?.to_owned(),
        adjust,
    }))
}

#[inline(never)]
fn guides(source: &XmlElement, list: &str, budget: Option<&std::cell::Cell<usize>>) -> Vec<Guide> {
    let mut out = Vec::new();
    if let Some(holder) = source.child_local(list) {
        for guide in holder.children_local("gd") {
            if let Some(left) = budget {
                let remaining = left.get();
                if remaining == 0 {
                    break;
                }
                left.set(remaining - 1);
            }
            if let (Some(name), Some(formula)) = (
                guide.attr_unqualified("name"),
                guide.attr_unqualified("fmla"),
            ) {
                out.push(Guide {
                    name: name.to_owned(),
                    formula: formula.to_owned(),
                });
            }
        }
    }
    out
}

#[inline(never)]
fn attr_zero(element: &XmlElement, name: &str) -> String {
    element.attr_unqualified(name).unwrap_or("0").to_owned()
}

#[inline(never)]
fn custom(source: &XmlElement, scope: &Scope<'_>) -> CustomGeometry {
    let mut paths = Vec::new();
    if let Some(list) = source.child_local("pathLst") {
        for path in list.children_local("path") {
            let mut steps = Vec::new();
            for step in path.elements() {
                let mut pts = Vec::new();
                for pt in step.children_local("pt") {
                    pts.push([attr_zero(pt, "x"), attr_zero(pt, "y")]);
                }
                let mut points = pts.into_iter();
                let parsed = match &*step.name.local {
                    "moveTo" => points.next().map(CustomStep::Move),
                    "lnTo" => points.next().map(CustomStep::Line),
                    "quadBezTo" => points
                        .next()
                        .zip(points.next())
                        .map(|(a, b)| CustomStep::Quad([a, b])),
                    "cubicBezTo" => points
                        .next()
                        .zip(points.next())
                        .zip(points.next())
                        .map(|((a, b), c)| CustomStep::Cubic([a, b, c])),
                    "arcTo" => Some(CustomStep::Arc {
                        rx: attr_zero(step, "wR"),
                        ry: attr_zero(step, "hR"),
                        start: attr_zero(step, "stAng"),
                        sweep: attr_zero(step, "swAng"),
                    }),
                    "close" => Some(CustomStep::Close),
                    _ => None,
                };
                if let Some(step) = parsed {
                    steps.push(step);
                }
            }
            paths.push(CustomPath {
                space: Size::new(
                    attr_emu(path, "w").unwrap_or_default(),
                    attr_emu(path, "h").unwrap_or_default(),
                ),
                steps,
                fill: path
                    .attr_unqualified("fill")
                    .and_then(PathFill::from_name)
                    .unwrap_or_default(),
                no_line: flag(path, "stroke") == Some(false),
            });
        }
    }
    let mut all_guides = guides(source, "avLst", Some(scope.guides_left));
    all_guides.extend(guides(source, "gdLst", Some(scope.guides_left)));
    CustomGeometry {
        guides: all_guides,
        paths,
        text_area: source.child_local("rect").map(|area| Sides {
            left: attr_zero(area, "l"),
            top: attr_zero(area, "t"),
            right: attr_zero(area, "r"),
            bottom: attr_zero(area, "b"),
        }),
    }
}

#[inline(never)]
pub(super) fn style_ref(source: &XmlElement) -> StyleRef {
    StyleRef {
        index: attr_u32(source, "idx").unwrap_or_default(),
        color: color(source),
    }
}

/// The colour in an element, for example in `a:solidFill`.
#[inline(never)]
pub(super) fn color(holder: &XmlElement) -> Option<ColorSource> {
    for child in holder.elements() {
        if let Some(c) = one_color(child) {
            return Some(c);
        }
    }
    None
}

#[inline(never)]
fn one_color(source: &XmlElement) -> Option<ColorSource> {
    let value = || source.attr_unqualified("val");
    let part = |name| attr_percent(source, name).unwrap_or_default();
    let mut base = match &*source.name.local {
        "srgbClr" => ColorSource::rgb(Rgb::parse(value()?).ok()?),
        "sysClr" => ColorSource::rgb(Rgb::parse(source.attr_unqualified("lastClr")?).ok()?),
        "schemeClr" => ColorSource::scheme(SchemeColor::from_name(value()?)?),
        "prstClr" => ColorSource::rgb(Rgb::from_name(value()?)?),
        "scrgbClr" => ColorSource::rgb(Rgb::from_linear([part("r"), part("g"), part("b")])),
        "hslClr" => ColorSource::rgb(Rgb::from_hsl(
            attr_angle(source, "hue").unwrap_or_default(),
            part("sat"),
            part("lum"),
        )),
        _ => return None,
    };
    for change in source.elements() {
        if let Some(val) = change.attr_unqualified("val")
            && let Some(Ok(tf)) = ColorTransform::parse(&change.name.local, val)
        {
            base = base.with(tf);
        }
    }
    Some(base)
}

/// The fill in an element, for example in `p:spPr`.
#[inline(never)]
pub(super) fn fill(holder: &XmlElement, scope: &Scope<'_>) -> Option<FillSource> {
    for source in holder.elements() {
        if let Some(f) = one_fill(source, scope) {
            return Some(f);
        }
    }
    None
}

#[inline(never)]
pub(super) fn one_fill(source: &XmlElement, scope: &Scope<'_>) -> Option<FillSource> {
    Some(match &*source.name.local {
        "noFill" => FillSource::None,
        "solidFill" => FillSource::Solid(color(source)?),
        "gradFill" => FillSource::Gradient(gradient(source)),
        "blipFill" => FillSource::Image(image(source, scope)?),
        "pattFill" => FillSource::Pattern {
            pattern: Pattern::from_name(source.attr_unqualified("prst")?)?,
            foreground: source.child_local("fgClr").and_then(color),
            background: source.child_local("bgClr").and_then(color),
        },
        "grpFill" => FillSource::Group,
        _ => return None,
    })
}

#[inline(never)]
fn sides(source: Option<&XmlElement>) -> Sides<Percent> {
    let side = |name| {
        source
            .and_then(|source| attr_percent(source, name))
            .unwrap_or_default()
    };
    Sides {
        left: side("l"),
        top: side("t"),
        right: side("r"),
        bottom: side("b"),
    }
}

#[inline(never)]
fn gradient(source: &XmlElement) -> GradientSource {
    let path = match source.child_local("path") {
        Some(path) => GradientPath::Radial {
            form: match path.attr_unqualified("path") {
                Some("rect") => RadialForm::Rect,
                Some("shape") => RadialForm::Shape,
                _ => RadialForm::Circle,
            },
            focus: sides(path.child_local("fillToRect")),
        },
        None => {
            let line = source.child_local("lin");
            GradientPath::Linear {
                angle: line
                    .and_then(|line| attr_angle(line, "ang"))
                    .unwrap_or_default(),
                scaled: line
                    .and_then(|line| flag(line, "scaled"))
                    .unwrap_or_default(),
            }
        }
    };
    let mut stops = Vec::new();
    if let Some(list) = source.child_local("gsLst") {
        for stop in list.children_local("gs") {
            if let Some(c) = color(stop) {
                stops.push((attr_percent(stop, "pos").unwrap_or_default(), c));
            }
        }
    }
    GradientSource {
        stops,
        path,
        upright: flag(source, "rotWithShape") == Some(false),
    }
}

#[inline(never)]
fn image(source: &XmlElement, scope: &Scope<'_>) -> Option<Image> {
    let blip = source.child_local("blip")?;
    let id = relation(blip, "embed").or_else(|| relation(blip, "link"))?;
    let (_, target) = scope.links.find(id)?;
    let fit = match source.child_local("tile") {
        Some(tile) => {
            let scale = |name| attr_percent(tile, name).unwrap_or(Percent::FULL);
            let flip = tile.attr_unqualified("flip").unwrap_or_default();
            ImageFit::Tile {
                offset: Point::new(
                    attr_emu(tile, "tx").unwrap_or_default(),
                    attr_emu(tile, "ty").unwrap_or_default(),
                ),
                scale: (scale("sx"), scale("sy")),
                mirror: Flip {
                    horizontal: flip.contains('x'),
                    vertical: flip.contains('y'),
                },
                place: tile
                    .attr_unqualified("algn")
                    .and_then(Place::pair_from_name)
                    .unwrap_or_default(),
            }
        }
        None => ImageFit::Stretch {
            area: sides(
                source
                    .child_local("stretch")
                    .and_then(|part| part.child_local("fillRect")),
            ),
        },
    };
    Some(Image {
        crop: sides(source.child_local("srcRect")),
        opacity: blip
            .child_local("alphaModFix")
            .and_then(|part| attr_percent(part, "amt"))
            .unwrap_or(Percent::FULL),
        fit,
        ..Image::new(target)
    })
}

#[inline(never)]
pub(super) fn line(source: &XmlElement, scope: &Scope<'_>) -> LineSource {
    let end = |name| {
        let source = source.child_local(name)?;
        let size = |name| match source.attr_unqualified(name) {
            Some("sm") => ArrowSize::Small,
            Some("lg") => ArrowSize::Large,
            _ => ArrowSize::Medium,
        };
        Some(LineEnd {
            form: match source.attr_unqualified("type") {
                Some("triangle") => ArrowForm::Triangle,
                Some("stealth") => ArrowForm::Stealth,
                Some("diamond") => ArrowForm::Diamond,
                Some("oval") => ArrowForm::Oval,
                Some("arrow") => ArrowForm::Open,
                _ => ArrowForm::None,
            },
            width: size("w"),
            length: size("len"),
        })
    };
    let miter = source.child_local("miter").map(|miter| Join::Miter {
        limit: attr_percent(miter, "lim").unwrap_or(Percent::new(800_000)),
    });
    LineSource {
        style: None,
        width: attr_emu(source, "w"),
        fill: fill(source, scope),
        dash: source
            .child_local("prstDash")
            .and_then(|dash| Dash::from_name(dash.attr_unqualified("val")?)),
        cap: match source.attr_unqualified("cap") {
            Some("rnd") => Some(Cap::Round),
            Some("sq") => Some(Cap::Square),
            Some("flat") => Some(Cap::Flat),
            _ => None,
        },
        join: miter
            .or_else(|| source.child_local("round").map(|_| Join::Round))
            .or_else(|| source.child_local("bevel").map(|_| Join::Bevel)),
        head: end("headEnd"),
        tail: end("tailEnd"),
    }
}

/// The lines of a table cell (`a:tcPr`).
#[inline(never)]
pub(super) fn lines(look: &XmlElement, scope: &Scope<'_>) -> Sides<Option<LineSource>> {
    let side = |name| look.child_local(name).map(|own| line(own, scope));
    Sides {
        left: side("lnL"),
        top: side("lnT"),
        right: side("lnR"),
        bottom: side("lnB"),
    }
}
