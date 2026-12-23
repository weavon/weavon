//! Writes a collection as Pandoc JSON. A deck can have thousands of notes, and
//! a tree of blocks for each field uses too much fuel.

use std::collections::BTreeMap;
use std::io::Write;

use weavon_ast::json::ToJson;
use weavon_ast::{API_VERSION, Attr, Block};
use weavon_plugin_kit::doc::{text_cell, words};
use weavon_plugin_kit::work::Work;
use weavon_plugin_sdk::Failure;

use super::collection::{Collection, DeckPath, Note, NoteType};
use super::field::{self, is_mark};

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
    collection: Collection,
    work: &Work,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let Collection { note_types, decks } = collection;
    let [major, minor, patch, build] = API_VERSION;
    let start = format!(
        r#"{{"pandoc-api-version":[{major},{minor},{patch},{build}],"meta":{{}},"blocks":["#
    );
    let mut page = Page {
        out,
        json: start.into_bytes(),
        work,
    };
    let mut last = DeckPath::new();
    let mut is_first = true;
    for (path, notes) in decks {
        let mut names = path.iter().zip(&last);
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
        let mut by_type: BTreeMap<i64, Vec<Note>> = BTreeMap::new();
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

    fn table(&mut self, note_type: Option<&NoteType>, notes: &[Note]) -> Result<(), Failure> {
        let mut has_text: Vec<bool> = Vec::new();
        for note in notes {
            for (at, field) in note.fields().enumerate() {
                match has_text.get_mut(at) {
                    Some(has_text) => *has_text |= !field.is_empty(),
                    None => has_text.push(!field.is_empty()),
                }
            }
        }
        let has_tags = notes.iter().any(Note::has_tags);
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
        let names = names.iter().map(String::as_str);
        let names = names.chain(std::iter::repeat("")).take(has_text.len());
        self.row(
            names,
            has_tags.then_some("Tags"),
            &has_text,
            false,
            |name| Ok(text_cell(name)),
        )?;
        self.push(&format!("]],[[{ATTR},0,[],["));
        for (at, note) in notes.iter().enumerate() {
            if at > 0 {
                self.push(",");
            }
            let tags = has_tags.then_some(note.tags.as_str());
            self.row(
                note.fields(),
                tags,
                &has_text,
                !note.has_marks,
                field::blocks,
            )?;
        }
        self.push(&format!("]]],[{ATTR},[]]]}}"));
        Ok(())
    }

    fn row<'f>(
        &mut self,
        fields: impl Iterator<Item = &'f str>,
        tags: Option<&str>,
        has_text: &[bool],
        is_words: bool,
        blocks: impl Fn(&str) -> Result<Vec<Block>, Failure>,
    ) -> Result<(), Failure> {
        self.push(r#"[["",[],[]],["#);
        let mut is_first = true;
        let fields = fields.chain(std::iter::repeat("")).zip(has_text);
        let fields = fields.filter(|(_, has_text)| **has_text);
        for text in fields.map(|(field, _)| field).chain(tags) {
            self.separate(&mut is_first);
            self.push(r#"[["",[],[]],{"t":"AlignDefault"},1,1,"#);
            if is_words || !text.bytes().any(is_mark) {
                self.push("[");
                self.push_words(text);
                self.push("]]");
            } else {
                encode(&blocks(text)?, &mut self.json);
                self.push("]");
            }
        }
        self.push("]]");
        if self.json.len() > FLUSH_BYTES {
            self.flush()?;
        }
        Ok(())
    }

    fn push_words(&mut self, text: &str) {
        let words = text
            .as_bytes()
            .split(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
            .filter(|word| !word.is_empty());
        let mut start: &[u8] = br#"{"t":"Plain","c":[{"t":"Str","c":""#;
        for word in words {
            self.json.extend_from_slice(start);
            self.json.extend_from_slice(word);
            self.json.extend_from_slice(br#""}"#);
            start = br#",{"t":"Space"},{"t":"Str","c":""#;
        }
        if start.starts_with(b",") {
            self.json.extend_from_slice(b"]}");
        }
    }
}
