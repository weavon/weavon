//! The property elements, in the order that the schema of ECMA-376 asks for.

use crate::model::{
    Align, Baseline, Border, CellProps, Highlight, Insets, LineSpacing, LineStyle, Outline,
    ParaBorders, ParaProps, RunProps, Space, Strike, StyleId, TabKind, TabLeader, TabStop,
    TableBorders, TableProps, UnderlineKind, VerticalAlign, is_block_align,
};
use crate::units::{Color, ListLevel, Twips};
use crate::xml_write::{Attr, XmlWriter};

/// The list level and the `w:numId` of a paragraph.
#[derive(Debug, Clone, Copy)]
pub(super) struct ListMark {
    pub(super) level: ListLevel,
    pub(super) number: usize,
}

/// The children of `w:pPr`, without the run format of the mark and the section.
#[inline(never)]
pub(super) fn paragraph(
    xml: &mut XmlWriter,
    style: Option<&StyleId>,
    list: Option<ListMark>,
    props: &ParaProps,
) {
    if let Some(style) = style {
        xml.value("w:pStyle", Attr::Str(style.as_str()));
    }
    xml.toggle("w:keepNext", props.keep_next);
    xml.toggle("w:keepLines", props.keep_lines);
    xml.toggle("w:pageBreakBefore", props.page_break_before);
    xml.toggle("w:widowControl", props.widow_control);
    if let Some(list) = list {
        xml.start("w:numPr", &[]);
        xml.value("w:ilvl", Attr::Uint(u64::from(list.level.get())));
        xml.value("w:numId", Attr::Uint(list.number as u64));
        xml.end();
    }
    if let Some(borders) = &props.borders {
        para_borders(xml, borders);
    }
    shading(xml, props.shading);
    if let Some(tabs) = &props.tabs {
        xml.group("w:tabs", |xml| tabs.iter().for_each(|stop| tab(xml, stop)));
    }
    xml.toggle("w:bidi", props.right_to_left);
    spacing(xml, props);
    indent(xml, props);
    xml.toggle("w:contextualSpacing", props.contextual_spacing);
    if let Some(align) = props.align {
        let name = match align {
            Align::Start => "left",
            Align::Center => "center",
            Align::End => "right",
            Align::Justify => "both",
            Align::Distribute => "distribute",
        };
        xml.value("w:jc", Attr::Str(name));
    }
    if let Some(outline) = props.outline {
        let level = match outline {
            Outline::Heading(level) => u64::from(level.get() - 1),
            Outline::BodyText => 9,
        };
        xml.value("w:outlineLvl", Attr::Uint(level));
    }
}

#[inline(never)]
fn spacing(xml: &mut XmlWriter, props: &ParaProps) {
    if props.space_before.is_none() && props.space_after.is_none() && props.line.is_none() {
        return;
    }
    xml.open_tag("w:spacing");
    let mut space = |value: Option<Space>, [twips, lines, auto]: [&'static str; 3]| match value {
        Some(Space::Twips(length)) => {
            xml.attr(twips, Attr::Uint(u64::from(length.get())));
            xml.attr(lines, Attr::Uint(0));
            xml.attr(auto, Attr::Uint(0));
        }
        Some(Space::Lines(count)) => {
            xml.attr(lines, Attr::Uint(u64::from(count.get())));
            xml.attr(auto, Attr::Uint(0));
        }
        Some(Space::Auto) => xml.attr(auto, Attr::Uint(1)),
        None => {}
    };
    space(
        props.space_before,
        ["w:before", "w:beforeLines", "w:beforeAutospacing"],
    );
    space(
        props.space_after,
        ["w:after", "w:afterLines", "w:afterAutospacing"],
    );
    if let Some(line) = props.line {
        let (value, rule) = match line {
            LineSpacing::Multiple(value) => (value, "auto"),
            LineSpacing::AtLeast(value) => (value, "atLeast"),
            LineSpacing::Exact(value) => (value, "exact"),
        };
        xml.attr("w:line", Attr::Uint(u64::from(value.get())));
        xml.attr("w:lineRule", Attr::Str(rule));
    }
    xml.close_empty();
}

#[inline(never)]
fn indent(xml: &mut XmlWriter, props: &ParaProps) {
    if props.indent_start.is_none() && props.indent_end.is_none() && props.indent_first.is_none() {
        return;
    }
    xml.open_tag("w:ind");
    if let Some(start) = props.indent_start {
        xml.attr("w:left", Attr::Int(i64::from(start.get())));
    }
    if let Some(end) = props.indent_end {
        xml.attr("w:right", Attr::Int(i64::from(end.get())));
    }
    if let Some(first) = props.indent_first {
        match first.get() {
            0 => {
                xml.attr("w:firstLine", Attr::Int(0));
                xml.attr("w:hanging", Attr::Int(0));
            }
            hanging @ ..0 => xml.attr("w:hanging", Attr::Int(-i64::from(hanging))),
            line => xml.attr("w:firstLine", Attr::Int(i64::from(line))),
        }
    }
    xml.close_empty();
}

fn tab(xml: &mut XmlWriter, stop: &TabStop) {
    let kind = match stop.kind {
        TabKind::Start => "left",
        TabKind::Center => "center",
        TabKind::End => "right",
        TabKind::Decimal => "decimal",
        TabKind::Bar => "bar",
        TabKind::Clear => "clear",
    };
    let leader = match stop.leader {
        TabLeader::None => "none",
        TabLeader::Dot => "dot",
        TabLeader::Hyphen => "hyphen",
        TabLeader::Underscore => "underscore",
        TabLeader::MiddleDot => "middleDot",
    };
    xml.empty(
        "w:tab",
        &[
            ("w:val", Attr::Str(kind)),
            ("w:leader", Attr::Str(leader)),
            ("w:pos", Attr::Int(i64::from(stop.position.get()))),
        ],
    );
}

#[inline(never)]
fn border(xml: &mut XmlWriter, name: &'static str, border: Option<Border>) {
    match border {
        Some(Border::Line {
            style,
            width,
            space,
            color,
        }) => {
            let style = match style {
                LineStyle::Single => "single",
                LineStyle::Thick => "thick",
                LineStyle::Double => "double",
                LineStyle::Triple => "triple",
                LineStyle::Dotted => "dotted",
                LineStyle::Dashed => "dashed",
                LineStyle::DotDash => "dotDash",
                LineStyle::DotDotDash => "dotDotDash",
                LineStyle::Wave => "wave",
                LineStyle::Inset => "inset",
                LineStyle::Outset => "outset",
            };
            xml.empty(
                name,
                &[
                    ("w:val", Attr::Str(style)),
                    ("w:sz", Attr::Uint(u64::from(width.get()))),
                    ("w:space", Attr::Uint(u64::from(space.min(31)))),
                    ("w:color", Attr::Color(color)),
                ],
            );
        }
        Some(Border::None) => xml.value(name, Attr::Str("nil")),
        None => {}
    }
}

fn para_borders(xml: &mut XmlWriter, borders: &ParaBorders) {
    let side = |side: Option<Border>| side.or(Some(Border::None));
    xml.start("w:pBdr", &[]);
    border(xml, "w:top", side(borders.top));
    border(xml, "w:left", side(borders.left));
    border(xml, "w:bottom", side(borders.bottom));
    border(xml, "w:right", side(borders.right));
    border(xml, "w:between", side(borders.between));
    xml.end();
}

fn shading(xml: &mut XmlWriter, fill: Option<Color>) {
    if let Some(fill) = fill {
        xml.empty(
            "w:shd",
            &[
                ("w:val", Attr::Str("clear")),
                ("w:color", Attr::Str("auto")),
                ("w:fill", Attr::Color(fill)),
            ],
        );
    }
}

/// The children of `w:rPr`.
#[inline(never)]
pub(super) fn run(xml: &mut XmlWriter, style: Option<&StyleId>, props: &RunProps) {
    if let Some(style) = style {
        xml.value("w:rStyle", Attr::Str(style.as_str()));
    }
    fonts(xml, props);
    xml.toggle("w:b", props.bold);
    xml.toggle("w:bCs", props.bold);
    xml.toggle("w:i", props.italic);
    xml.toggle("w:iCs", props.italic);
    xml.toggle("w:caps", props.caps);
    xml.toggle("w:smallCaps", props.small_caps);
    match props.strike {
        Some(Strike::None) => {
            xml.toggle("w:strike", Some(false));
            xml.toggle("w:dstrike", Some(false));
        }
        Some(Strike::Single) => xml.toggle("w:strike", Some(true)),
        Some(Strike::Double) => xml.toggle("w:dstrike", Some(true)),
        None => {}
    }
    xml.toggle("w:vanish", props.hidden);
    if let Some(color) = props.color {
        xml.value("w:color", Attr::Color(color));
    }
    if let Some(spacing) = props.letter_spacing {
        xml.value("w:spacing", Attr::Int(i64::from(spacing.get())));
    }
    if let Some(kerning) = props.kerning {
        xml.value("w:kern", Attr::Uint(u64::from(kerning.get())));
    }
    if let Some(size) = props.size {
        xml.value("w:sz", Attr::Uint(u64::from(size.get())));
    }
    if let Some(size) = props.size_complex {
        xml.value("w:szCs", Attr::Uint(u64::from(size.get())));
    }
    if let Some(highlight) = props.highlight {
        xml.value("w:highlight", Attr::Str(Highlight::name(highlight)));
    }
    if let Some(underline) = props.underline {
        let kind = underline.kind.name();
        if underline.kind == UnderlineKind::None {
            xml.value("w:u", Attr::Str(kind));
        } else {
            xml.empty(
                "w:u",
                &[
                    ("w:val", Attr::Str(kind)),
                    ("w:color", Attr::Color(underline.color)),
                ],
            );
        }
    }
    shading(xml, props.shading);
    if let Some(baseline) = props.baseline {
        let name = match baseline {
            Baseline::Normal => "baseline",
            Baseline::Superscript => "superscript",
            Baseline::Subscript => "subscript",
        };
        xml.value("w:vertAlign", Attr::Str(name));
    }
    xml.toggle("w:rtl", props.right_to_left);
    texts(
        xml,
        "w:lang",
        &[
            ("w:val", props.language.as_deref()),
            ("w:eastAsia", props.language_east_asia.as_deref()),
            ("w:bidi", props.language_complex.as_deref()),
        ],
    );
}

fn fonts(xml: &mut XmlWriter, props: &RunProps) {
    texts(
        xml,
        "w:rFonts",
        &[
            ("w:ascii", props.font.as_deref()),
            ("w:hAnsi", props.font_high_ansi.as_deref()),
            ("w:eastAsia", props.font_east_asia.as_deref()),
            ("w:cs", props.font_complex.as_deref()),
        ],
    );
}

#[inline(never)]
fn texts(xml: &mut XmlWriter, name: &'static str, values: &[(&'static str, Option<&str>)]) {
    if !values.iter().any(|(_, value)| value.is_some()) {
        return;
    }
    xml.open_tag(name);
    for &(key, value) in values {
        if let Some(value) = value {
            xml.attr(key, Attr::Str(value));
        }
    }
    xml.close_empty();
}

/// The children of `w:tblPr` from `w:jc` to `w:tblCellMar`. `layout` is the
/// element between the borders and the margins.
#[inline(never)]
pub(super) fn table(xml: &mut XmlWriter, props: &TableProps, layout: Option<&'static str>) {
    if let Some(align) = props.align.filter(|align| is_block_align(*align)) {
        let name = match align {
            Align::Center => "center",
            Align::End => "right",
            _ => "left",
        };
        xml.value("w:jc", Attr::Str(name));
    }
    if let Some(indent) = props.indent {
        xml.empty(
            "w:tblInd",
            &[
                ("w:w", Attr::Int(i64::from(indent.get()))),
                ("w:type", Attr::Str("dxa")),
            ],
        );
    }
    xml.group("w:tblBorders", |xml| table_borders(xml, &props.borders));
    if let Some(layout) = layout {
        xml.empty("w:tblLayout", &[("w:type", Attr::Str(layout))]);
    }
    if let Some(margins) = props.cell_margins {
        insets(xml, "w:tblCellMar", margins);
    }
}

fn table_borders(xml: &mut XmlWriter, borders: &TableBorders) {
    border(xml, "w:top", borders.top);
    border(xml, "w:left", borders.left);
    border(xml, "w:bottom", borders.bottom);
    border(xml, "w:right", borders.right);
    border(xml, "w:insideH", borders.inside_h);
    border(xml, "w:insideV", borders.inside_v);
}

fn insets(xml: &mut XmlWriter, name: &'static str, insets: Insets) {
    xml.start(name, &[]);
    side(xml, "w:top", insets.top);
    side(xml, "w:left", insets.left);
    side(xml, "w:bottom", insets.bottom);
    side(xml, "w:right", insets.right);
    xml.end();
}

fn side(xml: &mut XmlWriter, name: &'static str, length: Twips) {
    xml.empty(
        name,
        &[
            ("w:w", Attr::Uint(u64::from(length.get()))),
            ("w:type", Attr::Str("dxa")),
        ],
    );
}

/// The children of `w:tcPr` after the width and the spans.
#[inline(never)]
pub(super) fn cell(xml: &mut XmlWriter, props: &CellProps) {
    xml.group("w:tcBorders", |xml| table_borders(xml, &props.borders));
    shading(xml, props.shading);
    if let Some(margins) = props.margins {
        insets(xml, "w:tcMar", margins);
    }
    if let Some(align) = props.vertical_align {
        xml.value("w:vAlign", Attr::Str(vertical(align)));
    }
}

pub(super) const fn vertical(align: VerticalAlign) -> &'static str {
    match align {
        VerticalAlign::Top => "top",
        VerticalAlign::Center => "center",
        VerticalAlign::Bottom => "bottom",
    }
}
