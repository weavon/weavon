//! The speaker notes of a slide go in a `Div` with the class `notes`, which
//! Pandoc writes as the notes of a slide.
//!
//! The `KN.SlideArchive` of a slide file refers to the title placeholder
//! (field 5) and to the `KN.NoteArchive` of the notes (field 27). Each
//! reaches its text storage. The `KN.SlideNodeArchive` objects of
//! `Index/Document.iwa` give the order of the slides.

use std::collections::BTreeMap;

use weavon_ast::{Attr, Block};
use weavon_plugin_kit::text::parse_number;
use weavon_plugin_kit::work::{Kept, check_fuel, push, release, sort_by};
use weavon_plugin_sdk::{Failure, fueled, proceed};

use crate::render::DocumentWriter;
use crate::store::{Object, ObjectId, Store, types};
use crate::table::{TableName, table};
use crate::text::{ParagraphWriter, Storage, inlines};

const TITLE_PLACEHOLDER: u64 = 5;
const NOTE: u64 = 27;
const PLACEHOLDER_STORAGE_DEPTH: usize = 2;

#[derive(Debug, Clone, Copy)]
pub(crate) struct SlideFile<'a> {
    pub(crate) file: usize,
    pub(crate) name: &'a str,
}

fn file_number(name: &str) -> u64 {
    const UNITS_PER_BYTE: u64 = 20;
    let has_fuel = proceed(name.len() as u64 * UNITS_PER_BYTE);
    name.rsplit('-')
        .next()
        .filter(|_| has_fuel)
        .and_then(|last| last.strip_suffix(".iwa"))
        .and_then(parse_number)
        .unwrap_or(0)
}

/// `files` are in the order of their names.
fn order(store: &Store, files: &[SlideFile<'_>]) -> Vec<usize> {
    const UNITS_PER_COMPARISON: u64 = 40;
    let mut rank = BTreeMap::new();
    for (node, _) in store.of_type(types::KN_SLIDE_NODE) {
        let slide = fueled(store.refs(node)).find_map(|id| {
            store
                .get(*id)
                .filter(|object| object.kind == types::KN_SLIDE)
                .map(|object| object.file)
        });
        if let Some(file) = slide {
            let next = rank.len();
            rank.entry(file).or_insert(next);
        }
    }
    let place = |slide: &SlideFile<'_>| {
        let rank = rank.get(&slide.file).copied().unwrap_or(usize::MAX);
        (rank, file_number(slide.name), slide.file)
    };
    let mut places: Vec<(usize, u64, usize)> = fueled(files).map(place).collect();
    sort_by(&mut places, UNITS_PER_COMPARISON, Ord::cmp);
    places.into_iter().map(|(_, _, file)| file).collect()
}

#[derive(Default)]
struct Slide<'s> {
    title: Vec<Storage<'s>>,
    body: Vec<Storage<'s>>,
    notes: Vec<Storage<'s>>,
}

impl<'s> Slide<'s> {
    fn read(store: &'s Store, file: usize) -> Result<Kept<Self>, Failure> {
        const UNITS_PER_ID: usize = 8;
        let in_file = |object: &Object| object.file == file;
        let slide = store
            .in_file(file, types::KN_SLIDE)
            .next()
            .map(|(_, slide)| slide.payload());
        let part = |field: u64| -> Result<Vec<ObjectId>, Failure> {
            Ok(
                match slide
                    .as_ref()
                    .map(|slide| slide.reference(field))
                    .transpose()?
                    .flatten()
                {
                    Some(start) => store.reach(
                        &[start],
                        types::TSWP_STORAGE,
                        PLACEHOLDER_STORAGE_DEPTH,
                        in_file,
                    ),
                    None => Vec::new(),
                },
            )
        };
        let title = part(TITLE_PLACEHOLDER)?;
        let notes = part(NOTE)?;
        let mut parts = Kept::new(Slide::default());
        for (id, object) in store.in_file(file, types::TSWP_STORAGE) {
            check_fuel(((title.len() + notes.len()) * UNITS_PER_ID) as u64)?;
            let storage = Storage::read(object.payload())?;
            let part = if title.contains(&id) {
                &mut parts.title
            } else if notes.contains(&id) {
                &mut parts.notes
            } else {
                &mut parts.body
            };
            push(part, storage)?;
        }
        Ok(parts)
    }

    fn title(&self) -> String {
        let mut title = String::new();
        for (index, storage) in self.title.iter().enumerate() {
            if index > 0 {
                title.push(' ');
            }
            storage.push_plain(&mut title);
        }
        title
    }

    fn units_to_release(&self) -> u64 {
        const UNITS_PER_STORAGE: usize = 600;
        let storages = self.title.len() + self.body.len() + self.notes.len();
        (storages * UNITS_PER_STORAGE) as u64
    }
}

fn paragraphs(doc: &mut DocumentWriter<'_>, storages: &[Storage<'_>]) -> Result<(), Failure> {
    let mut writer = ParagraphWriter {
        doc,
        heading_level_of: |_| Ok(None),
        attachment_block_of: |_| Ok(None),
    };
    for storage in storages {
        writer.write(storage)?;
    }
    Ok(())
}

pub(crate) fn write(
    doc: &mut DocumentWriter<'_>,
    store: &Store,
    files: &[SlideFile<'_>],
) -> Result<(), Failure> {
    for (index, file) in order(store, files).into_iter().enumerate() {
        check_fuel(0)?;
        let number = index + 1;
        let slide = Slide::read(store, file)?;
        let title = inlines(&slide.title())?;
        let attr = Attr::new(format!("slide-{number}"), Vec::new(), Vec::new());
        if title.is_empty() {
            let title = inlines(&format!("Slide {number}"))?;
            doc.placeholder(Block::header(1, attr, title))?;
        } else {
            doc.block(Block::header(1, attr, title))?;
        }
        paragraphs(doc, &slide.body)?;
        for (id, _) in store.in_file(file, types::TST_TABLE_MODEL) {
            if let Some(block) = table(store, id, TableName::Hidden)? {
                doc.block(block)?;
            }
        }
        if slide.notes.iter().any(Storage::has_text) {
            doc.open_div(&Attr::new("", vec!["notes".into()], Vec::new()))?;
            paragraphs(doc, &slide.notes)?;
            doc.close_div()?;
        }
        let units = slide.units_to_release();
        release(slide, units);
    }
    Ok(())
}
