use weavon_ast::slicing::SliceExt as _;

use crate::ns::DocxNs;
use crate::xml::{ElemRef, SVG_NS_ID};

#[inline(never)]
pub(in crate::convert) fn find_elem<'a>(
    root: ElemRef<'a>,
    skips: &dyn Fn(ElemRef<'a>) -> bool,
    matches: &dyn Fn(ElemRef<'a>) -> bool,
) -> Option<ElemRef<'a>> {
    let mut stack = vec![root];
    while let Some(el) = stack.pop() {
        if matches(el) {
            return Some(el);
        }
        if !skips(el) {
            let start = stack.len();
            stack.extend(el.elements());
            stack.at_mut(start..).reverse();
        }
    }
    None
}

fn blip_rids<'a>(blip: ElemRef<'a>, ns: &DocxNs) -> [Option<&'a str>; 2] {
    let mut svg = None;
    'outer: for ext_lst in blip.elements() {
        if !ns.is_a(ext_lst, "extLst") {
            continue;
        }
        for ext in ext_lst.elements() {
            if !ns.is_a(ext, "ext") {
                continue;
            }
            for child in ext.elements() {
                if child.ns_id() == SVG_NS_ID
                    && child.local_is("svgBlip")
                    && let Some(rid) = ns.r_attr(child, "embed")
                {
                    svg = Some(rid);
                    break 'outer;
                }
            }
        }
    }
    let fallback = ns.r_attr(blip, "embed").or_else(|| ns.r_attr(blip, "link"));
    [svg, fallback]
}

#[inline(never)]
pub(in crate::convert) fn find_blip_rids<'a>(el: ElemRef<'a>, ns: &DocxNs) -> [Option<&'a str>; 2] {
    find_elem(el, &|el| ns.is_wps(el, "txbx"), &|el| {
        ns.is_a(el, "blip") && blip_rids(el, ns) != [None, None]
    })
    .map_or_else(Default::default, |blip| blip_rids(blip, ns))
}

#[inline(never)]
pub(in crate::convert) fn find_txbx_content<'a>(
    el: ElemRef<'a>,
    ns: &DocxNs,
) -> Option<ElemRef<'a>> {
    find_elem(el, &|el| ns.is_pic(el, "pic"), &|el| {
        ns.is_w(el, "txbxContent")
    })
}
