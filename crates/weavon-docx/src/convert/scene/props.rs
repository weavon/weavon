use std::collections::HashMap;
use std::num::NonZeroU16;

use weavon_ast::Text;
use weavon_scene::{
    Align, Baseline, Border, Color, ColorRef, Column, ColumnLayout, Columns, Direction, Indent,
    LangSet, Length, LineFraction, LineHundredths, LineSpacing, NonEmpty, Orientation,
    OutlineLevel, PageMargins, PageNumbering, PageSetup, PageSize, ParaFormat, PositiveLength,
    RunFormat, SectionStart, Shading, SignedLength, Space, Strike, TabAlign, TabLeader, TabStop,
    TabStops, ThemeColor, Underline, UnderlineStyle, VerticalAlign, WordSection,
};

use super::table::{self, BOTTOM, END, INSIDE_H, START, Sides, TOP};
use super::table_style::TableStyle;
use crate::ns::DocxNs;
use crate::xml::{CompactDoc, ElemRef};

const MAX_BASED_ON_CHAIN: usize = 32;

#[derive(Debug, Clone, Default)]
pub(super) struct ParaProps {
    space_before: Option<Space>,
    space_after: Option<Space>,
    line: Option<LineSpacing>,
    contextual_spacing: Option<bool>,
    start: Option<Indent>,
    end: Option<Indent>,
    first_line: Option<Indent>,
    align: Option<Align>,
    rtl: Option<bool>,
    keep_next: Option<bool>,
    keep_lines: Option<bool>,
    page_break_before: Option<bool>,
    widow_control: Option<bool>,
    ignore_grid: Option<bool>,
    outline_level: Option<Option<OutlineLevel>>,
    borders: Sides,
    shading: Option<Option<Shading>>,
    /// The stops of `w:tabs`. A [`TabAlign::Clear`] stop removes the stop of
    /// a lower style at its position.
    tabs: Vec<TabStop>,
    num: Option<u32>,
    level: Option<u8>,
    has_unmodeled: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct RunProps {
    size: Option<PositiveLength>,
    size_cs: Option<PositiveLength>,
    color: Option<ColorRef>,
    highlight: Option<Option<Color>>,
    bold: Option<bool>,
    italic: Option<bool>,
    caps: Option<bool>,
    small_caps: Option<bool>,
    strike: Option<Strike>,
    underline: Option<Option<Underline>>,
    baseline: Option<Baseline>,
    position: Option<SignedLength>,
    spacing: Option<SignedLength>,
    kerning: Option<Option<Length>>,
    hidden: Option<bool>,
    rtl: Option<bool>,
    lang: Option<LangSet>,
    font_ascii: Option<FontRef>,
    font_h_ansi: Option<FontRef>,
    font_east_asia: Option<FontRef>,
    font_cs: Option<FontRef>,
    emboss: Option<bool>,
    scale: Option<Option<u16>>,
    border: Option<Option<Border>>,
    shading: Option<Option<Shading>>,
    has_unmodeled: bool,
}

#[derive(Debug, Clone)]
enum FontRef {
    Name(String),
    MajorLatin,
    MinorLatin,
    MajorEa,
    MinorEa,
    MajorBidi,
    MinorBidi,
}

#[derive(Debug, Default)]
pub(super) struct ThemeFonts {
    major_latin: Option<String>,
    minor_latin: Option<String>,
    major_ea: Option<String>,
    minor_ea: Option<String>,
    major_bidi: Option<String>,
    minor_bidi: Option<String>,
}

impl ThemeFonts {
    pub(super) fn read(doc: Option<&CompactDoc>) -> Self {
        fn child<'a>(el: ElemRef<'a>, name: &str) -> Option<ElemRef<'a>> {
            el.elements().find(|c| c.local_is(name))
        }
        let face = |group: &str, script: &str| {
            let scheme = child(child(doc?.root(), "themeElements")?, "fontScheme")?;
            let value = child(child(scheme, group)?, script)?.attr_unqualified("typeface")?;
            Some(value.trim().to_owned()).filter(|value| !value.is_empty())
        };
        Self {
            major_latin: face("majorFont", "latin"),
            minor_latin: face("minorFont", "latin"),
            major_ea: face("majorFont", "ea"),
            minor_ea: face("minorFont", "ea"),
            major_bidi: face("majorFont", "cs"),
            minor_bidi: face("minorFont", "cs"),
        }
    }
}

macro_rules! over {
    ($self:ident, $top:ident, $($field:ident),*) => {
        $(if $top.$field.is_some() {
            $self.$field = $top.$field.clone();
        })*
    };
}

impl ParaProps {
    pub(super) fn over(&mut self, top: &Self) {
        over!(
            self,
            top,
            space_before,
            space_after,
            line,
            contextual_spacing,
            start,
            end,
            first_line,
            align,
            rtl,
            keep_next,
            keep_lines,
            page_break_before,
            widow_control,
            ignore_grid,
            outline_level,
            shading,
            num,
            level
        );
        table::over_sides(&mut self.borders, &top.borders);
        self.tabs.extend_from_slice(&top.tabs);
        self.has_unmodeled |= top.has_unmodeled;
    }

    /// The `w:numId` and the `w:ilvl` of a paragraph with these style
    /// properties and the direct properties `direct`. A value in `direct`
    /// wins. The level is 0 when no `w:ilvl` sets it.
    #[inline(never)]
    pub(super) fn list(&self, direct: &Self) -> Option<(u32, u8)> {
        let num = direct.num.or(self.num)?;
        Some((num, direct.level.or(self.level).unwrap_or(0)))
    }

    /// The properties set a `w:numId`, so a list level applies after the
    /// style (ECMA-376 17.7.2).
    pub(super) fn numbered(&self) -> bool {
        self.num.is_some()
    }

    pub(super) fn format(&self) -> ParaFormat {
        let mut f = ParaFormat::default();
        f.widow_control = true;
        macro_rules! set {
            ($($field:ident),*) => {
                $(if let Some(value) = self.$field {
                    f.$field = value;
                })*
            };
        }
        set!(
            space_before,
            space_after,
            line,
            contextual_spacing,
            start,
            end,
            first_line,
            align,
            keep_next,
            keep_lines,
            page_break_before,
            widow_control,
            ignore_grid,
            outline_level,
            shading
        );
        if self.rtl == Some(true) {
            f.direction = Direction::Rtl;
        }
        let mut tabs = TabStops::from_source(self.tabs.clone()).get().to_vec();
        tabs.retain(|stop| stop.align != TabAlign::Clear);
        f.tabs = TabStops::from_source(tabs);
        let side = |at: usize| self.borders[at].flatten();
        let borders = &mut f.borders;
        (borders.top, borders.start) = (side(TOP), side(START));
        (borders.bottom, borders.end) = (side(BOTTOM), side(END));
        borders.between = side(INSIDE_H);
        f.has_unmodeled = self.has_unmodeled;
        f
    }

    pub(super) fn read(ns: &DocxNs, ppr: ElemRef<'_>) -> Self {
        let mut p = Self::default();
        for child in ppr.elements().filter(|c| ns.in_w(*c)) {
            let w = |name: &str| child.attr_w(ns.w_uri, name);
            weavon_ast::match_name! { child.local(),
                "spacing" => {
                    p.space_before = space(w("before"), w("beforeLines"), w("beforeAutospacing"));
                    p.space_after = space(w("after"), w("afterLines"), w("afterAutospacing"));
                    p.line = w("line").and_then(|line| line_spacing(line, w("lineRule")));
                },
                "ind" => {
                    p.start = indent(w("start").or(w("left")), w("startChars").or(w("leftChars")));
                    p.end = indent(w("end").or(w("right")), w("endChars").or(w("rightChars")));
                    let hanging = w("hanging").and_then(twips).map(|n| -n);
                    p.first_line = match hanging {
                        Some(n) => Some(signed_indent(n)),
                        None => indent(w("firstLine"), w("firstLineChars")),
                    };
                },
                "jc" => p.align = w("val").map(align),
                "tabs" => {
                    p.tabs.clear();
                    for t in child.elements() {
                        if ns.is_w(t, "tab")
                            && let Some(stop) = tab_stop(ns, t)
                        {
                            p.tabs.push(stop);
                        }
                    }
                },
                "pBdr" => p.borders = table::sides(ns, child),
                "numPr" => {
                    let val = |name| decimal(ns.w_attr_val(ns.w_child(child, name)?));
                    p.num = val("numId");
                    p.level = val("ilvl").and_then(|level| level.try_into().ok());
                },
                "shd" => p.shading = Some(table::shading(ns, child)),
                "contextualSpacing" => p.contextual_spacing = Some(on(ns, child)),
                "bidi" => p.rtl = Some(on(ns, child)),
                "keepNext" => p.keep_next = Some(on(ns, child)),
                "keepLines" => p.keep_lines = Some(on(ns, child)),
                "pageBreakBefore" => p.page_break_before = Some(on(ns, child)),
                "snapToGrid" => p.ignore_grid=Some(!on(ns,child)),
                "widowControl" => p.widow_control = Some(on(ns, child)),
                "outlineLvl" => {
                    p.outline_level = w("val")
                        .and_then(|v| v.trim().parse::<u8>().ok())
                        .map(OutlineLevel::new);
                },
                "pStyle" | "rPr" | "sectPr" | "pPrChange" | "cnfStyle" | "divId" => {},
                _ => p.has_unmodeled = true,
            }
        }
        p
    }
}

impl RunProps {
    pub(super) fn over(&mut self, top: &Self) {
        over!(
            self,
            top,
            size,
            size_cs,
            color,
            highlight,
            bold,
            italic,
            caps,
            small_caps,
            strike,
            underline,
            baseline,
            position,
            spacing,
            kerning,
            hidden,
            rtl,
            lang,
            font_ascii,
            font_h_ansi,
            font_east_asia,
            font_cs,
            emboss,
            scale,
            border,
            shading
        );
        self.has_unmodeled |= top.has_unmodeled;
    }

    fn resolve_font<'a>(slot: Option<&'a FontRef>, theme: &'a ThemeFonts) -> Option<&'a str> {
        match slot? {
            FontRef::Name(name) => Some(name),
            FontRef::MajorLatin => theme.major_latin.as_deref(),
            FontRef::MinorLatin => theme.minor_latin.as_deref(),
            FontRef::MajorEa => theme.major_ea.as_deref(),
            FontRef::MinorEa => theme.minor_ea.as_deref(),
            FontRef::MajorBidi => theme.major_bidi.as_deref(),
            FontRef::MinorBidi => theme.minor_bidi.as_deref(),
        }
    }

    pub(super) fn latin_font<'a>(&'a self, theme: &'a ThemeFonts) -> Option<&'a str> {
        Self::resolve_font(
            self.font_ascii.as_ref().or(self.font_h_ansi.as_ref()),
            theme,
        )
    }

    pub(super) fn fonts<'a>(&'a self, theme: &'a ThemeFonts) -> [Option<&'a str>; 4] {
        [
            Self::resolve_font(self.font_ascii.as_ref(), theme),
            Self::resolve_font(self.font_h_ansi.as_ref(), theme),
            Self::resolve_font(self.font_east_asia.as_ref(), theme),
            Self::resolve_font(self.font_cs.as_ref(), theme),
        ]
    }

    pub(super) fn format(&self) -> RunFormat {
        let mut f = RunFormat::default();
        if let Some(size) = self.size {
            f.size = size;
            f.size_cs = size;
        }
        if let Some(size) = self.size_cs {
            f.size_cs = size;
        }
        macro_rules! set {
            ($($field:ident),*) => {
                $(if let Some(value) = self.$field {
                    f.$field = value;
                })*
            };
        }
        set!(
            color, highlight, bold, italic, caps, small_caps, strike, underline, baseline,
            position, spacing, kerning, hidden, rtl, emboss, scale, border, shading
        );
        if let Some(lang) = &self.lang {
            f.lang = lang.clone();
        }
        f.has_unmodeled = self.has_unmodeled;
        f
    }

    pub(super) fn read(ns: &DocxNs, rpr: ElemRef<'_>) -> Self {
        let mut r = Self::default();
        for child in rpr.elements().filter(|c| ns.in_w(*c)) {
            let val = child.attr_w(ns.w_uri, "val");
            weavon_ast::match_name! { child.local(),
                "sz" => r.size = val.and_then(half_points),
                "szCs" => r.size_cs = val.and_then(half_points),
                "color" => {
                    r.color = color_attr(ns, child, "val", "themeColor", "themeTint", "themeShade");
                },
                "highlight" => r.highlight = val.and_then(highlight_color),
                "b" => r.bold = Some(on(ns, child)),
                "i" => r.italic = Some(on(ns, child)),
                "caps" => r.caps = Some(on(ns, child)),
                "smallCaps" => r.small_caps = Some(on(ns, child)),
                "emboss" => r.emboss = Some(on(ns, child)),
                "strike" => {
                    r.strike = Some(if on(ns, child) {
                        Strike::Single
                    } else {
                        Strike::None
                    });
                },
                "dstrike" => {
                    if on(ns, child) {
                        r.strike = Some(Strike::Double);
                    }
                },
                "u" => {
                    r.underline = Some(val.and_then(underline).map(|mut line| {
                        if let Some(c) =
                            color_attr(ns, child, "color", "themeColor", "themeTint", "themeShade")
                        {
                            line.color = c;
                        }
                        line
                    }));
                },
                "vertAlign" => {
                    r.baseline = Some(match val {
                        Some("superscript") => Baseline::Super,
                        Some("subscript") => Baseline::Sub,
                        _ => Baseline::Normal,
                    });
                },
                "position" => {
                    r.position = val
                        .and_then(|v| v.trim().parse::<i16>().ok())
                        .map(SignedLength::half_points);
                },
                "spacing" => r.spacing = val.and_then(twips).map(signed_length),
                "w" => {
                    r.scale = val
                        .and_then(|v| v.trim().parse::<u16>().ok())
                        .map(|n| (n > 0 && n != 100).then_some(n));
                },
                "kern" => {
                    r.kerning = val.and_then(|v| v.trim().parse::<u16>().ok()).map(|half| {
                        (half > 0).then(|| Length::half_points(half))
                    });
                },
                "bdr" => r.border = Some(table::border(ns, child)),
                "shd" => {
                    r.shading = Some(table::shading(ns, child));
                    if table::shading_has_pattern(ns, child) {
                        r.has_unmodeled = true;
                    }
                },
                "vanish" => r.hidden = Some(on(ns, child)),
                "rtl" => r.rtl = Some(on(ns, child)),
                "lang" => {
                    let text = |name| {
                        child
                            .attr_w(ns.w_uri, name)
                            .map(str::trim)
                            .filter(|v| !v.is_empty())
                            .map(Text::from)
                    };
                    let mut lang = LangSet::default();
                    lang.latin = text("val");
                    lang.east_asia = text("eastAsia");
                    lang.bidi = text("bidi");
                    r.lang = Some(lang);
                },
                "rFonts" => {
                    let w = |name: &str| child.attr_w(ns.w_uri, name);
                    if let Some(f) = font_ref(w("asciiTheme"), w("ascii")) {
                        r.font_ascii = Some(f);
                    }
                    if let Some(f) = font_ref(w("hAnsiTheme"), w("hAnsi")) {
                        r.font_h_ansi = Some(f);
                    }
                    if let Some(f) = font_ref(w("eastAsiaTheme"), w("eastAsia")) {
                        r.font_east_asia = Some(f);
                    }
                    if let Some(f) = font_ref(w("cstheme").or_else(|| w("csTheme")), w("cs")) {
                        r.font_cs = Some(f);
                    }
                },
                "rStyle" | "bCs" | "iCs" | "noProof" | "snapToGrid" | "cs" | "rPrChange"
                | "oMath" => {},
                _ => r.has_unmodeled = true,
            }
        }
        r
    }
}

#[derive(Debug, Clone, Default)]
struct StyleDef {
    based_on: Option<String>,
    para: ParaProps,
    run: RunProps,
    /// The formats of a table style. `None` for other styles.
    table: Option<TableStyle>,
}

#[derive(Debug, Default)]
pub(super) struct StyleTable {
    pub(super) para: ParaProps,
    pub(super) run: RunProps,
    style_index: HashMap<String, usize>,
    style_defs: Vec<StyleDef>,
    default_para: Option<String>,
    resolved_index: HashMap<String, usize>,
    resolved_vals: Vec<(ParaProps, RunProps)>,
    default_table: Option<String>,
}

impl StyleTable {
    pub(super) fn read(doc: Option<&CompactDoc>) -> Self {
        let mut table = Self::default();
        let Some(doc) = doc else {
            return table;
        };
        let ns = DocxNs::from_doc(doc);
        let root = doc.root();
        if let Some(defaults) = ns.w_child(root, "docDefaults") {
            if let Some(ppr) = ns
                .w_child(defaults, "pPrDefault")
                .and_then(|d| ns.w_child(d, "pPr"))
            {
                table.para = ParaProps::read(&ns, ppr);
            }
            if let Some(rpr) = ns
                .w_child(defaults, "rPrDefault")
                .and_then(|d| ns.w_child(d, "rPr"))
            {
                table.run = RunProps::read(&ns, rpr);
            }
        }
        for style in root.elements().filter(|e| ns.is_w(*e, "style")) {
            let Some(id) = style.attr_w(ns.w_uri, "styleId") else {
                continue;
            };
            let kind = style.attr_w(ns.w_uri, "type").unwrap_or("paragraph");
            let based_on = ns
                .w_child(style, "basedOn")
                .and_then(|b| b.attr_w(ns.w_uri, "val"))
                .map(str::to_owned);
            let default = style.attr_w(ns.w_uri, "default").is_some_and(truthy);
            let default_id = weavon_ast::match_name! { kind,
                "table" => Some(&mut table.default_table),
                "paragraph" => Some(&mut table.default_para),
                "character" => None,
                _ => continue,
            };
            if let Some(slot @ None) = default_id.filter(|_| default) {
                *slot = Some(id.to_owned());
            }
            let def = StyleDef {
                based_on,
                para: ns
                    .w_child(style, "pPr")
                    .map(|ppr| ParaProps::read(&ns, ppr))
                    .unwrap_or_default(),
                run: ns
                    .w_child(style, "rPr")
                    .map(|rpr| RunProps::read(&ns, rpr))
                    .unwrap_or_default(),
                table: (kind == "table").then(|| TableStyle::read(&ns, style)),
            };
            if let Some(&idx) = table.style_index.get(id) {
                table.style_defs[idx] = def;
            } else {
                let idx = table.style_defs.len();
                table.style_defs.push(def);
                table.style_index.insert(id.to_owned(), idx);
            }
        }
        table
    }

    fn style(&self, id: &str) -> Option<&StyleDef> {
        self.style_defs.get(*self.style_index.get(id)?)
    }

    pub(super) fn para_style<'a>(&'a self, pstyle: Option<&'a str>) -> Option<&'a str> {
        pstyle
            .filter(|id| self.style(id).is_some_and(|def| def.table.is_none()))
            .or(self.default_para.as_deref())
    }

    pub(super) fn resolve(&mut self, id: &str) -> (ParaProps, RunProps) {
        if let Some(&idx) = self.resolved_index.get(id) {
            return self.resolved_vals[idx].clone();
        }
        let mut chain = Vec::new();
        let mut next = Some(id);
        while let Some(at) = next {
            if chain.len() >= MAX_BASED_ON_CHAIN || chain.contains(&at) {
                break;
            }
            let Some(def) = self.style(at).filter(|def| def.table.is_none()) else {
                break;
            };
            chain.push(at);
            next = def.based_on.as_deref();
        }
        let mut para = ParaProps::default();
        let mut run = RunProps::default();
        for at in chain.iter().rev() {
            if let Some(def) = self.style(at) {
                para.over(&def.para);
                run.over(&def.run);
            }
        }
        let out = (para, run);
        let idx = self.resolved_vals.len();
        self.resolved_vals.push(out.clone());
        self.resolved_index.insert(id.to_owned(), idx);
        out
    }

    /// The formats of the table style `id`, or of the default table style,
    /// with the styles that it is based on.
    pub(super) fn table(&self, id: Option<&str>) -> TableStyle {
        let table = |at: &str| {
            let def = self.style(at)?;
            Some((def.based_on.as_deref(), def.table.as_ref()?))
        };
        let mut chain = Vec::new();
        let mut next = id
            .filter(|id| table(id).is_some())
            .or(self.default_table.as_deref());
        while let Some((based_on, style)) = next.and_then(table) {
            if chain.len() >= MAX_BASED_ON_CHAIN {
                break;
            }
            chain.push(style);
            next = based_on;
        }
        let mut out = TableStyle::default();
        for style in chain.iter().rev() {
            out.over(style);
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HeaderKind {
    Default,
    First,
    Even,
}

pub(super) struct SectionProps {
    pub(super) section: WordSection,
    pub(super) headers: Vec<(HeaderKind, String)>,
    pub(super) footers: Vec<(HeaderKind, String)>,
}

impl SectionProps {
    pub(super) fn read(ns: &DocxNs, sect: ElemRef<'_>) -> Self {
        let mut section = WordSection::default();
        let mut size = PageSetup::default().size();
        let mut margins = PageMargins::default();
        let mut orientation = Orientation::Portrait;
        let mut headers = Vec::new();
        let mut footers = Vec::new();
        for child in sect.elements().filter(|c| ns.in_w(*c)) {
            let w = |name: &str| child.attr_w(ns.w_uri, name);
            weavon_ast::match_name! { child.local(),
                "pgSz" => {
                    if let Some(width) = w("w").and_then(positive) {
                        size.width = width;
                    }
                    if let Some(height) = w("h").and_then(positive) {
                        size.height = height;
                    }
                    if w("orient") == Some("landscape") {
                        orientation = Orientation::Landscape;
                    }
                },
                "pgMar" => {
                    let signed = |v: Option<&str>| v.and_then(twips).map(signed_length);
                    let unsigned = |v: Option<&str>| v.and_then(twips).map(length);
                    if let Some(v) = signed(w("top")) {
                        margins.top = v;
                    }
                    if let Some(v) = signed(w("bottom")) {
                        margins.bottom = v;
                    }
                    if let Some(v) = unsigned(w("left")) {
                        margins.left = v;
                    }
                    if let Some(v) = unsigned(w("right")) {
                        margins.right = v;
                    }
                    if let Some(v) = unsigned(w("header")) {
                        margins.header = v;
                    }
                    if let Some(v) = unsigned(w("footer")) {
                        margins.footer = v;
                    }
                    if let Some(v) = unsigned(w("gutter")) {
                        margins.gutter = v;
                    }
                },
                "docGrid" => {
                    if matches!(w("type"),Some("lines"|"linesAndChars"|"snapToChars")) && let Some(pitch)=w("linePitch").and_then(twips).filter(|v| *v>0){
                        let mut grid=weavon_scene::LineGrid::default();
                        grid.line_pitch=length(pitch);
                        if w("type")==Some("snapToChars"){grid.char_snap=weavon_scene::CharSnap::Cell;}
                        section.line_grid=Some(grid);
                    }
                },
                "cols" => section.columns = columns(ns, child),
                "type" => {
                    section.start = match w("val") {
                        Some("continuous") => SectionStart::Continuous,
                        Some("evenPage") => SectionStart::EvenPage,
                        Some("oddPage") => SectionStart::OddPage,
                        Some("nextColumn") => SectionStart::NextColumn,
                        _ => SectionStart::NextPage,
                    };
                },
                "titlePg" => section.title_page = on(ns, child),
                "pgNumType" => {
                    let mut numbering = PageNumbering::default();
                    numbering.start = w("start").and_then(|v| v.trim().parse().ok());
                    numbering.format = w("fmt").map(Into::into);
                    section.numbering = numbering;
                },
                "vAlign" => {
                    section.vertical_align = match w("val") {
                        Some("center") => VerticalAlign::Center,
                        Some("both") => VerticalAlign::Both,
                        Some("bottom") => VerticalAlign::Bottom,
                        _ => VerticalAlign::Top,
                    };
                },
                "headerReference" | "footerReference" => {
                    let kind = match w("type") {
                        Some("first") => HeaderKind::First,
                        Some("even") => HeaderKind::Even,
                        _ => HeaderKind::Default,
                    };
                    let rid = child
                        .attr_ns_id(ns.r_uri, "id")
                        .or_else(|| child.attr_local("id"));
                    if let Some(rid) = rid {
                        let list = if child.local() == "headerReference" {
                            &mut headers
                        } else {
                            &mut footers
                        };
                        list.push((kind, rid.to_owned()));
                    }
                },
                "sectPrChange" | "printerSettings" => {},
                _ => section.has_unmodeled = true,
            }
        }
        section.page = PageSetup::new(PageSize::new(size.width, size.height), margins, orientation);
        Self {
            section,
            headers,
            footers,
        }
    }
}

fn columns(ns: &DocxNs, cols: ElemRef<'_>) -> ColumnLayout {
    let w = |name: &str| cols.attr_w(ns.w_uri, name);
    let mut layout = ColumnLayout::default();
    layout.separator = w("sep").is_some_and(truthy);
    let gap = w("space")
        .and_then(twips)
        .map_or(Length::twips(720), length);
    let mut custom: Vec<Column> = Vec::new();
    if w("equalWidth").is_some_and(|v| !truthy(v)) {
        for c in cols.elements() {
            if ns.is_w(c, "col")
                && let Some(width) = c.attr_w(ns.w_uri, "w").and_then(positive)
            {
                let after = c
                    .attr_w(ns.w_uri, "space")
                    .and_then(twips)
                    .map_or(Length::ZERO, length);
                custom.push(Column::new(width, after));
            }
        }
    }
    layout.columns = match NonEmpty::new(custom) {
        Some(columns) => Columns::Custom { columns },
        None => {
            let count = w("num")
                .and_then(|v| v.trim().parse::<u16>().ok())
                .and_then(NonZeroU16::new)
                .unwrap_or(NonZeroU16::MIN);
            Columns::Equal { count, gap }
        }
    };
    layout
}

/// The number in a decimal attribute value (`ST_DecimalNumber`).
#[inline(never)]
pub(super) fn decimal(value: Option<&str>) -> Option<u32> {
    value?.trim().parse().ok()
}

pub(super) fn on(ns: &DocxNs, el: ElemRef<'_>) -> bool {
    el.attr_w(ns.w_uri, "val").is_none_or(truthy)
}

pub(super) fn truthy(value: &str) -> bool {
    !weavon_ast::is_name!(value.trim(), "0" | "false" | "off" | "none")
}

pub(super) fn twips(value: &str) -> Option<i64> {
    let value = value.trim();
    let split = value
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(split);
    let number: f64 = number.trim().parse().ok()?;
    let per_unit = weavon_ast::match_name! { unit,
        "" => 1.0,
        "pt" => 20.0,
        "in" => 1440.0,
        "mm" => 1440.0 / 25.4,
        "cm" => 1440.0 / 2.54,
        "pc" | "pi" => 240.0,
        _ => return None,
    };
    let twips = (number * per_unit).round();
    (twips.is_finite() && twips.abs() <= f64::from(i32::MAX)).then_some(twips as i64)
}

pub(super) fn length(twips: i64) -> Length {
    u32::try_from(twips).map_or(Length::ZERO, Length::twips)
}

pub(super) fn signed_length(twips: i64) -> SignedLength {
    i32::try_from(twips).map_or(SignedLength::ZERO, SignedLength::twips)
}

fn positive(value: &str) -> Option<PositiveLength> {
    PositiveLength::new(length(twips(value)?))
}

fn half_points(value: &str) -> Option<PositiveLength> {
    let value = value.trim();
    let half = match value.parse::<u16>() {
        Ok(n) => n,
        Err(_) => u16::try_from(twips(value)? / 10).ok()?,
    };
    PositiveLength::new(Length::half_points(half))
}

fn space(twips_value: Option<&str>, lines: Option<&str>, auto: Option<&str>) -> Option<Space> {
    if auto.is_some_and(truthy) {
        return Some(Space::Auto);
    }
    if let Some(lines) = lines.and_then(|v| v.trim().parse::<u32>().ok())
        && lines > 0
    {
        return Some(Space::Lines {
            lines: LineHundredths::new(lines),
        });
    }
    let length = length(twips(twips_value?)?);
    Some(Space::Abs { length })
}

fn line_spacing(line: &str, rule: Option<&str>) -> Option<LineSpacing> {
    let value = twips(line)?;
    match rule.unwrap_or("auto") {
        "exact" => {
            PositiveLength::new(length(value.abs())).map(|length| LineSpacing::Exact { length })
        }
        "atLeast" => Some(LineSpacing::AtLeast {
            length: length(value),
        }),
        _ => LineFraction::new(u32::try_from(value).ok()?).map(|lines| LineSpacing::Auto { lines }),
    }
}

fn indent(twips_value: Option<&str>, chars: Option<&str>) -> Option<Indent> {
    if let Some(chars) = chars.and_then(|v| v.trim().parse::<i32>().ok())
        && chars != 0
    {
        return Some(Indent::Chars {
            chars: weavon_scene::CharHundredths::new(chars),
        });
    }
    twips_value.and_then(twips).map(signed_indent)
}

fn signed_indent(twips: i64) -> Indent {
    Indent::Abs {
        length: signed_length(twips),
    }
}

fn align(value: &str) -> Align {
    weavon_ast::match_name! { value,
        "center" => Align::Center,
        "right" | "end" => Align::End,
        "both" | "justify" | "lowKashida" | "mediumKashida" | "highKashida" | "thaiDistribute" => {
            Align::Both
        },
        "distribute" => Align::Distribute,
        _ => Align::Start,
    }
}

fn tab_stop(ns: &DocxNs, tab: ElemRef<'_>) -> Option<TabStop> {
    let w = |name: &str| tab.attr_w(ns.w_uri, name);
    let align = weavon_ast::match_name! { w("val")?,
        "center" => TabAlign::Center,
        "right" | "end" => TabAlign::End,
        "decimal" => TabAlign::Decimal,
        "bar" => TabAlign::Bar,
        "clear" => TabAlign::Clear,
        _ => TabAlign::Start,
    };
    let mut stop = TabStop::new(signed_length(twips(w("pos")?)?), align);
    stop.leader = tab_leader(w("leader"));
    Some(stop)
}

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

fn highlight_color(value: &str) -> Option<Option<Color>> {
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

/// The font of a theme attribute, else of a name attribute of `w:rFonts`.
/// A theme attribute takes the place of the name (ECMA-376 17.3.2.26).
fn font_ref(theme: Option<&str>, name: Option<&str>) -> Option<FontRef> {
    match theme {
        Some("majorEastAsia") => Some(FontRef::MajorEa),
        Some("minorEastAsia") => Some(FontRef::MinorEa),
        Some("majorBidi") => Some(FontRef::MajorBidi),
        Some("minorBidi") => Some(FontRef::MinorBidi),
        Some(theme) if theme.starts_with("major") => Some(FontRef::MajorLatin),
        Some(_) => Some(FontRef::MinorLatin),
        None => {
            let name = name?.trim();
            (!name.is_empty()).then(|| FontRef::Name(name.to_owned()))
        }
    }
}

fn underline(value: &str) -> Option<Underline> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn twips_reads_numbers_and_units() {
        assert_eq!(twips("1440"), Some(1440));
        assert_eq!(twips("-360"), Some(-360));
        assert_eq!(twips("1in"), Some(1440));
        assert_eq!(twips("2.54cm"), Some(1440));
        assert_eq!(twips("12pt"), Some(240));
        assert_eq!(twips("x"), None);
        assert_eq!(twips("1furlong"), None);
    }
}
