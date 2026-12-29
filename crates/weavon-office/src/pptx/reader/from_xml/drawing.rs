//! Shapes, fills and lines.

use std::str::FromStr;

use weavon_archive::xml::XmlElement;
use weavon_pptx_scene::Limits;
use weavon_pptx_scene::color::{ColorSource, ColorTransform, Rgb, SchemeColor};
use weavon_pptx_scene::geometry::{Angle, Emu, Flip, Point, Rect, Size, Xfrm};
use weavon_pptx_scene::source::*;
use weavon_pptx_scene::units::Percent;

use super::{Scope, flag, relation, table, text};

/// A number type of the source model.
pub(super) trait Number: Sized {
    fn read(text: &str) -> Option<Self>;
}

impl Number for Emu {
    fn read(text: &str) -> Option<Self> {
        Self::parse(text).ok()
    }
}

impl Number for Angle {
    fn read(text: &str) -> Option<Self> {
        Self::parse(text).ok()
    }
}

impl Number for Percent {
    fn read(text: &str) -> Option<Self> {
        Self::parse(text).ok()
    }
}

macro_rules! plain_numbers {
    ($($type:ty),+) => {
        $(impl Number for $type {
            fn read(text: &str) -> Option<Self> {
                Self::from_str(text.trim()).ok()
            }
        })+
    };
}

plain_numbers!(u8, u32, i32, i64);

pub(super) fn number<T: Number>(element: &XmlElement, name: &str) -> Option<T> {
    T::read(element.attr_unqualified(name)?)
}

fn or_zero<T: Number + Default>(element: &XmlElement, name: &str) -> T {
    number(element, name).unwrap_or_default()
}

pub(super) fn size(source: &XmlElement) -> Size {
    Size::new(or_zero(source, "cx"), or_zero(source, "cy"))
}

fn point(source: &XmlElement) -> Point {
    Point::new(or_zero(source, "x"), or_zero(source, "y"))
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
            geometry: look.and_then(geometry),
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
    let info = source.elements().find_map(|part| part.child_local("cNvPr"));
    let text = |name| {
        info.and_then(|info| info.attr_unqualified(name))
            .unwrap_or_default()
    };
    let place_holder = source
        .elements()
        .find_map(|part| part.child_local("nvPr")?.child_local("ph"));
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
            index: or_zero(place, "idx"),
        }),
        xfrm,
        inherited_bounds,
        kind,
    })
}

/// A table, the picture of an embedded object, or the drawing that PowerPoint
/// saved for a diagram.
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
    let object = data
        .elements()
        .find_map(|part| shown(part).child_local("pic"));
    if let Some(picture) = object {
        return element(picture, scope, next, depth, in_diagram).map(|picture| picture.kind);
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
        rotation: or_zero(source, "rot"),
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

fn shape(source: &XmlElement, scope: &Scope<'_>) -> Shape {
    let look = source.child_local("spPr");
    let style = source.child_local("style");
    let reference = |name| style.and_then(|style| style.child_local(name));
    Shape {
        geometry: look.and_then(geometry),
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

fn geometry(look: &XmlElement) -> Option<Geometry> {
    if let Some(source) = look.child_local("custGeom") {
        return Some(Geometry::Custom(custom(source)));
    }
    let source = look.child_local("prstGeom")?;
    let adjust = guides(source, "avLst").into_iter().filter_map(|guide| {
        let value = guide.formula.strip_prefix("val")?.trim().parse().ok()?;
        Some((guide.name, value))
    });
    Some(Geometry::Preset(Preset {
        name: source.attr_unqualified("prst")?.to_owned(),
        adjust: adjust.collect(),
    }))
}

fn guides(source: &XmlElement, list: &str) -> Vec<Guide> {
    let list = source.child_local(list).into_iter();
    list.flat_map(|list| list.children_local("gd"))
        .filter_map(|guide| {
            Some(Guide {
                name: guide.attr_unqualified("name")?.to_owned(),
                formula: guide.attr_unqualified("fmla")?.to_owned(),
            })
        })
        .collect()
}

fn custom(source: &XmlElement) -> CustomGeometry {
    let text =
        |element: &XmlElement, name: &str| element.attr_unqualified(name).unwrap_or("0").to_owned();
    let points = |step: &XmlElement| -> Vec<[String; 2]> {
        let points = step.children_local("pt");
        points
            .map(|point| [text(point, "x"), text(point, "y")])
            .collect()
    };
    let step = |step: &XmlElement| {
        let mut points = points(step).into_iter();
        Some(match &*step.name.local {
            "moveTo" => CustomStep::Move(points.next()?),
            "lnTo" => CustomStep::Line(points.next()?),
            "quadBezTo" => CustomStep::Quad([points.next()?, points.next()?]),
            "cubicBezTo" => CustomStep::Cubic([points.next()?, points.next()?, points.next()?]),
            "arcTo" => CustomStep::Arc {
                rx: text(step, "wR"),
                ry: text(step, "hR"),
                start: text(step, "stAng"),
                sweep: text(step, "swAng"),
            },
            "close" => CustomStep::Close,
            _ => return None,
        })
    };
    let paths = source.child_local("pathLst").into_iter();
    CustomGeometry {
        guides: [guides(source, "avLst"), guides(source, "gdLst")].concat(),
        paths: paths
            .flat_map(|list| list.children_local("path"))
            .map(|path| CustomPath {
                space: Size::new(or_zero(path, "w"), or_zero(path, "h")),
                steps: path.elements().filter_map(step).collect(),
                fill: path
                    .attr_unqualified("fill")
                    .and_then(PathFill::from_name)
                    .unwrap_or_default(),
                no_line: flag(path, "stroke") == Some(false),
            })
            .collect(),
        text_area: source.child_local("rect").map(|area| Sides {
            left: text(area, "l"),
            top: text(area, "t"),
            right: text(area, "r"),
            bottom: text(area, "b"),
        }),
    }
}

pub(super) fn style_ref(source: &XmlElement) -> StyleRef {
    StyleRef {
        index: or_zero(source, "idx"),
        color: color(source),
    }
}

/// The colour in an element, for example in `a:solidFill`.
pub(super) fn color(holder: &XmlElement) -> Option<ColorSource> {
    holder.elements().find_map(one_color)
}

fn one_color(source: &XmlElement) -> Option<ColorSource> {
    let value = || source.attr_unqualified("val");
    let part = |name| or_zero(source, name);
    let base = match &*source.name.local {
        "srgbClr" => ColorSource::rgb(Rgb::parse(value()?).ok()?),
        "sysClr" => ColorSource::rgb(Rgb::parse(source.attr_unqualified("lastClr")?).ok()?),
        "schemeClr" => ColorSource::scheme(SchemeColor::from_name(value()?)?),
        "prstClr" => ColorSource::rgb(Rgb::from_name(value()?)?),
        "scrgbClr" => ColorSource::rgb(Rgb::from_linear([part("r"), part("g"), part("b")])),
        "hslClr" => ColorSource::rgb(Rgb::from_hsl(
            or_zero(source, "hue"),
            part("sat"),
            part("lum"),
        )),
        _ => return None,
    };
    let changes = source.elements().filter_map(|change| {
        ColorTransform::parse(&change.name.local, change.attr_unqualified("val")?)?.ok()
    });
    Some(changes.fold(base, ColorSource::with))
}

/// The fill in an element, for example in `p:spPr`.
pub(super) fn fill(holder: &XmlElement, scope: &Scope<'_>) -> Option<FillSource> {
    holder.elements().find_map(|source| one_fill(source, scope))
}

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

fn sides(source: Option<&XmlElement>) -> Sides<Percent> {
    let side = |name| {
        source
            .map(|source| or_zero(source, name))
            .unwrap_or_default()
    };
    Sides {
        left: side("l"),
        top: side("t"),
        right: side("r"),
        bottom: side("b"),
    }
}

fn gradient(source: &XmlElement) -> GradientSource {
    let list = source.child_local("gsLst").into_iter();
    let stops = list.flat_map(|list| list.children_local("gs"));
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
                angle: line.map(|line| or_zero(line, "ang")).unwrap_or_default(),
                scaled: line
                    .and_then(|line| flag(line, "scaled"))
                    .unwrap_or_default(),
            }
        }
    };
    GradientSource {
        stops: stops
            .filter_map(|stop| Some((or_zero(stop, "pos"), color(stop)?)))
            .collect(),
        path,
        upright: flag(source, "rotWithShape") == Some(false),
    }
}

fn image(source: &XmlElement, scope: &Scope<'_>) -> Option<Image> {
    let blip = source.child_local("blip")?;
    let id = relation(blip, "embed").or_else(|| relation(blip, "link"))?;
    let (_, target) = scope.links.find(id)?;
    let fit = match source.child_local("tile") {
        Some(tile) => {
            let scale = |name| number(tile, name).unwrap_or(Percent::FULL);
            let flip = tile.attr_unqualified("flip").unwrap_or_default();
            ImageFit::Tile {
                offset: Point::new(or_zero(tile, "tx"), or_zero(tile, "ty")),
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
            .and_then(|part| number(part, "amt"))
            .unwrap_or(Percent::FULL),
        fit,
        ..Image::new(target)
    })
}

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
        limit: number(miter, "lim").unwrap_or(Percent::new(800_000)),
    });
    LineSource {
        style: None,
        width: number(source, "w"),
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
pub(super) fn lines(look: &XmlElement, scope: &Scope<'_>) -> Sides<Option<LineSource>> {
    let side = |name| look.child_local(name).map(|own| line(own, scope));
    Sides {
        left: side("lnL"),
        top: side("lnT"),
        right: side("lnR"),
        bottom: side("lnB"),
    }
}
