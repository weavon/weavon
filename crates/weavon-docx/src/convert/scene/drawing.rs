use weavon_scene::{
    DrawingPlacement, Extent, Floating, HAlign, HPos, HRef, Length, Position, SignedLength, VAlign,
    VPos, VRef, Wrap, ZOrder,
};

use super::props::{length, truthy, twips};
use crate::ns::DocxNs;
use crate::xml::ElemRef;

/// The place and the size of a drawing.
pub(super) struct Frame {
    pub(super) placement: DrawingPlacement,
    pub(super) extent: Extent,
}

impl Frame {
    /// Reads a `wp:inline` or a `wp:anchor`.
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
