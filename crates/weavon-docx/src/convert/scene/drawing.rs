use weavon_ast::Text;
use weavon_ast::slicing::SliceExt as _;
use weavon_scene::{
    DrawingContent, DrawingPlacement, Extent, Fill, Floating, HAlign, HPos, HRef, ImageFill,
    Length, PctThousandths, Position, RelativeRect, ShapeFormat, SignedLength, VAlign, VPos, VRef,
    Wrap, ZOrder,
};

use super::props::{length, truthy, twips};
use crate::convert::parts::{find_blip_rids, find_in, find_txbx_content};
use crate::ns::DocxNs;
use crate::xml::ElemRef;

#[derive(Clone)]
pub(super) struct Frame {
    pub(super) placement: DrawingPlacement,
    pub(super) extent: Extent,
}

impl Frame {
    pub(super) fn of_drawing(ns: &DocxNs, container: ElemRef<'_>) -> Option<Self> {
        let placement = if ns.is_wp(container, "inline") {
            DrawingPlacement::Inline
        } else if ns.is_wp(container, "anchor") {
            DrawingPlacement::Floating {
                floating: floating(ns, container),
            }
        } else {
            return None;
        };
        let extent = container.elements().find(|c| ns.is_wp(*c, "extent"));
        let side = |name| {
            extent
                .and_then(|extent| extent.attr_unqualified(name)?.trim().parse().ok())
                .and_then(Length::emu)
                .unwrap_or_default()
        };
        Some(Self {
            placement,
            extent: Extent::new(side("cx"), side("cy")),
        })
    }

    /// Reads the size of the first shape in a `w:pict` or a `w:object`.
    pub(super) fn of_vml(ns: &DocxNs, pict: ElemRef<'_>) -> Self {
        let style = pict
            .elements()
            .filter(|c| !ns.is_v(*c, "shapetype"))
            .find_map(|shape| shape.attr_unqualified("style"))
            .unwrap_or_default();
        let side = |name: &str| {
            style
                .split(';')
                .filter_map(|rule| rule.split_once(':'))
                .find(|(key, _)| key.trim() == name)
                .and_then(|(_, value)| twips(value))
                .map_or(Length::ZERO, length)
        };
        Self {
            placement: DrawingPlacement::Inline,
            extent: Extent::new(side("width"), side("height")),
        }
    }
}

/// The relationships of the first picture in `container`, in the order in
/// which a reader tries them.
pub(super) fn picture_rids<'a>(ns: &DocxNs, container: ElemRef<'a>) -> [Option<&'a str>; 2] {
    let vml = find_in(
        container,
        |el| ns.is_w(el, "txbxContent"),
        |el| ns.is_v(el, "imagedata").then(|| ns.r_attr(el, "id")),
    );
    vml.map_or_else(|| find_blip_rids(container, ns), |rid| [rid, None])
}

/// The first picture in `shape`, whose image is `src`. A picture that Word
/// crops (`a:srcRect`) is a shape with an image as its fill.
pub(super) fn picture(ns: &DocxNs, shape: ElemRef<'_>, src: Text) -> DrawingContent {
    let crop = find_in(
        shape,
        |el| ns.is_wps(el, "txbx"),
        |el| el.local_is("blipFill").then(|| crop(ns, el)),
    );
    let crop = crop.unwrap_or_default();
    if crop == RelativeRect::default() {
        return DrawingContent::Picture { src };
    }
    let mut image = ImageFill::new(src);
    image.crop = crop;
    let mut format = ShapeFormat::default();
    format.fill = Some(Fill::Image { image });
    DrawingContent::Shape { format }
}

fn crop(ns: &DocxNs, fill: ElemRef<'_>) -> RelativeRect {
    let rect = fill.elements().find(|c| ns.is_a(*c, "srcRect"));
    let [left, top, right, bottom] = ["l", "t", "r", "b"].map(|side| {
        let side = rect.and_then(|rect| rect.attr_unqualified(side));
        side.and_then(thousandths).unwrap_or_default()
    });
    RelativeRect::new(left, top, right, bottom).unwrap_or_default()
}

/// Reads `a:ST_Percentage`, thousandths of a percent or a number with `%`.
fn thousandths(value: &str) -> Option<PctThousandths> {
    let value = value.trim();
    let percent = value.strip_suffix('%');
    let number: f64 = percent.unwrap_or(value).parse().ok()?;
    let factor = if percent.is_some() { 1000.0 } else { 1.0 };
    Some(PctThousandths::new((number * factor).round() as i32))
}

/// A picture or a text box, with its offset in the outermost group.
pub(super) struct GroupPart<'a> {
    pub(super) shape: ElemRef<'a>,
    pub(super) offset: Extent,
    pub(super) extent: Extent,
}

/// The pictures and the text boxes of the group (`wpg:wgp`) in `drawing`, and
/// of the groups in that group. The result is empty when `drawing` has no
/// group.
pub(super) fn group_parts<'a>(ns: &DocxNs, drawing: ElemRef<'a>) -> Vec<GroupPart<'a>> {
    let mut out = Vec::new();
    let mut stack = vec![(drawing, None::<Scale>)];
    while let Some((el, scale)) = stack.pop() {
        if ns.is_pic(el, "pic") || ns.is_wps(el, "wsp") {
            let has_content =
                find_blip_rids(el, ns) != [None, None] || find_txbx_content(el, ns).is_some();
            if let Some(scale) = scale.filter(|_| has_content) {
                let xfrm = el.elements().find(|c| c.local_is("spPr"));
                let [offset, extent] = scale.place(xfrm.map(|pr| Xfrm::read(ns, pr)));
                out.push(GroupPart {
                    shape: el,
                    offset,
                    extent,
                });
            }
            continue;
        }
        let group = el.elements().find(|c| c.local_is("grpSpPr"));
        let scale = group.map_or(scale, |pr| {
            Some(Scale::of_group(scale, &Xfrm::read(ns, pr)))
        });
        let start = stack.len();
        stack.extend(el.elements().map(|child| (child, scale)));
        stack.at_mut(start..).reverse();
    }
    out
}

/// An `a:xfrm` in EMU. A missing value is zero.
#[derive(Default)]
struct Xfrm {
    off: [f64; 2],
    ext: [f64; 2],
    child_off: [f64; 2],
    child_ext: [f64; 2],
}

impl Xfrm {
    fn read(ns: &DocxNs, properties: ElemRef<'_>) -> Self {
        let mut out = Self::default();
        let xfrm = properties.elements().find(|c| ns.is_a(*c, "xfrm"));
        for el in xfrm.into_iter().flat_map(ElemRef::elements) {
            let (slot, names) = weavon_ast::match_name! { el.local(),
                "off" => (&mut out.off, ["x", "y"]),
                "ext" => (&mut out.ext, ["cx", "cy"]),
                "chOff" => (&mut out.child_off, ["x", "y"]),
                "chExt" => (&mut out.child_ext, ["cx", "cy"]),
                _ => continue,
            };
            *slot = names.map(|name| {
                let value = el.attr_unqualified(name);
                let emu: Option<i64> = value.and_then(|value| value.trim().parse().ok());
                emu.unwrap_or_default() as f64
            });
        }
        out
    }
}

/// Maps the child coordinates of a group to the outermost group.
#[derive(Clone, Copy)]
struct Scale {
    zero: [f64; 2],
    factor: [f64; 2],
}

impl Scale {
    /// The outermost group starts at zero, because its drawing gives its place.
    fn of_group(outer: Option<Self>, xfrm: &Xfrm) -> Self {
        let (start, outer_factor) = outer.map_or(([0.0; 2], [1.0; 2]), |outer| {
            ([0, 1].map(|i| outer.at(i, xfrm.off[i])), outer.factor)
        });
        let factor = [0, 1].map(|i| {
            let own = xfrm.ext[i] / xfrm.child_ext[i];
            outer_factor[i] * if own.is_finite() { own } else { 1.0 }
        });
        Self {
            zero: [0, 1].map(|i| start[i] - xfrm.child_off[i] * factor[i]),
            factor,
        }
    }

    fn at(self, axis: usize, value: f64) -> f64 {
        self.zero[axis] + value * self.factor[axis]
    }

    /// The offset and the extent of a shape in the outermost group. A negative
    /// offset becomes zero, because `Extent` has no sign.
    fn place(self, xfrm: Option<Xfrm>) -> [Extent; 2] {
        let xfrm = xfrm.unwrap_or_default();
        let side = |value: f64| Length::emu(value.round() as u64).unwrap_or_default();
        [
            Extent::new(side(self.at(0, xfrm.off[0])), side(self.at(1, xfrm.off[1]))),
            Extent::new(
                side(xfrm.ext[0] * self.factor[0]),
                side(xfrm.ext[1] * self.factor[1]),
            ),
        ]
    }
}

fn floating(ns: &DocxNs, anchor: ElemRef<'_>) -> Floating {
    let mut out = Floating::default();
    let flag = |name| anchor.attr_unqualified(name).is_some_and(truthy);
    let mut z = ZOrder::default();
    z.relative_height = anchor
        .attr_unqualified("relativeHeight")
        .and_then(|height| height.trim().parse().ok())
        .unwrap_or_default();
    out.z = z;
    out.allow_overlap = flag("allowOverlap");
    out.in_cell = flag("layoutInCell");
    for child in anchor.elements() {
        out.wrap = match () {
            () if ns.is_wp(child, "wrapSquare") => Wrap::Square,
            () if ns.is_wp(child, "wrapTight") => Wrap::Tight,
            () if ns.is_wp(child, "wrapThrough") => Wrap::Through,
            () if ns.is_wp(child, "wrapTopAndBottom") => Wrap::TopAndBottom,
            () if ns.is_wp(child, "wrapNone") => Wrap::None {
                behind: flag("behindDoc"),
            },
            () => continue,
        };
    }
    let mut position = Position::default();
    if let Some((from, at)) = position_of(ns, anchor, "positionH") {
        let from = h_ref(from);
        position.h = match at {
            At::Offset(by) => HPos::Offset { from, by },
            At::Align(align) => HPos::Align {
                from,
                align: weavon_ast::match_name! { align.as_str(),
                    "center" => HAlign::Center,
                    "right" => HAlign::Right,
                    "inside" => HAlign::Inside,
                    "outside" => HAlign::Outside,
                    _ => HAlign::Left,
                },
            },
        };
    }
    if let Some((from, at)) = position_of(ns, anchor, "positionV") {
        let from = v_ref(from);
        position.v = match at {
            At::Offset(by) => VPos::Offset { from, by },
            At::Align(align) => VPos::Align {
                from,
                align: weavon_ast::match_name! { align.as_str(),
                    "center" => VAlign::Center,
                    "bottom" => VAlign::Bottom,
                    "inside" => VAlign::Inside,
                    "outside" => VAlign::Outside,
                    _ => VAlign::Top,
                },
            },
        };
    }
    out.position = position;
    out
}

enum At {
    Offset(SignedLength),
    Align(String),
}

/// The base and the value of the position `name`. A position in percent has
/// its value for old programs in an `mc:Fallback`.
fn position_of<'a>(ns: &DocxNs, anchor: ElemRef<'a>, name: &str) -> Option<(&'a str, At)> {
    let fallback = |c: ElemRef<'a>| {
        ns.is_mc(c, "AlternateContent")
            .then(|| c.elements().find(|c| ns.is_mc(*c, "Fallback")))
            .flatten()
    };
    let position = anchor
        .elements()
        .flat_map(|c| {
            fallback(c)
                .into_iter()
                .flat_map(ElemRef::elements)
                .chain([c])
        })
        .find(|c| ns.is_wp(*c, name))?;
    let value = position.elements().find_map(|c| {
        let text = c.text_cow();
        let text = text.trim();
        if ns.is_wp(c, "posOffset") {
            Some(At::Offset(SignedLength::emu(text.parse().ok()?)?))
        } else {
            ns.is_wp(c, "align").then(|| At::Align(text.to_owned()))
        }
    })?;
    Some((position.attr_unqualified("relativeFrom")?, value))
}

fn h_ref(name: &str) -> HRef {
    weavon_ast::match_name! { name,
        "page" => HRef::Page,
        "margin" => HRef::Margin,
        "character" => HRef::Character,
        "leftMargin" => HRef::LeftMargin,
        "rightMargin" => HRef::RightMargin,
        "insideMargin" => HRef::InsideMargin,
        "outsideMargin" => HRef::OutsideMargin,
        _ => HRef::Column,
    }
}

fn v_ref(name: &str) -> VRef {
    weavon_ast::match_name! { name,
        "page" => VRef::Page,
        "margin" => VRef::Margin,
        "line" => VRef::Line,
        "topMargin" => VRef::TopMargin,
        "bottomMargin" => VRef::BottomMargin,
        "insideMargin" => VRef::InsideMargin,
        "outsideMargin" => VRef::OutsideMargin,
        _ => VRef::Paragraph,
    }
}
