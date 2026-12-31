//! Reads the styles, the lists and the settings of a reference document.

use std::collections::BTreeMap;

use super::format::{self, ThemeFonts, length, number, toggle};
use crate::model::{
    Defaults, DocSettings, LayoutRules, LevelDef, List, ListDef, ListIx, ListRef, NumberFormat,
    PartLook, Style, StyleId, StyleKind, StyleSheet, Suffix, TablePart, TableStyle,
};
use crate::units::{ListLevel, Twips};
use crate::xml_read::Node;

/// The largest number of styles that Word keeps in a file.
const MAX_STYLES: usize = 4_079;

/// The lists of a reference document.
#[derive(Debug, Default)]
pub(super) struct Lists {
    pub(super) defs: Vec<ListDef>,
    pub(super) lists: Vec<List>,
    /// The list of each `w:numId`.
    by_number: BTreeMap<u32, ListIx>,
    /// The definition and the level that name a style as theirs.
    by_style: BTreeMap<String, (u32, ListLevel)>,
}

impl Lists {
    pub(super) fn read(numbering: &Node<'_>, theme: &ThemeFonts) -> Self {
        let mut out = Self::default();
        let named = |name| {
            numbering
                .children
                .iter()
                .filter(move |node| node.element.local == name)
        };
        let mut defs = BTreeMap::new();
        let mut shared = BTreeMap::new();
        for node in named("abstractNum") {
            let def = index(out.defs.len());
            if let Some(name) = node.value("styleLink") {
                shared.insert(name, def);
            }
            if let Some(id) = number::<u32>(node.w("abstractNumId")) {
                defs.insert(id, def);
            }
            let levels = node
                .children
                .iter()
                .filter(|child| child.element.local == "lvl");
            let mut levels: Vec<_> = levels
                .filter_map(|level| Some((number::<u8>(level.w("ilvl"))?, level)))
                .collect();
            levels.sort_by_key(|(at, _)| *at);
            let mut read = Vec::with_capacity(levels.len());
            for (at, (_, level)) in ListLevel::all().zip(levels) {
                if let Some(style) = level.value("pStyle") {
                    out.by_style.entry(style.to_owned()).or_insert((def, at));
                }
                read.push(read_level(at, level, theme));
            }
            out.defs.push(ListDef { levels: read });
        }
        for node in named("abstractNum") {
            // This definition is only a name for the one of a list style.
            if let Some(id) = number::<u32>(node.w("abstractNumId"))
                && let Some(def) = node.value("numStyleLink").and_then(|name| shared.get(name))
            {
                defs.insert(id, *def);
            }
        }
        for node in named("num") {
            if let Some(id) = number::<u32>(node.w("numId"))
                && let Some(def) = number::<u32>(node.value("abstractNumId"))
                && let Some(def) = defs.get(&def)
            {
                let overrides = node.children.iter().filter_map(|child| {
                    let level = ListLevel::new(number(child.w("ilvl"))?);
                    Some((level, number(child.value("startOverride"))?))
                });
                out.by_number.insert(id, ListIx(index(out.lists.len())));
                out.lists.push(List {
                    def: *def,
                    starts: overrides.collect(),
                });
            }
        }
        out
    }

    /// The list and the level of a `w:numPr` element of a paragraph.
    pub(super) fn get(&self, properties: &Node<'_>) -> Option<ListRef> {
        Some(ListRef {
            list: *self.by_number.get(&number(properties.value("numId"))?)?,
            level: ListLevel::new(number(properties.value("ilvl")).unwrap_or(0)),
        })
    }

    /// The list and the level of the `w:numPr` element of a style. A style can
    /// leave out the list, the level or both, because the definition names it.
    fn of_style(&self, style: &str, properties: &Node<'_>) -> Option<ListRef> {
        let link = self.by_style.get(style);
        if properties.child("numId").is_none() {
            let (def, level) = *link?;
            let list = self.lists.iter().position(|list| list.def == def)?;
            return Some(ListRef {
                list: ListIx(index(list)),
                level,
            });
        }
        let mut item = self.get(properties)?;
        if let Some((def, level)) = link
            && self.lists.get(item.list.0 as usize)?.def == *def
        {
            item.level = *level;
        }
        Some(item)
    }

    /// The number of the definition of a list.
    pub(super) fn def(&self, list: ListIx) -> Option<u32> {
        Some(self.lists.get(list.0 as usize)?.def)
    }
}

fn index(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

fn read_level(at: ListLevel, node: &Node<'_>, theme: &ThemeFonts) -> LevelDef {
    let format = node.value("numFmt").and_then(NumberFormat::from_name);
    let text = node.value("lvlText").unwrap_or_default();
    let mut level = LevelDef::new(at, format.unwrap_or(NumberFormat::Decimal), text);
    level.start = number(node.value("start")).unwrap_or(1);
    level.suffix = node
        .value("suff")
        .and_then(Suffix::from_name)
        .unwrap_or(Suffix::Tab);
    level.legal = toggle(node, "isLgl") == Some(true);
    level.restart_after = number::<u8>(node.value("lvlRestart"))
        .and_then(|after| after.checked_sub(1))
        .map(ListLevel::new);
    level.para = node.child("pPr").map(format::paragraph).unwrap_or_default();
    level.run = node
        .child("rPr")
        .map(|run| format::run(run, theme).0)
        .unwrap_or_default();
    level
}

/// Reads `word/styles.xml`. The second value is `false` when a font of the theme
/// has no name.
pub(super) fn styles(root: &Node<'_>, theme: &ThemeFonts, lists: &Lists) -> (StyleSheet, bool) {
    let mut is_complete = true;
    let mut run = |node: &Node<'_>| {
        let (props, known) = node
            .child("rPr")
            .map_or_else(|| (Default::default(), true), |run| format::run(run, theme));
        is_complete &= known;
        props
    };
    let para = |node: &Node<'_>| node.child("pPr").map(format::paragraph).unwrap_or_default();
    let mut sheet = StyleSheet::default();
    if let Some(defaults) = root.child("docDefaults") {
        sheet.defaults = Defaults {
            para: defaults.child("pPrDefault").map(para).unwrap_or_default(),
            run: defaults
                .child("rPrDefault")
                .map(&mut run)
                .unwrap_or_default(),
        };
    }
    for node in &root.children {
        if node.element.local != "style" || sheet.styles.len() >= MAX_STYLES {
            continue;
        }
        let Some(id) = node.w("styleId") else {
            continue;
        };
        let kind = match node.w("type") {
            None | Some("paragraph") => StyleKind::Paragraph {
                list: node
                    .child("pPr")
                    .and_then(|para| para.child("numPr"))
                    .and_then(|item| lists.of_style(id, item)),
            },
            Some("character") => StyleKind::Character,
            Some("table") => StyleKind::Table(Box::new(table_style(node, theme))),
            Some(_) => continue,
        };
        let mut style = Style::new(id, node.value("name").unwrap_or(id), kind);
        if sheet.get(&style.id).is_some() {
            continue;
        }
        style.based_on = node.value("basedOn").map(StyleId::new);
        style.next = node.value("next").map(StyleId::new);
        style.default = format::flag(&node.element, "default") == Some(true);
        style.quick = toggle(node, "qFormat") == Some(true);
        style.custom = format::flag(&node.element, "customStyle") == Some(true);
        style.para = para(node);
        style.run = run(node);
        sheet.styles.push(style);
    }
    (sheet, is_complete)
}

fn table_style(node: &Node<'_>, theme: &ThemeFonts) -> TableStyle {
    let mut style = TableStyle {
        table: node.child("tblPr").map(format::table).unwrap_or_default(),
        cell: node.child("tcPr").map(format::cell).unwrap_or_default(),
        parts: BTreeMap::new(),
    };
    for part in &node.children {
        if part.element.local != "tblStylePr" {
            continue;
        }
        let name = match part.w("type") {
            Some("firstRow") => TablePart::FirstRow,
            Some("lastRow") => TablePart::LastRow,
            Some("firstCol") => TablePart::FirstColumn,
            Some("lastCol") => TablePart::LastColumn,
            Some("band1Horz") => TablePart::OddRows,
            Some("band2Horz") => TablePart::EvenRows,
            _ => continue,
        };
        let look = PartLook {
            para: part.child("pPr").map(format::paragraph).unwrap_or_default(),
            run: part
                .child("rPr")
                .map(|run| format::run(run, theme).0)
                .unwrap_or_default(),
            cell: part.child("tcPr").map(format::cell).unwrap_or_default(),
        };
        style.parts.insert(name, look);
    }
    style
}

/// The settings of a file with no `word/settings.xml`.
pub(super) fn settings_of_no_part() -> (DocSettings, bool) {
    let settings = DocSettings {
        layout_rules: LayoutRules::Word2007,
        ..DocSettings::default()
    };
    (settings, false)
}

/// Reads `word/settings.xml`. The second value tells if the gutter is at the top.
pub(super) fn settings(root: &Node<'_>) -> (DocSettings, bool) {
    let on = |name| toggle(root, name) == Some(true);
    let mode = root.child("compat").and_then(|compat| {
        let mut settings = compat.children.iter();
        let mode = settings.find(|setting| setting.w("name") == Some("compatibilityMode"))?;
        number::<u32>(mode.w("val"))
    });
    let settings = DocSettings {
        layout_rules: match mode {
            // A file that does not say it has the rules of Word 2007.
            None | Some(..=13) => LayoutRules::Word2007,
            Some(14) => LayoutRules::Word2010,
            Some(_) => LayoutRules::Word2013,
        },
        mirror_margins: on("mirrorMargins"),
        even_and_odd_headers: on("evenAndOddHeaders"),
        default_tab: length(root.value("defaultTabStop"))
            .filter(|tab| *tab > Twips::MIN)
            .unwrap_or(Twips::new(720)),
        hyphenate: on("autoHyphenation"),
    };
    (settings, on("gutterAtTop"))
}
