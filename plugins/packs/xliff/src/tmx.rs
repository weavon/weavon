use weavon_archive::xml::XmlElement;
use weavon_ast::Inline;
use weavon_plugin_kit::doc::{copy, join, push_words, words};
use weavon_plugin_kit::text::is_same_name;
use weavon_plugin_kit::work::{Kept, push};
use weavon_plugin_kit::xml::{all_text, child, children};
use weavon_plugin_sdk::{Failure, Output, fueled};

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
    for variant in fueled(units).flat_map(|unit| children(unit, "tuv")) {
        let name = language(variant);
        if languages.iter().any(|known| is_same_name(known, name)) {
            continue;
        }
        let is_source =
            !has_source && header.is_some_and(|header| is_same_name(attr(header, "srclang"), name));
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
    let mut lines: Vec<_> = children(element, "note")
        .map(|note| words(&all_text(note)))
        .collect();
    lines.extend(children(element, "prop").map(|property| {
        let mut line = vec![Inline::Strong(words(attr(property, "type"))), Inline::Space];
        push_words(&mut line, &all_text(property));
        line
    }));
    lines
}

fn text(variant: &XmlElement) -> Vec<Inline> {
    let content = child(variant, "seg");
    content.map_or_else(Vec::new, |content| {
        segment(content, &OriginalData::default())
    })
}

fn unit_notes(unit: &XmlElement) -> Cell {
    let variants = children(unit, "tuv").flat_map(notes);
    cell(join_lines(notes(unit).into_iter().chain(variants)))
}

pub(crate) fn write(root: &XmlElement, output: &mut Output) -> Result<(), Failure> {
    let header = child(root, "header");
    let body = child(root, "body").ok_or(Failure::Malformed)?;
    let units: Vec<&XmlElement> = children(body, "tu").collect();
    let mut page = Page::start(output, Kept::default())?;
    if let Some(header) = header {
        let tool = [
            attr(header, "creationtool"),
            attr(header, "creationtoolversion"),
        ];
        page.facts([
            ("Source language", words(attr(header, "srclang"))),
            ("Tool", words(&join(&tool, " "))),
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
            let variants = children(unit, "tuv");
            let variants = variants.filter(|variant| is_same_name(language(variant), name));
            cell(join_lines(variants.map(text)))
        }));
        row.push(unit_notes(unit));
        row
    });
    page.table(&head, rows)
}

fn write_language_rows(page: &mut Page<'_>, units: &[&XmlElement]) -> Result<(), Failure> {
    let mut rows = Kept::new(Vec::new());
    for (index, unit) in fueled(units).enumerate() {
        let id = match attr(unit, "tuid") {
            "" => (index + 1).to_string(),
            id => copy(id),
        };
        for (index, variant) in children(unit, "tuv").enumerate() {
            let row = vec![
                code_cell(&id),
                cell(words(language(variant))),
                cell(text(variant)),
                if index == 0 {
                    unit_notes(unit)
                } else {
                    Cell::new()
                },
            ];
            push(&mut rows, row)?;
        }
    }
    page.table(&["ID", "Language", "Text", "Notes"], Kept::into_inner(rows))
}
