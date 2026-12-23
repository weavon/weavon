//! XLIFF 1.2 and XLIFF 2.
//!
//! In XLIFF 1.2, a `trans-unit` has one source and one target, which can
//! have marks for their segments. In version 2, a `unit` has a list of
//! segments.

use weavon_archive::xml::XmlElement;
use weavon_ast::{Inline, Meta};
use weavon_plugin_kit::doc::words;
use weavon_plugin_sdk::{Failure, Output};

use crate::inline::{OriginalData, attr, segment};
use crate::page::{Page, cell, code, code_cell, join_lines};

const HEAD: [&str; 6] = ["ID", "Group", "Source", "Target", "State", "Notes"];

#[derive(Default)]
struct Segment {
    id: String,
    group: String,
    source: Vec<Inline>,
    target: Vec<Inline>,
    states: Vec<String>,
    notes: Vec<Vec<Inline>>,
}

struct Version {
    unit: &'static str,
    read_unit: fn(&XmlElement, &str, &mut Vec<Segment>),
}

const VERSION_1: Version = Version {
    unit: "trans-unit",
    read_unit: read_trans_unit,
};

const VERSION_2: Version = Version {
    unit: "unit",
    read_unit,
};

pub(crate) fn write(root: &XmlElement, output: &mut Output) -> Result<(), Failure> {
    let version = match attr(root, "version") {
        version if version.starts_with("1.") => VERSION_1,
        version if version.starts_with("2.") => VERSION_2,
        _ => return Err(Failure::UnknownFormat),
    };
    let mut page = Page::start(output, &Meta::default())?;
    for file in root.children_local("file") {
        write_file(&mut page, root, file, &version)?;
    }
    page.finish()
}

fn write_file(
    page: &mut Page<'_>,
    root: &XmlElement,
    file: &XmlElement,
    version: &Version,
) -> Result<(), Failure> {
    let mut segments = Vec::new();
    let body = file.child_local("body").unwrap_or(file);
    read_group(body, "", version, &mut segments);

    let name = match attr(file, "original") {
        "" => attr(file, "id"),
        original => original,
    };
    page.heading(vec![code(name)])?;
    let header = file.child_local("header");
    let notes = notes(file)
        .into_iter()
        .chain(header.into_iter().flat_map(notes));
    let notes = join_lines(notes);
    let with_target = segments.iter().filter(|s| !s.target.is_empty()).count();
    let languages = |names: [&str; 2]| {
        let mut values = [attr(file, names[0]), attr(root, names[1])].into_iter();
        words(values.find(|value| !value.is_empty()).unwrap_or_default())
    };
    page.facts([
        ("Source language", languages(["source-language", "srcLang"])),
        ("Target language", languages(["target-language", "trgLang"])),
        ("Data type", words(attr(file, "datatype"))),
        ("Product", words(attr(file, "product-name"))),
        ("Product version", words(attr(file, "product-version"))),
        ("Date", words(attr(file, "date"))),
        ("Segments", words(&segments.len().to_string())),
        ("Segments with a target", words(&with_target.to_string())),
        ("Notes", notes),
    ])?;
    let rows = segments.into_iter().map(|segment| {
        vec![
            code_cell(&segment.id),
            cell(words(&segment.group)),
            cell(segment.source),
            cell(segment.target),
            cell(words(&segment.states.join(", "))),
            cell(join_lines(segment.notes)),
        ]
    });
    page.table(&HEAD, rows.collect())
}

fn read_group(element: &XmlElement, path: &str, version: &Version, out: &mut Vec<Segment>) {
    for child in element.elements() {
        let local = child.name.local.as_str();
        if local == version.unit {
            (version.read_unit)(child, path, out);
        } else if local == "group" {
            let name = [attr(child, "resname"), attr(child, "name")].concat();
            let path = match (path, name.as_str()) {
                (path, "") => path.to_owned(),
                ("", name) => name.to_owned(),
                (path, name) => format!("{path} / {name}"),
            };
            read_group(child, &path, version, out);
        }
    }
}

fn notes(element: &XmlElement) -> Vec<Vec<Inline>> {
    let own = element.children_local("note");
    let listed = element.children_local("notes");
    own.chain(listed.flat_map(|notes| notes.children_local("note")))
        .map(note)
        .collect()
}

fn note(note: &XmlElement) -> Vec<Inline> {
    let label = [attr(note, "from"), attr(note, "category")].concat();
    let mut line = Vec::new();
    if !label.is_empty() {
        line.extend([Inline::Strong(words(&label)), Inline::Space]);
    }
    line.extend(words(&note.all_text()));
    line
}

fn name_note(name: &str) -> Vec<Inline> {
    if name.is_empty() {
        return Vec::new();
    }
    let mut line = words("Name");
    line.extend([Inline::Space, code(name)]);
    line
}

fn push_state(states: &mut Vec<String>, state: &str) {
    if !state.is_empty() {
        states.push(state.to_owned());
    }
}

fn push_mark_comments(element: &XmlElement, out: &mut Vec<Vec<Inline>>) {
    for child in element.elements() {
        if child.name.local.as_str() == "mrk" {
            // XLIFF 2 has the comment in the attribute `value`.
            let comment = [attr(child, "comment"), attr(child, "value")].concat();
            if !comment.is_empty() {
                let mut line = vec![Inline::Strong(words(&child.all_text())), Inline::Space];
                line.extend(words(&comment));
                out.push(line);
            }
        }
        push_mark_comments(child, out);
    }
}

fn push_segment_marks<'e>(element: &'e XmlElement, out: &mut Vec<&'e XmlElement>) {
    for child in element.elements() {
        if child.name.local.as_str() == "mrk" && attr(child, "mtype") == "seg" {
            out.push(child);
        } else {
            push_segment_marks(child, out);
        }
    }
}

fn read_trans_unit(unit: &XmlElement, group: &str, out: &mut Vec<Segment>) {
    let data = OriginalData::new();
    let content = |element: Option<&XmlElement>| {
        element.map_or_else(Vec::new, |element| segment(element, &data))
    };
    let id = attr(unit, "id");
    let source = unit.child_local("source");
    let target = unit.child_local("target");

    let mut states = Vec::new();
    if let Some(target) = target {
        push_state(&mut states, attr(target, "state"));
        push_state(&mut states, attr(target, "state-qualifier"));
    }
    if attr(unit, "approved") == "yes" {
        push_state(&mut states, "approved");
    }
    if attr(unit, "translate") == "no" {
        push_state(&mut states, "do not translate");
    }
    let mut unit_notes = vec![name_note(attr(unit, "resname"))];
    unit_notes.extend(notes(unit));
    for element in source.into_iter().chain(target) {
        push_mark_comments(element, &mut unit_notes);
    }

    let mut sources = Vec::new();
    if let Some(segmented) = unit.child_local("seg-source") {
        push_segment_marks(segmented, &mut sources);
    }
    let mut targets = Vec::new();
    if let Some(target) = target {
        push_segment_marks(target, &mut targets);
    }
    let first = out.len();
    if sources.is_empty() {
        out.push(Segment {
            id: id.to_owned(),
            source: content(source),
            target: content(target),
            ..Segment::default()
        });
    }
    for source in sources {
        let mark = attr(source, "mid");
        let target = targets.iter().find(|target| attr(target, "mid") == mark);
        out.push(Segment {
            id: format!("{id}/{mark}"),
            source: content(Some(source)),
            target: content(target.copied()),
            ..Segment::default()
        });
    }
    let segments = out.get_mut(first..).unwrap_or_default();
    for segment in segments.iter_mut() {
        segment.group = group.to_owned();
        segment.states.clone_from(&states);
    }
    if let Some(segment) = segments.first_mut() {
        segment.notes = unit_notes;
    }
}

fn read_unit(unit: &XmlElement, group: &str, out: &mut Vec<Segment>) {
    let data: OriginalData<'_> = unit
        .child_local("originalData")
        .into_iter()
        .flat_map(|list| list.children_local("data"))
        .map(|data| (attr(data, "id"), data.all_text().to_string()))
        .collect();
    let mut unit_notes = vec![name_note(attr(unit, "name"))];
    unit_notes.extend(notes(unit));
    let id = attr(unit, "id");
    let elements = unit
        .elements()
        .filter(|element| matches!(element.name.local.as_str(), "segment" | "ignorable"));
    let first = out.len();
    for element in elements {
        let content = |name: &str| {
            let element = element.child_local(name);
            element.map_or_else(Vec::new, |element| segment(element, &data))
        };
        let source = content("source");
        let target = content("target");
        // An ignorable element often has only the space between two segments.
        if element.name.local.as_str() == "ignorable" && source.is_empty() && target.is_empty() {
            continue;
        }
        push_mark_comments(element, &mut unit_notes);
        let mut states = Vec::new();
        push_state(&mut states, attr(element, "state"));
        push_state(&mut states, attr(element, "subState"));
        if attr(unit, "translate") == "no" {
            push_state(&mut states, "do not translate");
        }
        out.push(Segment {
            id: match attr(element, "id") {
                "" if out.len() == first => id.to_owned(),
                "" => format!("{id}/{}", out.len() - first + 1),
                segment => format!("{id}/{segment}"),
            },
            group: group.to_owned(),
            source,
            target,
            states,
            notes: std::mem::take(&mut unit_notes),
        });
    }
}
