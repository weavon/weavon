//! Writes a collection as Pandoc JSON. A deck can have thousands of notes, and
//! a tree of blocks for each field uses too much fuel.

use std::collections::BTreeMap;
use std::io::Write;

use weavon_ast::json::ToJson;
use weavon_ast::json::value_to_json;
use weavon_ast::{Attr, Block, PANDOC_API_VERSION};
use weavon_plugin_kit::doc::{text_cell, words};
use weavon_plugin_kit::work::{Work, check_fuel};
use weavon_plugin_sdk::Failure;

use super::collection::{Collection, Note, NoteType};
use super::field;

const MAX_LEVEL: usize = 6;
const FLUSH_BYTES: usize = 64 << 10;

/// The measured fuel to write one byte of a name.
const UNITS_PER_NAME_BYTE: u64 = 350;

const ATTR: &str = r#"["",[],[]]"#;

fn encode<T: ToJson + ?Sized>(value: &T, json: &mut Vec<u8>) {
    value.encode(json);
}

struct Page<'a> {
    out: &'a mut dyn Write,
    json: Vec<u8>,
    work: &'a Work,
}

pub(super) fn write(
    collection: &Collection,
    work: &Work,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let Collection { note_types, decks } = collection;
    let start = format!(
        r#"{{"pandoc-api-version":{},"meta":{{}},"blocks":["#,
        value_to_json(PANDOC_API_VERSION)
    );
    let mut page = Page {
        out,
        json: start.into_bytes(),
        work,
    };
    let mut last: &[String] = &[];
    let mut is_first = true;
    for (path, notes) in decks {
        let mut names = path.iter().zip(last);
        let same = names.position(|(name, last)| name != last);
        let same = same.unwrap_or(path.len().min(last.len()));
        for (level, name) in path.iter().enumerate().skip(same) {
            let level = (level + 1).min(MAX_LEVEL) as i64;
            page.separate(&mut is_first);
            work.spend(name.len(), UNITS_PER_NAME_BYTE)?;
            let heading = Block::header(level, Attr::default(), words(name));
            encode(&heading, &mut page.json);
        }
        last = path;
        let mut by_type: BTreeMap<i64, Vec<&Note>> = BTreeMap::new();
        for note in notes {
            by_type.entry(note.note_type).or_default().push(note);
        }
        for (id, notes) in by_type {
            page.separate(&mut is_first);
            page.table(note_types.get(&id), &notes)?;
        }
    }
    page.push("]}");
    page.flush()
}

impl Page<'_> {
    fn push(&mut self, json: &str) {
        self.json.extend_from_slice(json.as_bytes());
    }

    fn separate(&mut self, is_first: &mut bool) {
        if !std::mem::take(is_first) {
            self.push(",");
        }
    }

    fn flush(&mut self) -> Result<(), Failure> {
        let result = self.out.write_all(&self.json);
        self.json.clear();
        result.map_err(|_| Failure::Output)
    }

    fn flush_large(&mut self) -> Result<(), Failure> {
        if self.json.len() > FLUSH_BYTES {
            self.flush()?;
        }
        Ok(())
    }

    fn table(&mut self, note_type: Option<&NoteType>, notes: &[&Note]) -> Result<(), Failure> {
        let mut has_text: Vec<bool> = Vec::new();
        for note in notes {
            for (at, field) in note.fields().map(|(field, _)| field).enumerate() {
                match has_text.get_mut(at) {
                    Some(has_text) => *has_text |= !field.is_empty(),
                    None => has_text.push(!field.is_empty()),
                }
            }
        }
        let has_tags = notes.iter().any(|note| note.has_tags());
        let shown = has_text.iter().filter(|has_text| **has_text).count();
        let columns = shown + usize::from(has_tags);

        self.push(&format!(r#"{{"t":"Table","c":[{ATTR},[null,"#));
        let caption = note_type.map_or("", |note_type| &note_type.name);
        encode(&text_cell(caption), &mut self.json);
        self.push("],[");
        let column = r#"[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]"#;
        self.push(&vec![column; columns].join(","));
        self.push(&format!("],[{ATTR},["));
        let names = note_type.map_or(&[][..], |note_type| &note_type.fields);
        let name_bytes = caption.len() + names.iter().map(String::len).sum::<usize>();
        self.work.spend(name_bytes, UNITS_PER_NAME_BYTE)?;
        let names = names.iter().map(|name| (name.as_str(), true));
        let tags = has_tags.then_some(("Tags", false));
        self.row(names, tags, &has_text, |name| Ok(text_cell(name)))?;
        self.push(&format!("]],[[{ATTR},0,[],["));
        let work = self.work;
        for (at, note) in notes.iter().enumerate() {
            if at > 0 {
                self.push(",");
            }
            check_fuel(note.units)?;
            let tags = has_tags.then_some(note.tags());
            self.row(note.fields(), tags, &has_text, |text| {
                field::blocks(text, work)
            })?;
        }
        self.push(&format!("]]],[{ATTR},[]]]}}"));
        Ok(())
    }

    fn row<'f>(
        &mut self,
        fields: impl Iterator<Item = (&'f str, bool)>,
        tags: Option<(&'f str, bool)>,
        has_text: &[bool],
        blocks: impl Fn(&str) -> Result<Vec<Block>, Failure>,
    ) -> Result<(), Failure> {
        self.push(r#"[["",[],[]],["#);
        let mut is_first = true;
        let fields = fields.chain(std::iter::repeat(("", false))).zip(has_text);
        let fields = fields.filter(|(_, has_text)| **has_text);
        for (text, has_mark) in fields.map(|(field, _)| field).chain(tags) {
            self.separate(&mut is_first);
            self.push(r#"[["",[],[]],{"t":"AlignDefault"},1,1,"#);
            if has_mark {
                encode(&blocks(text)?, &mut self.json);
                self.push("]");
            } else {
                self.push("[");
                self.push_words(text)?;
                self.push("]]");
            }
        }
        self.push("]]");
        self.flush_large()
    }

    fn push_words(&mut self, text: &str) -> Result<(), Failure> {
        let words = text
            .as_bytes()
            .split(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'));
        let mut words = words.filter(|word| !word.is_empty());
        let Some(first) = words.next() else {
            return Ok(());
        };
        self.push(r#"{"t":"Plain","c":[{"t":"Str","c":""#);
        self.json.extend_from_slice(first);
        for word in words {
            self.push(r#""},{"t":"Space"},{"t":"Str","c":""#);
            self.json.extend_from_slice(word);
            self.flush_large()?;
        }
        self.push(r#""}]}"#);
        Ok(())
    }
}
