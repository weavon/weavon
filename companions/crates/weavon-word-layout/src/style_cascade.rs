use super::*;
use crate::xml::{El, Parts};
use alloc::{collections::BTreeMap, rc::Rc};
use weavon_flow::KinsokuMode;
use weavon_office_layout_rules::{
    numbers::NumberFormat,
    tabs_lists::{LEVELS, LabelAlignment, Level, List, ListState, TabKind, TabStop, add_tab_stops},
};
use weavon_office_metrics::{EastAsiaHint, LineSpacing, RunFonts, RunFormat, SlotFormat};
use weavon_office_pagination::{KeepRules, ListId, ParagraphSpacing, Space, StyleId};

/// The run properties that change paint and not the choice of a font.
const PAINT: [&str; 19] = [
    "color",
    "u",
    "highlight",
    "shd",
    "bdr",
    "em",
    "effect",
    "vertAlign",
    "position",
    "strike",
    "dstrike",
    "caps",
    "smallCaps",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "textOutline",
    "textFill",
];
const UNDERLINE: usize = 1;

#[derive(Clone, Copy, Default)]
struct Languages<'a> {
    latin: Option<&'a str>,
    east_asia: Option<&'a str>,
    complex: Option<&'a str>,
}
#[derive(Clone, Copy)]
pub(crate) struct Face<'a> {
    format: RunFormat<'a>,
    languages: Languages<'a>,
    pub rtl: bool,
    pub hidden: bool,
    /// The length that `w:spacing` adds to each character.
    pub spacing: i64,
    /// The width of the characters in percent (`w:w`).
    pub scale: i64,
    paint: [&'a str; PAINT.len()],
}
impl Default for Face<'_> {
    fn default() -> Self {
        let slot = SlotFormat {
            bold: false,
            italic: false,
            size: 11.,
        };
        Self {
            format: RunFormat {
                fonts: RunFonts::default(),
                text: slot,
                complex: slot,
                hint: EastAsiaHint::Off,
                is_complex: false,
            },
            languages: Languages::default(),
            rtl: false,
            hidden: false,
            spacing: 0,
            scale: 100,
            paint: [""; PAINT.len()],
        }
    }
}
impl<'a> Face<'a> {
    /// The font of a character. Text from right to left uses the complex script font.
    pub fn style(&self, c: char, complex: bool) -> TextStyle<'a> {
        let mut format = self.format;
        format.is_complex |= complex || self.rtl;
        let chinese = self
            .languages
            .east_asia
            .is_some_and(|l| l.starts_with("zh"));
        if format.hint == EastAsiaHint::On && chinese {
            format.hint = EastAsiaHint::Chinese;
        }
        format.style(c)
    }
    pub fn language(&self, east_asian: bool, complex: bool) -> Option<&'a str> {
        if complex || self.rtl {
            self.languages.complex
        } else if east_asian {
            self.languages.east_asia
        } else {
            self.languages.latin
        }
    }
    /// This face with one font for every script (`w:sym`).
    pub fn with_font(mut self, name: &'a str) -> Self {
        self.format.fonts = RunFonts {
            ascii: name,
            high_ansi: name,
            east_asia: name,
            complex: name,
        };
        self
    }
    pub fn size(&self) -> f64 {
        self.format.text.size
    }
    /// Hashes the paint, with or without the underline.
    pub fn paint(&self, hash: &mut Sha256, underline: bool, f: &mut Fuel) -> Result<()> {
        for (i, value) in self.paint.iter().enumerate() {
            if !value.is_empty() && (underline || i != UNDERLINE) {
                f.step(value.len())?;
                hash.update(&[i as u8]);
                hash.update(value.as_bytes());
            }
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Alignment {
    #[default]
    Start,
    End,
    Center,
    Both,
    /// Every line fills the measure, also the last one.
    Distribute,
}
#[derive(Clone)]
pub(crate) struct Para<'a> {
    pub explicit_mark: bool,
    pub spacing: ParagraphSpacing,
    pub keep: KeepRules,
    pub line: LineSpacing,
    pub left: i64,
    pub right: i64,
    pub first: i64,
    pub rtl: bool,
    pub align: Alignment,
    pub kinsoku: KinsokuMode,
    pub hang: bool,
    pub compress: bool,
    pub de: bool,
    pub dn: bool,
    pub tabs: Rc<Vec<TabStop>>,
    pub level: usize,
    pub style: &'a str,
    pub outline: Option<usize>,
}
impl Default for Para<'_> {
    fn default() -> Self {
        Self {
            explicit_mark: false,
            spacing: ParagraphSpacing::default(),
            keep: KeepRules::default(),
            line: LineSpacing::Single,
            left: 0,
            right: 0,
            first: 0,
            rtl: false,
            align: Alignment::Start,
            kinsoku: KinsokuMode::Strict,
            hang: true,
            compress: false,
            de: true,
            dn: true,
            tabs: Rc::default(),
            level: 0,
            style: "",
            outline: None,
        }
    }
}
impl Para<'_> {
    fn apply(&mut self, props: El<'_>, f: &mut Fuel) -> Result<()> {
        for e in props.children().filter(|e| e.is_word()) {
            f.step(1)?;
            match e.name() {
                "spacing" => {
                    for (to, key, auto) in [
                        (&mut self.spacing.before, "before", "beforeAutospacing"),
                        (&mut self.spacing.after, "after", "afterAutospacing"),
                    ] {
                        if e.flag(auto, false) {
                            *to = Space::Auto;
                        } else if let Some(v) = e.twips(key) {
                            *to = Space::Points(v as f64 / 20.);
                        }
                    }
                    if let Some(v) = e.twips("line") {
                        let v = v.unsigned_abs() as f64;
                        self.line = match e.attr("lineRule") {
                            Some("exact") => LineSpacing::Exact(v / 20.),
                            Some("atLeast") => LineSpacing::AtLeast(v / 20.),
                            _ => LineSpacing::Multiple(v / 240.),
                        };
                    }
                }
                "ind" => {
                    let side = |a, b| e.twips(a).or(e.twips(b)).map(tw);
                    self.left = side("start", "left").unwrap_or(self.left);
                    self.right = side("end", "right").unwrap_or(self.right);
                    let first = e.twips("hanging").map(|v| -v).or(e.twips("firstLine"));
                    self.first = first.map_or(self.first, tw);
                }
                "jc" => {
                    self.align = match e.val() {
                        Some("end" | "right") => Alignment::End,
                        Some("center") => Alignment::Center,
                        Some("both" | "lowKashida" | "mediumKashida" | "highKashida") => {
                            Alignment::Both
                        }
                        Some("distribute" | "thaiDistribute") => Alignment::Distribute,
                        _ => Alignment::Start,
                    }
                }
                "tabs" => {
                    let mut own = BoundedVec::new();
                    for tab in e.children() {
                        f.step(1)?;
                        let kind = match tab.val() {
                            Some("clear") => TabKind::Clear,
                            Some("center") => TabKind::Center,
                            Some("right" | "end") => TabKind::Right,
                            Some("decimal") => TabKind::Decimal,
                            Some("bar") => TabKind::Bar,
                            _ => TabKind::Left,
                        };
                        if let Some(position) = tab.twips("pos") {
                            let position = weavon_office_layout_rules::units::Twips(position);
                            own.push(TabStop { position, kind }, f)?;
                        }
                    }
                    let count = self.tabs.len() + own.len();
                    let moves = own.len().checked_mul(count / 16 + 1);
                    f.step(moves.ok_or(BudgetError::Overflow)?)?;
                    reserve(f, count, 2 * core::mem::size_of::<TabStop>())?;
                    add_tab_stops(Rc::make_mut(&mut self.tabs), &own);
                }
                "outlineLvl" => {
                    let level = e.num("val", 9).clamp(0, 9) as usize;
                    self.outline = (level < LEVELS).then_some(level + 1);
                }
                "bidi" => self.rtl = e.on(),
                "keepNext" => self.keep.next = e.on(),
                "keepLines" => self.keep.lines = e.on(),
                "widowControl" => self.keep.widow_control = e.on(),
                "pageBreakBefore" => self.keep.break_before = e.on(),
                "contextualSpacing" => self.spacing.contextual = e.on(),
                "kinsoku" => {
                    self.kinsoku = if e.on() {
                        KinsokuMode::Strict
                    } else {
                        KinsokuMode::Loose
                    }
                }
                "overflowPunct" => self.hang = e.on(),
                "topLinePunct" => self.compress = e.on(),
                "autoSpaceDE" => self.de = e.on(),
                "autoSpaceDN" => self.dn = e.on(),
                _ => {}
            }
        }
        Ok(())
    }
}
struct Numbering<'a> {
    list: List,
    levels: [El<'a>; LEVELS],
    /// The bytes that one label reads.
    cost: usize,
}
pub(crate) struct Label<'a> {
    pub text: String,
    pub face: Face<'a>,
    pub suffix: &'static str,
    pub align: LabelAlignment,
}
struct Resolved<'a> {
    para: Para<'a>,
    face: Face<'a>,
    cost: usize,
}
pub(crate) struct Styles<'a> {
    defaults: El<'a>,
    normal: &'a str,
    pub table: &'a str,
    styles: BTreeMap<&'a str, (u32, El<'a>)>,
    theme: El<'a>,
    fonts: BTreeMap<&'a str, &'a str>,
    abstract_lists: BTreeMap<i64, El<'a>>,
    lists: BTreeMap<i64, El<'a>>,
    numbering: BTreeMap<i64, Numbering<'a>>,
    resolved: BTreeMap<(&'a str, &'a str, bool), Resolved<'a>>,
    state: ListState,
    pub default_tab: i64,
}
impl<'a> Styles<'a> {
    pub fn new(parts: &'a Parts<'a>, f: &mut Fuel) -> Result<Self> {
        let sheet = parts.shared("styles");
        let tab = parts.shared("settings").child("defaultTabStop");
        let mut s = Self {
            defaults: sheet.child("docDefaults"),
            normal: "",
            table: "",
            styles: BTreeMap::new(),
            theme: parts.shared("theme").find("fontScheme"),
            fonts: BTreeMap::new(),
            abstract_lists: BTreeMap::new(),
            lists: BTreeMap::new(),
            numbering: BTreeMap::new(),
            resolved: BTreeMap::new(),
            state: ListState::default(),
            default_tab: tab.twips("val").unwrap_or(720).max(0),
        };
        for (i, e) in sheet.children().enumerate() {
            f.step(1)?;
            if let Some(id) = e.attr("styleId") {
                if e.flag("default", false) {
                    match e.attr("type") {
                        Some("paragraph") => s.normal = id,
                        Some("table") => s.table = id,
                        _ => {}
                    }
                }
                f.reserve(640)?;
                s.styles.insert(id, (i as u32 + 1, e));
            }
        }
        for e in parts.shared("numbering").children() {
            f.step(1)?;
            f.reserve(512)?;
            match e.name() {
                "abstractNum" => {
                    s.abstract_lists.insert(e.num("abstractNumId", -1), e);
                }
                "num" => {
                    s.lists.insert(e.num("numId", -1), e);
                }
                _ => {}
            }
        }
        for e in parts.shared("fontTable").children() {
            f.step(1)?;
            if let Some(name) = e.attr("name") {
                f.reserve(512)?;
                s.fonts.insert(name, name);
                if let Some(alt) = e.child("altName").val() {
                    s.fonts.entry(alt).or_insert(name);
                }
            }
        }
        Ok(s)
    }
    /// The style and the styles that it is based on, from the most general one.
    pub fn chain(&self, mut id: &'a str, f: &mut Fuel) -> Result<Vec<(&'a str, El<'a>)>> {
        let mut chain = BoundedVec::new();
        while let Some(&(_, style)) = self.styles.get(id) {
            f.step(chain.len() + 1)?;
            if chain.iter().any(|&(seen, _)| seen == id) {
                break;
            }
            chain.push((id, style), f)?;
            let Some(base) = style.child("basedOn").val() else {
                break;
            };
            id = base;
        }
        chain.reverse();
        Ok(chain.into_vec())
    }
    fn theme_font(&self, e: El<'a>, theme: &str, key: &str) -> Option<&'a str> {
        let value = e.attr(theme)?;
        let group = self.theme.child(if value.starts_with("major") {
            "majorFont"
        } else {
            "minorFont"
        });
        let script = match key {
            "eastAsia" => "ea",
            "cs" => "cs",
            _ => "latin",
        };
        let name = group.child(script).attr("typeface");
        name.filter(|s| !s.is_empty())
    }
    fn run_props(&self, face: &mut Face<'a>, props: El<'a>, f: &mut Fuel) -> Result<()> {
        let format = &mut face.format;
        for e in props.children() {
            f.step(1)?;
            if let Some(slot) = PAINT.iter().position(|name| *name == e.name()) {
                let shown = !e.is_word()
                    || match e.name() {
                        "color" => e.val() != Some("auto") || e.attr("themeColor").is_some(),
                        "u" | "highlight" | "effect" | "em" => e.val() != Some("none"),
                        "vertAlign" => e.val() != Some("baseline"),
                        _ => e.on(),
                    };
                face.paint[slot] = if shown { e.raw() } else { "" };
                continue;
            }
            if !e.is_word() {
                continue;
            }
            match e.name() {
                "rFonts" => {
                    let names = &mut format.fonts;
                    for (slot, key, theme) in [
                        (&mut names.ascii, "ascii", "asciiTheme"),
                        (&mut names.high_ansi, "hAnsi", "hAnsiTheme"),
                        (&mut names.east_asia, "eastAsia", "eastAsiaTheme"),
                        (&mut names.complex, "cs", "cstheme"),
                    ] {
                        let name = self.theme_font(e, theme, key).or_else(|| e.attr(key));
                        if let Some(name) = name {
                            *slot = self.fonts.get(name).copied().unwrap_or(name);
                        }
                    }
                    if let Some(hint) = e.attr("hint") {
                        format.hint = if hint == "eastAsia" {
                            EastAsiaHint::On
                        } else {
                            EastAsiaHint::Off
                        };
                    }
                }
                "sz" | "szCs" => {
                    if let Some(size) = e.half_points("val") {
                        let size = size.clamp(1, 3276) as f64 / 2.;
                        if e.name() == "sz" {
                            format.text.size = size;
                        } else {
                            format.complex.size = size;
                        }
                    }
                }
                "b" => format.text.bold = e.on(),
                "bCs" => format.complex.bold = e.on(),
                "i" => format.text.italic = e.on(),
                "iCs" => format.complex.italic = e.on(),
                "rtl" => face.rtl = e.on(),
                "cs" => format.is_complex = e.on(),
                "vanish" => face.hidden = e.on(),
                "spacing" => face.spacing = e.twips("val").map_or(face.spacing, tw),
                "w" => {
                    let percent = e.val().unwrap_or("100").trim_end_matches('%');
                    face.scale = percent.parse::<i64>().unwrap_or(100).clamp(1, 600);
                }
                "lang" => {
                    let languages = &mut face.languages;
                    languages.latin = e.val().or(languages.latin);
                    languages.east_asia = e.attr("eastAsia").or(languages.east_asia);
                    languages.complex = e.attr("bidi").or(languages.complex);
                }
                _ => {}
            }
        }
        Ok(())
    }
    pub fn run(&self, mut face: Face<'a>, props: El<'a>, f: &mut Fuel) -> Result<Face<'a>> {
        if let Some(style) = props.child("rStyle").val() {
            for (_, e) in self.chain(style, f)? {
                self.run_props(&mut face, e.child("rPr"), f)?;
            }
        }
        self.run_props(&mut face, props, f)?;
        Ok(face)
    }
    /// Resolves the document defaults, the table style and the paragraph style, in this order.
    fn resolve(
        &mut self,
        id: &'a str,
        table: &'a str,
        numbered: bool,
        f: &mut Fuel,
    ) -> Result<Resolved<'a>> {
        let before = f.steps_left();
        let mut para = Para::default();
        let mut face = Face::default();
        para.apply(self.defaults.child("pPrDefault").child("pPr"), f)?;
        self.run_props(&mut face, self.defaults.child("rPrDefault").child("rPr"), f)?;
        for (_, style) in self.chain(table, f)? {
            para.apply(style.child("pPr"), f)?;
            self.run_props(&mut face, style.child("rPr"), f)?;
        }
        for (name, style) in self.chain(id, f)? {
            let props = style.child("pPr");
            let num = props.child("numPr");
            if numbered && num.present() {
                if let Some(id) = num.child("numId").val() {
                    let id = id.parse().unwrap_or(0);
                    para.spacing.list = (id > 0).then_some(ListId(id));
                }
                para.level = self.style_level(&para, num, name, f)?;
                para.apply(self.level_props(&para, f)?.child("pPr"), f)?;
            }
            para.apply(props, f)?;
            self.run_props(&mut face, style.child("rPr"), f)?;
        }
        if let Some(&(number, style)) = self.styles.get(id) {
            para.spacing.style = StyleId(number);
            para.style = style.child("name").val().unwrap_or(id);
        }
        Ok(Resolved {
            para,
            face,
            cost: before - f.steps_left(),
        })
    }
    /// The list level of a paragraph style: its own `w:ilvl`, or the level that names the style.
    fn style_level(
        &mut self,
        para: &Para<'a>,
        num: El<'a>,
        style: &str,
        f: &mut Fuel,
    ) -> Result<usize> {
        if let Some(level) = num.child("ilvl").val() {
            return Ok(level.parse().unwrap_or(0).min(LEVELS - 1));
        }
        let Some(id) = para.spacing.list else {
            return Ok(para.level);
        };
        let levels = self.numbering(id, f)?.map(|n| n.levels);
        Ok(levels
            .into_iter()
            .flatten()
            .position(|level| level.child("pStyle").val() == Some(style))
            .unwrap_or(para.level))
    }
    fn level_props(&mut self, para: &Para<'a>, f: &mut Fuel) -> Result<El<'a>> {
        let Some(id) = para.spacing.list else {
            return Ok(El::default());
        };
        let level = para.level;
        let numbering = self.numbering(id, f)?;
        Ok(numbering.map_or(El::default(), |n| n.levels[level]))
    }
    /// The settings of a paragraph, the face of its runs and the face of its mark.
    pub fn paragraph(
        &mut self,
        props: El<'a>,
        table: &'a str,
        f: &mut Fuel,
    ) -> Result<(Para<'a>, Face<'a>, Face<'a>)> {
        let id = props.child("pStyle").val().unwrap_or(self.normal);
        let num = props.child("numPr");
        let numbered = !num.child("numId").present();
        let key = (id, table, numbered);
        if !self.resolved.contains_key(&key) {
            let resolved = self.resolve(id, table, numbered, f)?;
            f.reserve(2 * core::mem::size_of::<Resolved<'_>>())?;
            self.resolved.insert(key, resolved);
        }
        let base = &self.resolved[&key];
        f.step(base.cost)?;
        let (mut para, face) = (base.para.clone(), base.face);
        if num.present() {
            if !numbered {
                let id = num.child("numId").num("val", 0).max(0) as u32;
                para.spacing.list = (id > 0).then_some(ListId(id));
            }
            if num.child("ilvl").present() {
                para.level = num.child("ilvl").num("val", 0).clamp(0, 8) as usize;
            }
            para.apply(self.level_props(&para, f)?.child("pPr"), f)?;
        }
        para.apply(props, f)?;
        let mark = props.child("rPr");
        let mark_face = self.run(face, mark, f)?;
        para.explicit_mark = mark.child("sz").present() || mark.child("szCs").present();
        Ok((para, face, mark_face))
    }
    /// The `w:tblPr` elements of a table style, from the most general one.
    pub fn table_props(&self, id: &'a str, f: &mut Fuel) -> Result<BoundedVec<El<'a>>> {
        let mut out = BoundedVec::new();
        for (_, style) in self.chain(id, f)? {
            out.push(style.child("tblPr"), f)?;
        }
        Ok(out)
    }
    fn abstract_list(&self, num: El<'a>) -> El<'a> {
        let find = |num: El<'a>| {
            let id = num.child("abstractNumId").num("val", -1);
            self.abstract_lists.get(&id).copied().unwrap_or_default()
        };
        let own = find(num);
        let linked = own
            .child("numStyleLink")
            .val()
            .and_then(|style| self.styles.get(style))
            .map(|(_, style)| style.child("pPr").child("numPr").child("numId"))
            .and_then(|id| self.lists.get(&id.num("val", -1)));
        linked.map_or(own, |num| find(*num))
    }
    fn numbering(&mut self, id: ListId, f: &mut Fuel) -> Result<Option<&Numbering<'a>>> {
        let id = i64::from(id.0);
        if !self.numbering.contains_key(&id) {
            let num = self.lists.get(&id).copied().unwrap_or_default();
            let shared = self.abstract_list(num);
            if !shared.present() {
                return Ok(None);
            }
            f.step(shared.raw().len())?;
            f.step(num.raw().len())?;
            f.reserve(8192)?;
            let mut levels = [El::default(); LEVELS];
            let mut starts = [None; LEVELS];
            let slot = |e: El<'_>| usize::try_from(e.num("ilvl", -1)).ok();
            for level in shared.children().filter(|e| e.name() == "lvl") {
                if let Some(to) = slot(level).and_then(|at| levels.get_mut(at)) {
                    *to = level;
                }
            }
            for change in num.children().filter(|e| e.name() == "lvlOverride") {
                let Some(at) = slot(change).filter(|at| *at < LEVELS) else {
                    continue;
                };
                if change.child("lvl").present() {
                    levels[at] = change.child("lvl");
                }
                let start = change.child("startOverride");
                starts[at] = start
                    .present()
                    .then(|| start.num("val", 1).clamp(0, 100_000));
            }
            let mut texts = Vec::new();
            let mut cost = LEVELS;
            for level in &levels {
                let text = level.child("lvlText").val().unwrap_or("");
                reserve(f, text.len(), 2)?;
                cost += text.len();
                let format = level.child("numFmt").val();
                let restart = level.child("lvlRestart");
                texts.push(Level {
                    start: level.child("start").num("val", 0).clamp(0, 100_000),
                    format: format.and_then(NumberFormat::from_name).unwrap_or_default(),
                    text: text.into(),
                    restart: restart
                        .present()
                        .then(|| restart.num("val", 0).clamp(0, 9) as usize),
                    legal: level.child("isLgl").on(),
                });
            }
            let list = List {
                id,
                shared: num.child("abstractNumId").num("val", -1),
                levels: texts,
                start_overrides: starts,
            };
            self.numbering.insert(id, Numbering { list, levels, cost });
        }
        Ok(self.numbering.get(&id))
    }
    /// Counts a list paragraph and returns its label.
    pub fn label(
        &mut self,
        para: &Para<'a>,
        mark: Face<'a>,
        f: &mut Fuel,
    ) -> Result<Option<Label<'a>>> {
        let Some(id) = para.spacing.list else {
            return Ok(None);
        };
        if self.numbering(id, f)?.is_none() {
            return Ok(None);
        }
        let lists = self.lists.len();
        let numbering = &self.numbering[&i64::from(id.0)];
        let level = numbering.levels[para.level];
        let longest = numbering.cost.checked_mul(64);
        f.step(numbering.cost + lists)?;
        f.reserve(longest.ok_or(BudgetError::Overflow)?)?;
        let text = self.state.next_label(&numbering.list, para.level);
        let mut face = mark;
        self.run_props(&mut face, level.child("rPr"), f)?;
        Ok(text.filter(|_| level.present()).map(|text| Label {
            text,
            face,
            suffix: match level.child("suff").val() {
                Some("space") => " ",
                Some("nothing") => "",
                _ => "\t",
            },
            align: match level.child("lvlJc").val() {
                Some("center") => LabelAlignment::Center,
                Some("right" | "end") => LabelAlignment::Right,
                _ => LabelAlignment::Left,
            },
        }))
    }
}
