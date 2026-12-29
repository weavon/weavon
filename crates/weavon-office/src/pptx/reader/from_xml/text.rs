//! Text frames, paragraphs and runs.

use weavon_archive::xml::XmlElement;
use weavon_pptx_scene::numbering::NumberStyle;
use weavon_pptx_scene::source::*;
use weavon_pptx_scene::units::{FontSize, Percent};

use super::drawing::{color, number};
use super::{Links, Scope, Slides, flag, relation};

pub(super) fn body(source: Option<&XmlElement>, scope: &Scope<'_>) -> TextBody {
    let Some(source) = source else {
        return TextBody::default();
    };
    TextBody {
        frame: source.child_local("bodyPr").map(frame).unwrap_or_default(),
        list_style: source
            .child_local("lstStyle")
            .map(text_style)
            .unwrap_or_default(),
        paragraphs: source
            .children_local("p")
            .map(|item| paragraph(item, &scope.links, scope.slides))
            .collect(),
    }
}

pub(super) fn anchor(name: &str) -> Option<Anchor> {
    Some(match name {
        "t" => Anchor::Top,
        "ctr" => Anchor::Center,
        "b" => Anchor::Bottom,
        "just" | "dist" => Anchor::Spread,
        _ => return None,
    })
}

fn frame(source: &XmlElement) -> FrameSource {
    let normal = source
        .child_local("normAutofit")
        .map(|fit| Autofit::normal(number(fit, "fontScale"), number(fit, "lnSpcReduction")));
    let shape = source
        .child_local("spAutoFit")
        .map(|_| Autofit::ShapeAutofit);
    let none = source.child_local("noAutofit").map(|_| Autofit::NoAutofit);
    FrameSource {
        insets: Sides {
            left: number(source, "lIns"),
            top: number(source, "tIns"),
            right: number(source, "rIns"),
            bottom: number(source, "bIns"),
        },
        anchor: source.attr_unqualified("anchor").and_then(anchor),
        centered: flag(source, "anchorCtr"),
        wrap: source.attr_unqualified("wrap").map(|wrap| wrap != "none"),
        direction: source
            .attr_unqualified("vert")
            .and_then(TextDirection::from_name),
        columns: number(source, "numCol"),
        column_gap: number(source, "spcCol"),
        autofit: normal.or(shape).or(none),
    }
}

pub(super) fn text_style(source: &XmlElement) -> TextStyle {
    let mut start = TextStyle::default();
    start.all = source
        .child_local("defPPr")
        .map(para_format)
        .unwrap_or_default();
    (0..9).fold(start, |style, level| {
        match source.child_local(&format!("lvl{}pPr", level + 1)) {
            Some(own) => style.with_level(level, para_format(own)),
            None => style,
        }
    })
}

fn spacing(source: &XmlElement) -> Option<Spacing> {
    let percent = source
        .child_local("spcPct")
        .and_then(|part| number(part, "val"));
    let points = source
        .child_local("spcPts")
        .and_then(|part| number(part, "val"));
    percent
        .map(Spacing::Percent)
        .or(points.map(Spacing::Points))
}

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
    number(source, name).map(FontSize::new)
}

fn para_format(source: &XmlElement) -> ParaSource {
    let part = |name| source.child_local(name);
    let char = part("buChar").and_then(|own| own.attr_unqualified("char"));
    let auto = part("buAutoNum").and_then(|own| {
        Some(Bullet::Number {
            style: NumberStyle::from_name(own.attr_unqualified("type")?)?,
            start: number(own, "startAt").unwrap_or(1),
        })
    });
    let picture = part("buBlip").map(|_| Bullet::Char("•".to_owned()));
    let percent = part("buSzPct").and_then(|own| number::<Percent>(own, "val"));
    let points = part("buSzPts").and_then(|own| font_size(own, "val"));
    let bullet_size = percent
        .map(BulletSize::Percent)
        .or(points.map(BulletSize::Points));
    let tabs = part("tabLst").map(|list| {
        let stops = list.children_local("tab").map(|tab| Tab {
            at: number(tab, "pos").unwrap_or_default(),
            align: match tab.attr_unqualified("algn") {
                Some("ctr") => TabAlign::Center,
                Some("r") => TabAlign::Right,
                Some("dec") => TabAlign::Decimal,
                _ => TabAlign::Left,
            },
        });
        stops.collect()
    });
    ParaSource {
        margin_left: number(source, "marL"),
        margin_right: number(source, "marR"),
        indent: number(source, "indent"),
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
            .map(|run| run_format(run, &Links::default(), &Slides::new()))
            .unwrap_or_default(),
    }
}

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

pub(super) fn run_format(source: &XmlElement, links: &Links, slides: &Slides) -> RunSource {
    let attr = |name| source.attr_unqualified(name);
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
        baseline: number(source, "baseline"),
        spacing: number(source, "spc"),
        color: source.child_local("solidFill").and_then(color).or_else(|| {
            source
                .child_local("gradFill")?
                .child_local("gsLst")?
                .children_local("gs")
                .find_map(color)
        }),
        highlight: source.child_local("highlight").and_then(color),
        fonts: fonts(source),
        link: source
            .child_local("hlinkClick")
            .and_then(|own| link(own, links, slides)),
        language: attr("lang").map(str::to_owned),
    }
}

fn link(source: &XmlElement, links: &Links, slides: &Slides) -> Option<Link> {
    let (link, target) = links.find(relation(source, "id")?)?;
    if link.external {
        return Some(Link::Url(target.clone()));
    }
    slides.get(target).copied().map(Link::Slide)
}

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
    let runs = source.elements().filter_map(|run| {
        let kind = match &*run.name.local {
            "r" => RunKind::Text(text(run)),
            "br" => RunKind::LineBreak,
            "fld" => RunKind::Field {
                kind: FieldKind::from_name(run.attr_unqualified("type").unwrap_or_default()),
                text: text(run),
            },
            _ => return None,
        };
        Some(Run {
            kind,
            format: format(run),
        })
    });
    Paragraph {
        level: look
            .and_then(|look| number(look, "lvl"))
            .unwrap_or_default(),
        format: look.map(para_format).unwrap_or_default(),
        runs: runs.collect(),
        end: source
            .child_local("endParaRPr")
            .map(|end| run_format(end, links, slides))
            .unwrap_or_default(),
    }
}
