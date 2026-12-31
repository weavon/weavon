//! The property elements, in the order that the schema of ECMA-376 asks for.

use std::fmt::Display;

use crate::model::{
    Align, Baseline, Border, CellProps, Highlight, Insets, LineSpacing, LineStyle, Outline,
    ParaBorders, ParaProps, RunProps, Space, Strike, StyleId, TabKind, TabLeader, TabStop,
    TableBorders, TableProps, UnderlineKind, VerticalAlign, is_block_align,
};
use crate::units::{Color, ListLevel, Twips};
use crate::xml_write::XmlWriter;

/// The list level and the `w:numId` of a paragraph.
#[derive(Debug, Clone, Copy)]
pub(super) struct ListMark {
    pub(super) level: ListLevel,
    pub(super) number: usize,
}

/// The children of `w:pPr`, without the run format of the mark and the section.
pub(super) fn paragraph(
    xml: &mut XmlWriter,
    style: Option<&StyleId>,
    list: Option<ListMark>,
    props: &ParaProps,
) {
    if let Some(style) = style {
        xml.value("w:pStyle", style);
    }
    xml.toggle("w:keepNext", props.keep_next);
    xml.toggle("w:keepLines", props.keep_lines);
    xml.toggle("w:pageBreakBefore", props.page_break_before);
    xml.toggle("w:widowControl", props.widow_control);
    if let Some(list) = list {
        xml.start("w:numPr", &[]);
        xml.value("w:ilvl", &list.level);
        xml.value("w:numId", &list.number);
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
        xml.value("w:jc", &name);
    }
    if let Some(outline) = props.outline {
        let level = match outline {
            Outline::Heading(level) => level.get() - 1,
            Outline::BodyText => 9,
        };
        xml.value("w:outlineLvl", &level);
    }
}

fn spacing(xml: &mut XmlWriter, props: &ParaProps) {
    let mut out = Attributes::new();
    let mut space = |value: Option<Space>, [twips, lines, auto]: [&'static str; 3]| match value {
        Some(Space::Twips(length)) => {
            out.push(twips, length.get());
            // Without these two, a value of the style in lines or `auto` wins.
            out.push(lines, 0);
            out.push(auto, 0);
        }
        Some(Space::Lines(count)) => {
            out.push(lines, count.get());
            out.push(auto, 0);
        }
        Some(Space::Auto) => out.push(auto, 1),
        None => {}
    };
    let before = ["w:before", "w:beforeLines", "w:beforeAutospacing"];
    space(props.space_before, before);
    let after = ["w:after", "w:afterLines", "w:afterAutospacing"];
    space(props.space_after, after);
    let rule = props.line.map(|line| match line {
        LineSpacing::Multiple(value) => (value, "auto"),
        LineSpacing::AtLeast(value) => (value, "atLeast"),
        LineSpacing::Exact(value) => (value, "exact"),
    });
    if let Some((value, _)) = rule {
        out.push("w:line", value.get());
    }
    let mut all = out.all();
    if let Some((_, rule)) = &rule {
        all.push(("w:lineRule", rule));
    }
    if !all.is_empty() {
        xml.empty("w:spacing", &all);
    }
}

fn indent(xml: &mut XmlWriter, props: &ParaProps) {
    let mut out = Attributes::new();
    if let Some(start) = props.indent_start {
        out.push("w:left", start.get());
    }
    if let Some(end) = props.indent_end {
        out.push("w:right", end.get());
    }
    if let Some(first) = props.indent_first {
        // Word takes `w:hanging` before `w:firstLine`, so a value of 0 must
        // state both to remove the hanging indent of a style.
        match first.get() {
            0 => {
                out.push("w:firstLine", 0);
                out.push("w:hanging", 0);
            }
            hanging @ ..0 => out.push("w:hanging", -hanging),
            line => out.push("w:firstLine", line),
        }
    }
    let all = out.all();
    if !all.is_empty() {
        xml.empty("w:ind", &all);
    }
}

/// Attributes with numbers, which an element borrows.
struct Attributes(Vec<(&'static str, i64)>);

impl Attributes {
    fn new() -> Self {
        Self(Vec::new())
    }

    fn push(&mut self, name: &'static str, value: impl Into<i64>) {
        self.0.push((name, value.into()));
    }

    fn all(&self) -> Vec<(&'static str, &dyn Display)> {
        let mut all: Vec<(&'static str, &dyn Display)> = Vec::with_capacity(self.0.len());
        for (name, value) in &self.0 {
            all.push((*name, value));
        }
        all
    }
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
            ("w:val", &kind),
            ("w:leader", &leader),
            ("w:pos", &stop.position),
        ],
    );
}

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
                    ("w:val", &style),
                    ("w:sz", &width),
                    ("w:space", &space.min(31)),
                    ("w:color", &color),
                ],
            );
        }
        Some(Border::None) => xml.value(name, &"nil"),
        None => {}
    }
}

fn para_borders(xml: &mut XmlWriter, borders: &ParaBorders) {
    // `ParaProps::borders` replaces the borders of the style, so a side with no
    // border must say so.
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
            &[("w:val", &"clear"), ("w:color", &"auto"), ("w:fill", &fill)],
        );
    }
}

/// The children of `w:rPr`.
pub(super) fn run(xml: &mut XmlWriter, style: Option<&StyleId>, props: &RunProps) {
    if let Some(style) = style {
        xml.value("w:rStyle", style);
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
        xml.value("w:color", &color);
    }
    if let Some(spacing) = props.letter_spacing {
        xml.value("w:spacing", &spacing);
    }
    if let Some(kerning) = props.kerning {
        xml.value("w:kern", &kerning);
    }
    if let Some(size) = props.size {
        xml.value("w:sz", &size);
    }
    if let Some(size) = props.size_complex {
        xml.value("w:szCs", &size);
    }
    if let Some(highlight) = props.highlight {
        xml.value("w:highlight", &Highlight::name(highlight));
    }
    if let Some(underline) = props.underline {
        let kind = underline.kind.name();
        if underline.kind == UnderlineKind::None {
            xml.value("w:u", &kind);
        } else {
            xml.empty("w:u", &[("w:val", &kind), ("w:color", &underline.color)]);
        }
    }
    shading(xml, props.shading);
    if let Some(baseline) = props.baseline {
        let name = match baseline {
            Baseline::Normal => "baseline",
            Baseline::Superscript => "superscript",
            Baseline::Subscript => "subscript",
        };
        xml.value("w:vertAlign", &name);
    }
    xml.toggle("w:rtl", props.right_to_left);
    texts(
        xml,
        "w:lang",
        [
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
        [
            ("w:ascii", props.font.as_deref()),
            ("w:hAnsi", props.font_high_ansi.as_deref()),
            ("w:eastAsia", props.font_east_asia.as_deref()),
            ("w:cs", props.font_complex.as_deref()),
        ],
    );
}

fn texts<const N: usize>(
    xml: &mut XmlWriter,
    name: &'static str,
    values: [(&'static str, Option<&str>); N],
) {
    let mut attributes: Vec<(&'static str, &dyn Display)> = Vec::with_capacity(N);
    for (key, value) in &values {
        if let Some(value) = value {
            attributes.push((*key, value));
        }
    }
    if !attributes.is_empty() {
        xml.empty(name, &attributes);
    }
}

/// The children of `w:tblPr` from `w:jc` to `w:tblCellMar`. `layout` is the
/// element between the borders and the margins.
pub(super) fn table(xml: &mut XmlWriter, props: &TableProps, layout: Option<&'static str>) {
    if let Some(align) = props.align.filter(|align| is_block_align(*align)) {
        let name = match align {
            Align::Center => "center",
            Align::End => "right",
            _ => "left",
        };
        xml.value("w:jc", &name);
    }
    if let Some(indent) = props.indent {
        xml.empty("w:tblInd", &[("w:w", &indent), ("w:type", &"dxa")]);
    }
    xml.group("w:tblBorders", |xml| table_borders(xml, &props.borders));
    if let Some(layout) = layout {
        xml.empty("w:tblLayout", &[("w:type", &layout)]);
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
    xml.empty(name, &[("w:w", &length), ("w:type", &"dxa")]);
}

/// The children of `w:tcPr` after the width and the spans.
pub(super) fn cell(xml: &mut XmlWriter, props: &CellProps) {
    xml.group("w:tcBorders", |xml| table_borders(xml, &props.borders));
    shading(xml, props.shading);
    if let Some(margins) = props.margins {
        insets(xml, "w:tcMar", margins);
    }
    if let Some(align) = props.vertical_align {
        xml.value("w:vAlign", &vertical(align));
    }
}

pub(super) const fn vertical(align: VerticalAlign) -> &'static str {
    match align {
        VerticalAlign::Top => "top",
        VerticalAlign::Center => "center",
        VerticalAlign::Bottom => "bottom",
    }
}
