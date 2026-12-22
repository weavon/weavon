use weavon_archive::xml::XmlElement;
use weavon_ast::{Inline, Meta};
use weavon_plugin_kit::doc::{push_words, words};
use weavon_plugin_sdk::{Failure, Output};

use crate::inline::{OriginalData, attr, segment};
use crate::page::{Cell, Page, cell, code_cell, join_lines};

const MAX_LANGUAGE_COLUMNS: usize = 4;

/// The language of a `tuv` element. In TMX files before 1.4, the attribute has
/// no prefix.
fn language(variant: &XmlElement) -> &str {
    variant.attr_local("lang").unwrap_or_default()
}

fn languages<'e>(header: Option<&'e XmlElement>, units: &[&'e XmlElement]) -> Vec<&'e str> {
    let mut languages: Vec<&str> = Vec::new();
    let mut has_source = false;
    for variant in units.iter().flat_map(|unit| unit.children_local("tuv")) {
        let name = language(variant);
        if languages
            .iter()
            .any(|known| known.eq_ignore_ascii_case(name))
        {
            continue;
        }
        let is_source = !has_source
            && header.is_some_and(|header| attr(header, "srclang").eq_ignore_ascii_case(name));
        if is_source {
            has_source = true;
            languages.insert(0, name);
        } else {
            languages.push(name);
        }
        if languages.len() > MAX_LANGUAGE_COLUMNS {
            break;
        }
    }
    languages
}

fn notes(element: &XmlElement) -> Vec<Vec<Inline>> {
    let mut lines: Vec<_> = element
        .children_local("note")
        .map(|note| words(&note.all_text()))
        .collect();
    lines.extend(element.children_local("prop").map(|property| {
        let mut line = vec![Inline::Strong(words(attr(property, "type"))), Inline::Space];
        push_words(&mut line, &property.all_text());
        line
    }));
    lines
}

fn text(variant: &XmlElement) -> Vec<Inline> {
    let content = variant.child_local("seg");
    content.map_or_else(Vec::new, |content| segment(content, &OriginalData::new()))
}

fn unit_notes(unit: &XmlElement) -> Cell {
    let variants = unit.children_local("tuv").flat_map(notes);
    cell(join_lines(notes(unit).into_iter().chain(variants)))
}

pub(crate) fn write(root: &XmlElement, output: &mut Output) -> Result<(), Failure> {
    let header = root.child_local("header");
    let body = root.child_local("body").ok_or(Failure::Malformed)?;
    let units: Vec<&XmlElement> = body.children_local("tu").collect();
    let mut page = Page::start(output, &Meta::default())?;
    if let Some(header) = header {
        let tool = [
            attr(header, "creationtool"),
            attr(header, "creationtoolversion"),
        ];
        page.facts([
            ("Source language", words(attr(header, "srclang"))),
            ("Tool", words(&tool.join(" "))),
            ("Data type", words(attr(header, "datatype"))),
            ("Segment type", words(attr(header, "segtype"))),
            ("Date", words(attr(header, "creationdate"))),
            ("Units", words(&units.len().to_string())),
            ("Notes", join_lines(notes(header))),
        ])?;
    }
    let languages = languages(header, &units);
    if languages.len() > MAX_LANGUAGE_COLUMNS {
        write_language_rows(&mut page, &units)?;
    } else {
        write_language_columns(&mut page, &units, &languages)?;
    }
    page.finish()
}

fn write_language_columns(
    page: &mut Page<'_>,
    units: &[&XmlElement],
    languages: &[&str],
) -> Result<(), Failure> {
    let mut head = vec!["ID"];
    head.extend(languages);
    head.push("Notes");
    let rows = units.iter().map(|unit| {
        let mut row = vec![code_cell(attr(unit, "tuid"))];
        row.extend(languages.iter().map(|name| {
            let variants = unit
                .children_local("tuv")
                .filter(|variant| language(variant).eq_ignore_ascii_case(name));
            cell(join_lines(variants.map(text)))
        }));
        row.push(unit_notes(unit));
        row
    });
    page.table(&head, rows.collect())
}

fn write_language_rows(page: &mut Page<'_>, units: &[&XmlElement]) -> Result<(), Failure> {
    let mut rows = Vec::new();
    for (index, unit) in units.iter().enumerate() {
        let id = match attr(unit, "tuid") {
            "" => (index + 1).to_string(),
            id => id.to_owned(),
        };
        for (index, variant) in unit.children_local("tuv").enumerate() {
            rows.push(vec![
                code_cell(&id),
                cell(words(language(variant))),
                cell(text(variant)),
                if index == 0 {
                    unit_notes(unit)
                } else {
                    Cell::new()
                },
            ]);
        }
    }
    page.table(&["ID", "Language", "Text", "Notes"], rows)
}
