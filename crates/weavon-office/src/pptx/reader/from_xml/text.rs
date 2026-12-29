//! Text frames, paragraphs and runs.

use weavon_archive::xml::XmlElement;
use weavon_pptx_scene::numbering::NumberStyle;
use weavon_pptx_scene::source::*;
use weavon_pptx_scene::units::FontSize;

use super::drawing::{attr_emu, attr_i32, attr_i64, attr_percent, attr_u8, attr_u32, color};
use super::{Links, Scope, Slides, flag, relation};

#[inline(never)]
pub(super) fn body(source: Option<&XmlElement>, scope: &Scope<'_>) -> TextBody {
    let Some(source) = source else {
        return TextBody::default();
    };
    let mut paragraphs = Vec::new();
    for item in source.children_local("p") {
        paragraphs.push(paragraph(item, &scope.links, scope.slides));
    }
    TextBody {
        frame: source.child_local("bodyPr").map(frame).unwrap_or_default(),
        list_style: source
            .child_local("lstStyle")
            .map(text_style)
            .unwrap_or_default(),
        paragraphs,
    }
}

#[inline(never)]
pub(super) fn anchor(name: &str) -> Option<Anchor> {
    Some(match name {
        "t" => Anchor::Top,
        "ctr" => Anchor::Center,
        "b" => Anchor::Bottom,
        "just" | "dist" => Anchor::Spread,
        _ => return None,
    })
}

#[inline(never)]
fn frame(source: &XmlElement) -> FrameSource {
    let normal = source.child_local("normAutofit").map(|fit| {
        Autofit::normal(
            attr_percent(fit, "fontScale"),
            attr_percent(fit, "lnSpcReduction"),
        )
    });
    let shape = source
        .child_local("spAutoFit")
        .map(|_| Autofit::ShapeAutofit);
    let none = source.child_local("noAutofit").map(|_| Autofit::NoAutofit);
    FrameSource {
        insets: Sides {
            left: attr_emu(source, "lIns"),
            top: attr_emu(source, "tIns"),
            right: attr_emu(source, "rIns"),
            bottom: attr_emu(source, "bIns"),
        },
        anchor: source.attr_unqualified("anchor").and_then(anchor),
        centered: flag(source, "anchorCtr"),
        wrap: source.attr_unqualified("wrap").map(|wrap| wrap != "none"),
        direction: source
            .attr_unqualified("vert")
            .and_then(TextDirection::from_name),
        columns: attr_u32(source, "numCol"),
        column_gap: attr_emu(source, "spcCol"),
        autofit: normal.or(shape).or(none),
    }
}

#[inline(never)]
pub(super) fn text_style(source: &XmlElement) -> TextStyle {
    const LEVELS: [&str; 9] = [
        "lvl1pPr", "lvl2pPr", "lvl3pPr", "lvl4pPr", "lvl5pPr", "lvl6pPr", "lvl7pPr", "lvl8pPr",
        "lvl9pPr",
    ];
    let mut start = TextStyle::default();
    if let Some(def) = source.child_local("defPPr") {
        start.all = para_format(def);
    }
    for (level, tag) in LEVELS.iter().enumerate() {
        if let Some(own) = source.child_local(tag) {
            start.set_level(level as u8, para_format(own));
        }
    }
    start
}

#[inline(never)]
fn spacing(source: &XmlElement) -> Option<Spacing> {
    let percent = source
        .child_local("spcPct")
        .and_then(|part| attr_percent(part, "val"));
    let points = source
        .child_local("spcPts")
        .and_then(|part| attr_u32(part, "val"));
    percent
        .map(Spacing::Percent)
        .or(points.map(Spacing::Points))
}

#[inline(never)]
fn align(name: &str) -> Option<Align> {
    Some(match name {
        "l" => Align::Left,
        "ctr" => Align::Center,
        "r" => Align::Right,
        "just" | "justLow" => Align::Justify,
        "dist" | "thaiDist" => Align::Distribute,
        _ => return None,
    })
}

fn font_size(source: &XmlElement, name: &str) -> Option<FontSize> {
    attr_i64(source, name).map(FontSize::new)
}

#[inline(never)]
fn para_format(source: &XmlElement) -> ParaSource {
    let part = |name| source.child_local(name);
    let char = part("buChar").and_then(|own| own.attr_unqualified("char"));
    let auto = part("buAutoNum").and_then(|own| {
        Some(Bullet::Number {
            style: NumberStyle::from_name(own.attr_unqualified("type")?)?,
            start: attr_u32(own, "startAt").unwrap_or(1),
        })
    });
    let picture = part("buBlip").map(|_| Bullet::Char("•".to_owned()));
    let percent = part("buSzPct").and_then(|own| attr_percent(own, "val"));
    let points = part("buSzPts").and_then(|own| font_size(own, "val"));
    let bullet_size = percent
        .map(BulletSize::Percent)
        .or(points.map(BulletSize::Points));
    let tabs = part("tabLst").map(|list| {
        let mut stops = Vec::new();
        for tab in list.children_local("tab") {
            stops.push(Tab {
                at: attr_emu(tab, "pos").unwrap_or_default(),
                align: match tab.attr_unqualified("algn") {
                    Some("ctr") => TabAlign::Center,
                    Some("r") => TabAlign::Right,
                    Some("dec") => TabAlign::Decimal,
                    _ => TabAlign::Left,
                },
            });
        }
        stops
    });
    ParaSource {
        margin_left: attr_emu(source, "marL"),
        margin_right: attr_emu(source, "marR"),
        indent: attr_emu(source, "indent"),
        align: source.attr_unqualified("algn").and_then(align),
        rtl: flag(source, "rtl"),
        line: part("lnSpc").and_then(spacing),
        before: part("spcBef").and_then(spacing),
        after: part("spcAft").and_then(spacing),
        bullet: part("buNone")
            .map(|_| Bullet::None)
            .or(char.map(|text| Bullet::Char(text.to_owned())))
            .or(auto)
            .or(picture),
        bullet_color: part("buClr")
            .and_then(color)
            .map(BulletPart::Own)
            .or_else(|| part("buClrTx").map(|_| BulletPart::OfText)),
        bullet_size: bullet_size
            .map(BulletPart::Own)
            .or_else(|| part("buSzTx").map(|_| BulletPart::OfText)),
        bullet_font: part("buFont")
            .and_then(|font| font.attr_unqualified("typeface"))
            .map(|name| BulletPart::Own(name.to_owned()))
            .or_else(|| part("buFontTx").map(|_| BulletPart::OfText)),
        tabs,
        run: part("defRPr")
            .map(|run| run_format(run, &Links::default(), &[]))
            .unwrap_or_default(),
    }
}

#[inline(never)]
pub(super) fn fonts(source: &XmlElement) -> Fonts {
    let font = |name| {
        let font = source.child_local(name)?.attr_unqualified("typeface")?;
        Some(font.to_owned())
    };
    Fonts {
        latin: font("latin"),
        east_asian: font("ea"),
        complex: font("cs"),
    }
}

#[inline(never)]
pub(super) fn run_format(source: &XmlElement, links: &Links, slides: &Slides) -> RunSource {
    let attr = |name| source.attr_unqualified(name);
    let mut grad_color = None;
    if let Some(grad) = source.child_local("gradFill")
        && let Some(list) = grad.child_local("gsLst")
    {
        for gs in list.children_local("gs") {
            if let Some(c) = color(gs) {
                grad_color = Some(c);
                break;
            }
        }
    }
    RunSource {
        size: font_size(source, "sz"),
        bold: flag(source, "b"),
        italic: flag(source, "i"),
        underline: attr("u").and_then(Underline::from_name),
        strike: attr("strike").map(|strike| match strike {
            "sngStrike" => Strike::Single,
            "dblStrike" => Strike::Double,
            _ => Strike::None,
        }),
        caps: attr("cap").map(|caps| match caps {
            "small" => Caps::Small,
            "all" => Caps::All,
            _ => Caps::None,
        }),
        baseline: attr_percent(source, "baseline"),
        spacing: attr_i32(source, "spc"),
        color: source
            .child_local("solidFill")
            .and_then(color)
            .or(grad_color),
        highlight: source.child_local("highlight").and_then(color),
        fonts: fonts(source),
        link: source
            .child_local("hlinkClick")
            .and_then(|own| link(own, links, slides)),
        language: attr("lang").map(str::to_owned),
    }
}

#[inline(never)]
fn link(source: &XmlElement, links: &Links, slides: &Slides) -> Option<Link> {
    let (link, target) = links.find(relation(source, "id")?)?;
    if link.external {
        return Some(Link::Url(target.clone()));
    }
    super::slide_index(slides, target).map(Link::Slide)
}

#[inline(never)]
pub(super) fn paragraph(source: &XmlElement, links: &Links, slides: &Slides) -> Paragraph {
    let look = source.child_local("pPr");
    let format = |run: &XmlElement| {
        let own = run.child_local("rPr");
        own.map(|own| run_format(own, links, slides))
            .unwrap_or_default()
    };
    let text = |run: &XmlElement| {
        let text = run.child_local("t").map(|text| text.text().to_string());
        text.unwrap_or_default()
    };
    let mut runs = Vec::new();
    for run in source.elements() {
        let kind = match &*run.name.local {
            "r" => RunKind::Text(text(run)),
            "br" => RunKind::LineBreak,
            "fld" => RunKind::Field {
                kind: FieldKind::from_name(run.attr_unqualified("type").unwrap_or_default()),
                text: text(run),
            },
            _ => continue,
        };
        runs.push(Run {
            kind,
            format: format(run),
        });
    }
    Paragraph {
        level: look
            .and_then(|look| attr_u8(look, "lvl"))
            .unwrap_or_default(),
        format: look.map(para_format).unwrap_or_default(),
        runs,
        end: source
            .child_local("endParaRPr")
            .map(|end| run_format(end, links, slides))
            .unwrap_or_default(),
    }
}
