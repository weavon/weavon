//! Scans the body of a reference document for the formats that its text has.
//!
//! The scan keeps formats and character counts. It keeps no text.

use super::format::{self, ThemeFonts};
use super::sheet::Lists;
use super::story::{SectionUse, section};
use crate::model::{
    CellProps, ListRef, ParaProps, RunProps, StyleId, StyleKind, StyleSheet, TableProps,
};
use crate::xml_read::{Event, Node, Ns, Reader, XmlError};

#[derive(Debug, Default)]
pub(super) struct Usage {
    /// The sections, in order. There is always one.
    pub(super) sections: Vec<SectionUse>,
    /// The paragraphs that are not in a table.
    pub(super) paragraphs: Vec<ParagraphUse>,
    pub(super) tables: Vec<TableUse>,
}

/// The format of a paragraph.
#[derive(Debug, Clone)]
pub(super) struct ParagraphUse {
    /// The paragraph style. Text with no style has the default one.
    pub(super) style: StyleId,
    pub(super) props: ParaProps,
    /// The list that the paragraph itself names.
    pub(super) list: Option<ListRef>,
    /// The format of each run over the paragraph style, with its number of
    /// characters.
    pub(super) runs: Vec<(RunProps, u64)>,
    /// The number of characters.
    pub(super) weight: u64,
    /// The text ends like a sentence or like a part of one.
    pub(super) is_sentence: bool,
}

#[derive(Debug, Default)]
pub(super) struct TableUse {
    pub(super) style: Option<StyleId>,
    pub(super) props: TableProps,
    /// The first row repeats on each page.
    pub(super) has_header: bool,
    pub(super) rows: Vec<Vec<CellUse>>,
}

#[derive(Debug, Default)]
pub(super) struct CellUse {
    pub(super) props: CellProps,
    pub(super) paragraphs: Vec<ParagraphUse>,
}

/// Reads a body with the styles, the fonts and the lists of its document.
#[derive(Debug)]
pub(super) struct Scanner<'a> {
    pub(super) sheet: &'a StyleSheet,
    pub(super) theme: &'a ThemeFonts,
    pub(super) lists: &'a Lists,
    /// The style of a paragraph that names none.
    pub(super) default: &'a StyleId,
}

impl Scanner<'_> {
    pub(super) fn scan(&self, xml: &str) -> Result<Usage, XmlError> {
        let mut reader = Reader::new(xml);
        let mut usage = Usage::default();
        let mut is_root = true;
        let mut weight = 0;
        let mut end_section = |node: &Node<'_>, weight: &mut u64| {
            let mut section = section(node);
            section.weight = std::mem::take(weight);
            usage.sections.push(section);
        };
        while let Some(event) = reader.next_event()? {
            let Event::Start(element) = event else {
                continue;
            };
            if is_root {
                if !element.is(Ns::Word, "document") {
                    return Err(reader.error("the root element is not w:document"));
                }
                is_root = false;
                continue;
            }
            match (element.ns, element.local) {
                // The paragraphs in these come next.
                (Ns::Word, "body" | "sdt" | "sdtContent" | "customXml" | "ins") => {}
                (Ns::Word, "p") => {
                    let node = reader.subtree(element)?;
                    let paragraph = self.paragraph(&node);
                    weight += paragraph.weight;
                    usage.paragraphs.push(paragraph);
                    if let Some(end) = node.child("pPr").and_then(|props| props.child("sectPr")) {
                        end_section(end, &mut weight);
                    }
                }
                (Ns::Word, "tbl") => {
                    let node = reader.subtree(element)?;
                    let table = self.table(&node);
                    let cells = table.rows.iter().flatten();
                    let paragraphs = cells.flat_map(|cell| &cell.paragraphs);
                    weight += paragraphs.map(|paragraph| paragraph.weight).sum::<u64>();
                    usage.tables.push(table);
                }
                (Ns::Word, "sectPr") => end_section(&reader.subtree(element)?, &mut weight),
                _ => reader.skip()?,
            }
        }
        if usage.sections.is_empty() {
            usage.sections.push(SectionUse::default());
        }
        Ok(usage)
    }

    fn paragraph(&self, node: &Node<'_>) -> ParagraphUse {
        let props = node.child("pPr");
        let style = props
            .and_then(|props| props.value("pStyle"))
            .map(StyleId::new)
            .filter(|id| {
                let style = self.sheet.get(id);
                style.is_some_and(|style| matches!(style.kind, StyleKind::Paragraph { .. }))
            });
        let mut text = Text::default();
        self.runs(node, &mut text);
        ParagraphUse {
            style: style.unwrap_or_else(|| self.default.clone()),
            props: props.map(format::paragraph).unwrap_or_default(),
            list: props
                .and_then(|props| props.child("numPr"))
                .and_then(|item| self.lists.get(item)),
            runs: text.runs,
            weight: text.weight,
            is_sentence: matches!(text.last, Some('.' | ',' | ';')),
        }
    }

    fn runs(&self, node: &Node<'_>, text: &mut Text) {
        for child in &node.children {
            match (child.element.ns, child.element.local) {
                (Ns::Word, "r") => {
                    let mut weight = 0_u64;
                    let parts = child.children.iter();
                    for part in parts.filter(|part| part.element.is(Ns::Word, "t")) {
                        for c in part.text.chars().filter(|c| !c.is_whitespace()) {
                            text.last = Some(c);
                            weight += 1;
                        }
                    }
                    let format = child.child("rPr");
                    let props = format.map(|format| self.run(format)).unwrap_or_default();
                    if weight > 0 && props.hidden != Some(true) {
                        text.weight += weight;
                        match text.runs.last_mut() {
                            Some((last, sum)) if *last == props => *sum += weight,
                            _ => text.runs.push((props, weight)),
                        }
                    }
                }
                // The colour of a link says nothing about the text around it.
                (Ns::Word, "hyperlink") => {
                    let mut inner = Text::default();
                    self.runs(child, &mut inner);
                    text.weight += inner.weight;
                    text.last = inner.last.or(text.last);
                }
                (Ns::Word, "ins" | "moveTo" | "smartTag" | "sdt" | "sdtContent" | "fldSimple") => {
                    self.runs(child, text);
                }
                _ => {}
            }
        }
    }

    fn run(&self, format: &Node<'_>) -> RunProps {
        let style = format.value("rStyle").map(StyleId::new);
        let mut props = self.sheet.text_look(&RunProps::default(), style.as_ref());
        props.over(&format::run(format, self.theme).0);
        props
    }

    fn table(&self, node: &Node<'_>) -> TableUse {
        let props = node.child("tblPr");
        let mut table = TableUse {
            style: props
                .and_then(|props| props.value("tblStyle"))
                .map(StyleId::new)
                .filter(|id| {
                    let style = self.sheet.get(id);
                    style.is_some_and(|style| matches!(style.kind, StyleKind::Table(_)))
                }),
            props: props.map(format::table).unwrap_or_default(),
            ..TableUse::default()
        };
        for row in node
            .children
            .iter()
            .filter(|child| child.element.local == "tr")
        {
            if table.rows.is_empty() {
                let props = row.child("trPr");
                let header = props.and_then(|props| format::toggle(props, "tblHeader"));
                table.has_header = header == Some(true);
            }
            let cells = row
                .children
                .iter()
                .filter(|child| child.element.local == "tc");
            let cells = cells.map(|cell| CellUse {
                props: cell.child("tcPr").map(format::cell).unwrap_or_default(),
                paragraphs: cell
                    .children
                    .iter()
                    .filter(|child| child.element.is(Ns::Word, "p"))
                    .map(|paragraph| self.paragraph(paragraph))
                    .collect(),
            });
            table.rows.push(cells.collect());
        }
        table
    }
}

#[derive(Default)]
struct Text {
    runs: Vec<(RunProps, u64)>,
    weight: u64,
    last: Option<char>,
}
