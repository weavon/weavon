//! Build one index of names, paths and slots for the embedded data files.

use std::fmt::Write as _;
use std::io;

use super::{PRIVATE, TextSlots};

/// Formats that use the template of another format.
const TEMPLATE_ALIASES: &[(&str, &str)] = &[
    ("asciidoc_legacy", "asciidoc"),
    ("asciidoctor", "asciidoc"),
    ("bbcode_fluxbb", "bbcode"),
    ("bbcode_hubzilla", "bbcode"),
    ("bbcode_phpbb", "bbcode"),
    ("bbcode_steam", "bbcode"),
    ("bbcode_xenforo", "bbcode"),
    ("commonmark_x", "commonmark"),
    ("docbook", "docbook5"),
    ("docx", "openxml"),
    ("epub", "epub3"),
    ("fodt", "opendocument"),
    ("gfm", "commonmark"),
    ("html", "html5"),
    ("jats", "jats_archiving"),
    ("markdown_github", "markdown"),
    ("markdown_mmd", "markdown"),
    ("markdown_phpextra", "markdown"),
    ("markdown_strict", "markdown"),
    ("odt", "opendocument"),
];

pub(super) fn write_index(
    count: usize,
    text_slots: &TextSlots,
    groups: &str,
    slots: &str,
) -> io::Result<String> {
    let TextSlots {
        public: public_slots,
        private: private_slots,
        tags,
        terms,
    } = text_slots;
    let mut index = String::new();
    let fmt = io::Error::other;
    let mut index_text = String::new();
    let to_u16 = |n: usize| u16::try_from(n).map_err(io::Error::other);
    let mut intern = |s: &str| -> io::Result<(u16, u16)> {
        if let Some(pos) = index_text.find(s) {
            Ok((to_u16(pos)?, to_u16(pos + s.len())?))
        } else {
            let start = to_u16(index_text.len())?;
            index_text.push_str(s);
            let end = to_u16(index_text.len())?;
            Ok((start, end))
        }
    };
    let term_spans: Vec<(u16, u16)> = terms.iter().map(|t| intern(t)).collect::<io::Result<_>>()?;
    let tag_spans: Vec<((u16, u16), usize)> = tags
        .iter()
        .map(|(tag, slot)| Ok((intern(tag)?, *slot)))
        .collect::<io::Result<_>>()?;
    let file_spans: Vec<((u16, u16), usize)> = public_slots
        .iter()
        .map(|(path, slot)| Ok((intern(path)?, *slot)))
        .collect::<io::Result<_>>()?;
    let mut templates = Vec::new();
    for (path, _) in public_slots {
        let Some(name) = path.strip_prefix("templates/default.") else {
            continue;
        };
        // Only DOCX uses the OpenXML template. OpenXML is not a writer name.
        if name != "openxml" {
            templates.push((name, path));
        }
        for &(alias, target) in TEMPLATE_ALIASES {
            if target == name {
                templates.push((alias, path));
            }
        }
    }
    templates.sort_unstable();
    writeln!(index, "type Span = (u16, u16);").map_err(fmt)?;
    writeln!(
        index,
        "pub(crate) static DEFAULT_TEMPLATES: [(Span, Span); {}] = [",
        templates.len()
    )
    .map_err(fmt)?;
    for (name, path) in templates {
        writeln!(index, "    ({:?}, {:?}),", intern(name)?, intern(path)?).map_err(fmt)?;
    }
    writeln!(index, "];").map_err(fmt)?;
    writeln!(index, "/// The number of texts.").map_err(fmt)?;
    writeln!(index, "const COUNT: usize = {count};").map_err(fmt)?;
    writeln!(index, "/// Names and paths for all index entries.").map_err(fmt)?;
    writeln!(index, "pub(crate) const INDEX_TEXT: &str = {index_text:?};").map_err(fmt)?;
    writeln!(
        index,
        "pub(crate) fn index_text((start, end): (u16, u16)) -> &'static str {{"
    )
    .map_err(fmt)?;
    writeln!(
        index,
        "    INDEX_TEXT.get(usize::from(start)..usize::from(end)).unwrap_or_default()"
    )
    .map_err(fmt)?;
    writeln!(index, "}}").map_err(fmt)?;
    writeln!(
        index,
        "/// The terms of the label table, in the order of each stream."
    )
    .map_err(fmt)?;
    writeln!(
        index,
        "pub(crate) static TERM_NAMES: [(u16, u16); {}] = [",
        term_spans.len()
    )
    .map_err(fmt)?;
    for (start, end) in &term_spans {
        writeln!(index, "    ({start}, {end}),").map_err(fmt)?;
    }
    writeln!(index, "];").map_err(fmt)?;
    writeln!(index, "/// The number of tags of the label table.").map_err(fmt)?;
    writeln!(index, "pub(crate) const TAG_COUNT: usize = {};", tags.len()).map_err(fmt)?;
    writeln!(
        index,
        "/// Each tag of the label table in ASCII lowercase and its slot, sorted by tag."
    )
    .map_err(fmt)?;
    writeln!(
        index,
        "pub(crate) static TERM_TAGS: [((u16, u16), u16); TAG_COUNT] = ["
    )
    .map_err(fmt)?;
    for ((start, end), slot) in &tag_spans {
        writeln!(index, "    (({start}, {end}), {slot}),").map_err(fmt)?;
    }
    writeln!(index, "];").map_err(fmt)?;
    writeln!(
        index,
        "/// The path of each public file and its slot, sorted by path."
    )
    .map_err(fmt)?;
    writeln!(
        index,
        "pub(crate) static FILES: [((u16, u16), u16); {}] = [",
        file_spans.len()
    )
    .map_err(fmt)?;
    for ((start, end), slot) in &file_spans {
        writeln!(index, "    (({start}, {end}), {slot}),").map_err(fmt)?;
    }
    writeln!(index, "];").map_err(fmt)?;
    for (path, name) in PRIVATE {
        let slot = private_slots
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, slot)| *slot)
            .ok_or_else(|| io::Error::other(format!("missing private slot for {path}")))?;
        writeln!(index, "/// The slot of `data/{path}`.").map_err(fmt)?;
        writeln!(index, "pub(crate) const {name}: usize = {slot};").map_err(fmt)?;
    }
    writeln!(index, "/// The end offset of each text within its group.").map_err(fmt)?;
    writeln!(index, "static SLOTS: [u32; COUNT] = [\n{slots}];").map_err(fmt)?;
    writeln!(
        index,
        "/// The compressed start and end of each group, its uncompressed length, and its exclusive end slot."
    )
    .map_err(fmt)?;
    writeln!(
        index,
        "static GROUPS: &[(u32, u32, u32, u16)] = &[\n{groups}];"
    )
    .map_err(fmt)?;
    Ok(index)
}
