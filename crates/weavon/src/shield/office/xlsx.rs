use std::collections::HashSet;

use weavon_archive::xml::XmlElement;

use crate::shield::color::{Rgb, parse_hex};
use crate::shield::rules::{self, Rule};
use crate::shield::{Sink, Site};

use super::package::{Package, paragraph_text, relationship_id};

fn hidden_formats(root: &XmlElement) -> Vec<bool> {
    let hidden_codes: HashSet<String> = root
        .child_local("numFmts")
        .map(|formats| {
            formats
                .children_local("numFmt")
                .filter(|format| {
                    format
                        .attr_unqualified("formatCode")
                        .is_some_and(|code| !code.is_empty() && code.chars().all(|c| c == ';'))
                })
                .filter_map(|format| format.attr_unqualified("numFmtId").map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let fonts: Vec<(f32, Option<Rgb>)> = root
        .child_local("fonts")
        .map(|fonts| {
            fonts
                .children_local("font")
                .map(|font| {
                    let size = font
                        .child_local("sz")
                        .and_then(|size| size.attr_unqualified("val"))
                        .and_then(|size| size.parse().ok())
                        .unwrap_or(11.0);
                    (size, font.child_local("color").and_then(spreadsheet_color))
                })
                .collect()
        })
        .unwrap_or_default();
    let fills: Vec<Option<Rgb>> = root
        .child_local("fills")
        .map(|fills| {
            fills
                .children_local("fill")
                .map(|fill| {
                    let pattern = fill.child_local("patternFill")?;
                    if pattern.attr_unqualified("patternType") != Some("solid") {
                        return None;
                    }
                    pattern.child_local("fgColor").and_then(spreadsheet_color)
                })
                .collect()
        })
        .unwrap_or_default();
    let index = |format: &XmlElement, name: &str| {
        format
            .attr_unqualified(name)
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0)
    };
    root.child_local("cellXfs")
        .map(|formats| {
            formats
                .children_local("xf")
                .map(|format| {
                    let number_format = format.attr_unqualified("numFmtId").unwrap_or("0");
                    let (size, color) = fonts
                        .get(index(format, "fontId"))
                        .copied()
                        .unwrap_or((11.0, None));
                    let background = fills
                        .get(index(format, "fillId"))
                        .copied()
                        .flatten()
                        .unwrap_or(Rgb::WHITE);
                    hidden_codes.contains(number_format)
                        || size <= 1.5
                        || color.is_some_and(|color| color.hides_on(background))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn spreadsheet_color(element: &XmlElement) -> Option<Rgb> {
    if let Some(rgb) = element.attr_unqualified("rgb") {
        return parse_hex(rgb);
    }
    let white = Some(Rgb::WHITE);
    let black = Some(Rgb::new(0.0, 0.0, 0.0));
    match (
        element.attr_unqualified("theme"),
        element.attr_unqualified("indexed"),
    ) {
        (Some("0"), _) | (_, Some("1" | "9")) => white,
        (Some("1"), _) | (_, Some("0" | "8")) => black,
        _ => None,
    }
}

fn shared_strings(root: &XmlElement) -> Vec<String> {
    root.children_local("si")
        .map(|item| {
            let mut text = String::new();
            let mut stack = vec![item];
            while let Some(element) = stack.pop() {
                match element.name.local.as_str() {
                    "t" => text.push_str(&element.text()),
                    "rPh" | "phoneticPr" => {}
                    _ => stack.extend(element.elements().collect::<Vec<_>>().into_iter().rev()),
                }
            }
            text
        })
        .collect()
}

fn cell(reference: &str) -> Option<(u32, &str)> {
    let letters = reference
        .chars()
        .take_while(char::is_ascii_uppercase)
        .count();
    let (column, row) = reference.split_at(letters);
    if letters == 0 || row.is_empty() || !row.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let number = column.bytes().fold(0u32, |total, letter| {
        total
            .saturating_mul(26)
            .saturating_add(u32::from(letter - b'A' + 1))
    });
    Some((number, row))
}

struct Sheet<'a> {
    name: &'a str,
    part: &'a str,
    hidden: bool,
    formats: &'a [bool],
    shared: &'a [String],
}

pub(super) fn scan(sink: &mut Sink<'_>, package: &mut Package<'_>) {
    let formats = if package.has("xl/styles.xml") {
        package
            .xml(sink, "xl/styles.xml")
            .map(|root| hidden_formats(&root))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let shared = if package.has("xl/sharedStrings.xml") {
        package
            .xml(sink, "xl/sharedStrings.xml")
            .map(|root| shared_strings(&root))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let relationships = package.relationships(sink, "xl/workbook.xml");
    let Some(workbook) = package.xml(sink, "xl/workbook.xml") else {
        return;
    };
    if let Some(names) = workbook.child_local("definedNames") {
        for name in names.children_local("definedName") {
            let text = name.text();
            if text.chars().any(char::is_alphabetic) {
                sink.hidden(&rules::OFFICE_ATTR, &Site::part("xl/workbook.xml"), &text);
            }
        }
    }
    let sheets = workbook.child_local("sheets");
    for sheet in sheets
        .iter()
        .flat_map(|sheets| sheets.children_local("sheet"))
    {
        let Some(target) = relationship_id(sheet)
            .and_then(|id| {
                relationships
                    .iter()
                    .find(|relationship| relationship.id == id)
            })
            .map(|relationship| relationship.target.clone())
        else {
            continue;
        };
        if !package.has(&target) {
            continue;
        }
        let Some(root) = package.xml(sink, &target) else {
            continue;
        };
        let sheet = Sheet {
            name: sheet.attr_unqualified("name").unwrap_or("Sheet"),
            part: &target,
            hidden: sheet
                .attr_unqualified("state")
                .is_some_and(|state| matches!(state, "hidden" | "veryHidden")),
            formats: &formats,
            shared: &shared,
        };
        sheet.scan(sink, &root);
    }
    for prefix in ["xl/comments", "xl/threadedComments/"] {
        for name in package.names(prefix, ".xml") {
            if let Some(root) = package.xml(sink, &name) {
                let text = paragraph_text(&root);
                if text.chars().any(char::is_alphanumeric) {
                    sink.hidden(&rules::OFFICE_COMMENT, &Site::part(name.as_str()), &text);
                }
            }
        }
    }
    for name in package.names("xl/drawings/drawing", ".xml") {
        if let Some(root) = package.xml(sink, &name) {
            drawing(sink, &Site::part(name.as_str()), &root);
        }
    }
}

fn drawing(sink: &mut Sink<'_>, site: &Site, root: &XmlElement) {
    let mut stack = vec![root];
    while let Some(element) = stack.pop() {
        match element.name.local.as_str() {
            "cNvPr" => {
                for attribute in ["descr", "title"] {
                    if let Some(text) = element.attr_unqualified(attribute) {
                        sink.hidden(&rules::OFFICE_ATTR, site, text);
                    }
                }
            }
            "txBody" => {
                let text = paragraph_text(element);
                if text.chars().any(char::is_alphanumeric) {
                    sink.visible(site, &text);
                }
            }
            _ => stack.extend(element.elements()),
        }
    }
}

impl Sheet<'_> {
    fn scan(&self, sink: &mut Sink<'_>, root: &XmlElement) {
        let mut hidden_columns: Vec<(u32, u32)> = Vec::new();
        for column in root
            .child_local("cols")
            .iter()
            .flat_map(|cols| cols.children_local("col"))
        {
            let hidden = column
                .attr_unqualified("hidden")
                .is_some_and(|hidden| matches!(hidden, "1" | "true"))
                || column
                    .attr_unqualified("width")
                    .and_then(|width| width.parse::<f32>().ok())
                    .is_some_and(|width| width <= 0.1);
            let bound = |name: &str| {
                column
                    .attr_unqualified(name)
                    .and_then(|value| value.parse().ok())
            };
            if let (true, Some(min), Some(max)) = (hidden, bound("min"), bound("max")) {
                hidden_columns.push((min, max));
            }
        }
        let rows = root.child_local("sheetData");
        for row in rows.iter().flat_map(|data| data.children_local("row")) {
            let row_hidden = row
                .attr_unqualified("hidden")
                .is_some_and(|hidden| matches!(hidden, "1" | "true"))
                || row
                    .attr_unqualified("ht")
                    .and_then(|height| height.parse::<f32>().ok())
                    .is_some_and(|height| height <= 0.5);
            let mut visible = Line::default();
            let mut styled = Line::default();
            let mut part_hidden = Line::default();
            for cell_element in row.children_local("c") {
                let reference = cell_element.attr_unqualified("r").unwrap_or("");
                let column = cell(reference).map_or(0, |(column, _)| column);
                if let Some(formula) = cell_element.child_local("f") {
                    let formula = formula.text();
                    if formula.chars().any(char::is_alphabetic) {
                        sink.hidden(
                            &rules::OFFICE_ATTR,
                            &self.site(reference, reference),
                            &formula,
                        );
                    }
                }
                let Some(text) = self.value(cell_element) else {
                    continue;
                };
                let column_hidden = hidden_columns
                    .iter()
                    .any(|&(min, max)| (min..=max).contains(&column));
                let style_hidden = cell_element
                    .attr_unqualified("s")
                    .and_then(|style| style.parse::<usize>().ok())
                    .and_then(|style| self.formats.get(style))
                    .copied()
                    .unwrap_or(false);
                let line = if self.hidden || row_hidden || column_hidden {
                    &mut part_hidden
                } else if style_hidden {
                    &mut styled
                } else {
                    &mut visible
                };
                line.add(reference, &text);
            }
            self.flush(sink, &visible, None);
            self.flush(sink, &styled, Some(&rules::OFFICE_HIDDEN));
            self.flush(sink, &part_hidden, Some(&rules::OFFICE_HIDDEN_PART));
        }
    }

    fn value(&self, cell: &XmlElement) -> Option<String> {
        let text = match cell.attr_unqualified("t") {
            Some("s") => {
                let index = cell.child_local("v")?.text().trim().parse::<usize>().ok()?;
                self.shared.get(index)?.clone()
            }
            Some("inlineStr") => paragraph_text(cell.child_local("is")?),
            Some("str") => cell.child_local("v")?.text().to_string(),
            _ => return None,
        };
        text.chars().any(char::is_alphanumeric).then_some(text)
    }

    fn site(&self, first: &str, last: &str) -> Site {
        let locator = (cell(first).is_some() && cell(last).is_some())
            .then(|| format!("{}/{first}:{last}", self.name));
        Site::part(self.part).with_locator(locator)
    }

    fn flush(&self, sink: &mut Sink<'_>, line: &Line, rule: Option<&'static Rule>) {
        if line.text.is_empty() {
            return;
        }
        let site = self.site(&line.first, &line.last);
        match rule {
            Some(rule) => sink.hidden(rule, &site, &line.text),
            None => sink.visible(&site, &line.text),
        }
    }
}

#[derive(Default)]
struct Line {
    first: String,
    last: String,
    text: String,
}

impl Line {
    fn add(&mut self, reference: &str, text: &str) {
        if self.text.is_empty() {
            reference.clone_into(&mut self.first);
        } else {
            self.text.push('\t');
        }
        reference.clone_into(&mut self.last);
        self.text.push_str(text);
    }
}
