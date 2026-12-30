use weavon_core::shared::IntoText;
use weavon_scene::{
    BreakKind, Color, ColorRef, LinkTarget, PtabAlign, PtabBase, RunKind, TabLeader, ThemeColor,
    Underline, UnderlineStyle,
};

use super::super::parts::RelsIndex;
use crate::ns::DocxNs;
use crate::xml::ElemRef;

pub(super) fn tab_leader(value: Option<&str>) -> TabLeader {
    weavon_ast::match_name! { value.unwrap_or_default(),
        "dot" => TabLeader::Dot,
        "hyphen" => TabLeader::Hyphen,
        "underscore" => TabLeader::Underscore,
        "heavy" => TabLeader::Heavy,
        "middleDot" => TabLeader::MiddleDot,
        _ => TabLeader::None,
    }
}

pub(super) fn color_attr(
    ns: &DocxNs,
    el: ElemRef<'_>,
    val_attr: &str,
    theme_attr: &str,
    tint_attr: &str,
    shade_attr: &str,
) -> Option<ColorRef> {
    let val = el.attr_w(ns.w_uri, val_attr).and_then(color);
    let theme = el.attr_w(ns.w_uri, theme_attr).and_then(theme_color);
    let byte = |name| {
        el.attr_w(ns.w_uri, name)
            .and_then(|v| u8::from_str_radix(v.trim(), 16).ok())
            .unwrap_or(u8::MAX)
    };
    match (val, theme) {
        (Some(ColorRef::Rgb { color }), Some(theme)) => Some(ColorRef::ThemedRgb {
            color,
            theme,
            tint: byte(tint_attr),
            shade: byte(shade_attr),
        }),
        (Some(c), _) => Some(c),
        (None, Some(theme)) => Some(ColorRef::Theme {
            theme,
            tint: byte(tint_attr),
            shade: byte(shade_attr),
        }),
        (None, None) => None,
    }
}

pub(super) fn color(value: &str) -> Option<ColorRef> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("auto") {
        return Some(ColorRef::Auto);
    }
    let rgb = u32::from_str_radix(value, 16)
        .ok()
        .filter(|_| value.len() == 6)?;
    let [_, r, g, b] = rgb.to_be_bytes();
    Some(ColorRef::Rgb {
        color: Color::rgb(r, g, b),
    })
}

fn theme_color(value: &str) -> Option<ThemeColor> {
    Some(weavon_ast::match_name! { value.trim(),
        "dark1" | "text1" => ThemeColor::Dark1,
        "light1" | "background1" => ThemeColor::Light1,
        "dark2" | "text2" => ThemeColor::Dark2,
        "light2" | "background2" => ThemeColor::Light2,
        "accent1" => ThemeColor::Accent1,
        "accent2" => ThemeColor::Accent2,
        "accent3" => ThemeColor::Accent3,
        "accent4" => ThemeColor::Accent4,
        "accent5" => ThemeColor::Accent5,
        "accent6" => ThemeColor::Accent6,
        "hyperlink" => ThemeColor::Hyperlink,
        "followedHyperlink" => ThemeColor::FollowedHyperlink,
        _ => return None,
    })
}

pub(super) fn highlight_color(value: &str) -> Option<Option<Color>> {
    Some(Some(weavon_ast::match_name! { value.trim(),
        "none" => return Some(None),
        "black" => Color::rgb(0, 0, 0),
        "blue" => Color::rgb(0, 0, 255),
        "cyan" => Color::rgb(0, 255, 255),
        "darkBlue" => Color::rgb(0, 0, 128),
        "darkCyan" => Color::rgb(0, 128, 128),
        "darkGray" => Color::rgb(128, 128, 128),
        "darkGreen" => Color::rgb(0, 128, 0),
        "darkMagenta" => Color::rgb(128, 0, 128),
        "darkRed" => Color::rgb(128, 0, 0),
        "darkYellow" => Color::rgb(128, 128, 0),
        "green" => Color::rgb(0, 255, 0),
        "lightGray" => Color::rgb(192, 192, 192),
        "magenta" => Color::rgb(255, 0, 255),
        "red" => Color::rgb(255, 0, 0),
        "white" => Color::rgb(255, 255, 255),
        "yellow" => Color::rgb(255, 255, 0),
        _ => return None,
    }))
}

pub(super) fn underline(value: &str) -> Option<Underline> {
    let style = match value {
        "none" => return None,
        "words" => UnderlineStyle::Words,
        "double" => UnderlineStyle::Double,
        "thick" => UnderlineStyle::Thick,
        "dotted" | "dottedHeavy" => UnderlineStyle::Dotted,
        "wave" | "wavyHeavy" | "wavyDouble" => UnderlineStyle::Wave,
        v if v.starts_with("dash") || v.starts_with("dotDash") || v.starts_with("dotDotDash") => {
            UnderlineStyle::Dash
        }
        _ => UnderlineStyle::Single,
    };
    let mut line = Underline::default();
    line.style = style;
    Some(line)
}

/// The WordprocessingML children of `parent`. An `mc:AlternateContent` gives
/// the children of its first `mc:Choice` that has such an element. If there is
/// none, it gives the children of its `mc:Fallback`.
#[inline(never)]
pub(super) fn shown_children<'a>(ns: &DocxNs, parent: ElemRef<'a>) -> Vec<ElemRef<'a>> {
    let mut out = Vec::new();
    for child in parent.elements() {
        if ns.is_mc(child, "AlternateContent") {
            let branch = |name| {
                child
                    .elements()
                    .find(|&c| ns.is_mc(c, name) && c.elements().any(|inner| ns.in_w(inner)))
            };
            if let Some(shown) = branch("Choice").or_else(|| branch("Fallback")) {
                for inner in shown.elements() {
                    if ns.in_w(inner) {
                        out.push(inner);
                    }
                }
                continue;
            }
        }
        if ns.in_w(child) {
            out.push(child);
        }
    }
    out
}

pub(super) fn positional_tab(ns: &DocxNs, ptab: ElemRef<'_>) -> RunKind {
    let w = |name: &str| ptab.attr_w(ns.w_uri, name);
    RunKind::PositionalTab {
        align: match w("alignment") {
            Some("center") => PtabAlign::Center,
            Some("right") => PtabAlign::Right,
            _ => PtabAlign::Left,
        },
        relative_to: match w("relativeTo") {
            Some("indent") => PtabBase::Indent,
            _ => PtabBase::Margin,
        },
        leader: tab_leader(w("leader")),
    }
}

pub(super) fn hyperlink_target(
    ns: &DocxNs,
    el: ElemRef<'_>,
    rels: &RelsIndex,
) -> Option<LinkTarget> {
    let rid = el
        .attr_ns_id(ns.r_uri, "id")
        .or_else(|| el.attr_local("id"));
    let anchor = el.attr_w(ns.w_uri, "anchor").filter(|a| !a.is_empty());
    if let Some(target) = rid
        .and_then(|id| rels.get(id))
        .map(|rel| rel.target)
        .filter(|target| !target.is_empty())
    {
        let url = match anchor {
            Some(anchor) => format!("{target}#{anchor}").into_text(),
            None => target.into_text(),
        };
        return Some(LinkTarget::External { url });
    }
    anchor.map(|name| LinkTarget::Bookmark {
        name: name.into_text(),
    })
}

pub(super) fn break_run(ns: &DocxNs, el: ElemRef<'_>) -> RunKind {
    RunKind::Break {
        kind: match el.attr_w(ns.w_uri, "type") {
            Some("page") => BreakKind::Page,
            Some("column") => BreakKind::Column,
            _ => BreakKind::Line,
        },
    }
}
