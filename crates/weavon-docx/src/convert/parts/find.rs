//! The search for one element in a drawing or a picture.

use weavon_ast::slicing::SliceExt as _;

use crate::ns::DocxNs;
use crate::xml::{ElemRef, SVG_NS_ID};

/// What `read` gives for the first element of `root` in document order. The
/// search does not go into an element that `skips` names.
pub(in crate::convert) fn find_in<'a, T>(
    root: ElemRef<'a>,
    skips: impl Fn(ElemRef<'a>) -> bool,
    read: impl Fn(ElemRef<'a>) -> Option<T>,
) -> Option<T> {
    let mut stack = vec![root];
    while let Some(el) = stack.pop() {
        let found = read(el);
        if found.is_some() {
            return found;
        }
        if !skips(el) {
            let start = stack.len();
            stack.extend(el.elements());
            stack.at_mut(start..).reverse();
        }
    }
    None
}

pub(in crate::convert) fn find_blip_rids<'a>(el: ElemRef<'a>, ns: &DocxNs) -> [Option<&'a str>; 2] {
    let rids = |blip: ElemRef<'a>| {
        let svg = blip
            .elements()
            .filter(|&c| ns.is_a(c, "extLst"))
            .flat_map(ElemRef::elements)
            .filter(|&c| ns.is_a(c, "ext"))
            .flat_map(ElemRef::elements)
            .find_map(|c| {
                (c.ns_id() == SVG_NS_ID && c.local_is("svgBlip"))
                    .then(|| ns.r_attr(c, "embed"))
                    .flatten()
            });
        let fallback = ns.r_attr(blip, "embed").or_else(|| ns.r_attr(blip, "link"));
        (svg.is_some() || fallback.is_some()).then_some([svg, fallback])
    };
    find_in(
        el,
        |el| ns.is_wps(el, "txbx"),
        |el| ns.is_a(el, "blip").then(|| rids(el)).flatten(),
    )
    .unwrap_or_default()
}

pub(in crate::convert) fn find_txbx_content<'a>(
    el: ElemRef<'a>,
    ns: &DocxNs,
) -> Option<ElemRef<'a>> {
    find_in(
        el,
        |el| ns.is_pic(el, "pic"),
        |el| ns.is_w(el, "txbxContent").then_some(el),
    )
}
