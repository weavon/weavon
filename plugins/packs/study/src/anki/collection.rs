use std::collections::BTreeMap;
use std::mem::ManuallyDrop;

use weavon_ast::json::{JsonValue, parse_value};
use weavon_plugin_kit::work::{Work, check_fuel};
use weavon_plugin_sdk::Failure;

use crate::sqlite::{Database, Table};

use super::field::{FIELD_MARK, Marks, Units};
use super::fuel::{Caps, NoteFuel};

type Result<T> = std::result::Result<T, Failure>;

const MAX_JSON_DEPTH: usize = 32;

/// The mark between the names of a deck and the deck in it. An old
/// collection has two colons.
const DECK_MARK: char = '\u{1F}';

/// The measured fuel for one byte of a note with its output. No note needs less.
const UNITS_PER_BYTE: u64 = 60;
/// The measured fuel to keep a card, and to put it in the order of the notes.
pub(super) const UNITS_PER_CARD: u64 = 800;
pub(super) const UNITS_PER_SORTED_CARD: u64 = 1_100;
/// The measured fuel of a field that a note does not have, in a table where a
/// different note has it.
const UNITS_PER_MISSING_FIELD: u64 = 300;
/// The measured fuel to keep a note type, a field name, or a deck.
const UNITS_PER_NAME: u64 = 2_200;
/// The measured fuel of a deck in a different deck, with its heading.
const UNITS_PER_DECK_PART: u64 = 2_600;
/// The measured fuel to read JSON, for each byte of a text, and each note type
/// or deck.
const UNITS_PER_JSON_BYTE: u64 = 45;
const UNITS_PER_JSON_ENTRY: u64 = 2_500;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NoteType {
    pub(crate) name: String,
    pub(crate) fields: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Note {
    pub(crate) note_type: i64,
    fields: String,
    /// The tags with white space between them.
    pub(crate) tags: String,
    marks: Marks,
    /// The fuel to write the texts.
    pub(crate) units: u64,
}

impl Note {
    /// The fields, and whether each field can have a mark. A field with no mark has
    /// only words.
    pub(crate) fn fields(&self) -> impl Iterator<Item = (&str, bool)> {
        let fields = self.fields.split(FIELD_MARK).enumerate();
        fields.map(|(at, field)| (field, self.marks.has(at)))
    }

    /// The tags, and whether they can have a mark.
    pub(crate) fn tags(&self) -> (&str, bool) {
        (&self.tags, self.marks.in_tags)
    }

    pub(crate) fn has_tags(&self) -> bool {
        !self.tags.trim().is_empty()
    }
}

pub(crate) type DeckPath = Vec<String>;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Collection {
    pub(crate) note_types: BTreeMap<i64, NoteType>,
    pub(crate) decks: BTreeMap<DeckPath, Vec<Note>>,
}

fn deck_path(name: &str) -> DeckPath {
    let names = name.split(DECK_MARK).flat_map(|name| name.split("::"));
    names.map(str::to_owned).collect()
}

impl Collection {
    pub(crate) fn read(db: &Database<'_>, work: &Work, caps: Caps) -> Result<Self> {
        let (note_types, names) = match db.table("notetypes")? {
            Some(_) => (note_types(db, work)?, deck_names(db, work)?),
            None => settings(db, work)?,
        };
        let parts = names.values().map(Vec::len).sum();
        work.spend(parts, UNITS_PER_DECK_PART)?;
        let table = db.table("notes")?.ok_or(Failure::Malformed)?;
        let cards = db.table("cards")?.ok_or(Failure::Malformed)?;
        let mut fuel = NoteFuel::new(work, caps, db.count(&table)?, db.count(&cards)?);
        let all = ManuallyDrop::new(notes(db, &table, &mut fuel)?);
        let cards = first_cards(db, &cards, work)?;
        fuel.end()?;
        let mut cards = cards.into_iter().peekable();
        let mut notes: BTreeMap<Option<i64>, Vec<Note>> = BTreeMap::new();
        for (id, note) in ManuallyDrop::into_inner(all) {
            while cards.next_if(|card| card.note < id).is_some() {}
            let deck = cards.peek().filter(|card| card.note == id);
            notes
                .entry(deck.map(|card| card.deck))
                .or_default()
                .push(note);
        }
        let mut decks: BTreeMap<DeckPath, Vec<Note>> = BTreeMap::new();
        for (deck, notes) in notes {
            let path = deck.and_then(|deck| names.get(&deck)).cloned();
            decks
                .entry(path.unwrap_or_default())
                .or_default()
                .extend(notes);
        }
        Ok(Collection { note_types, decks })
    }
}

/// The size of one table with all the notes of a note type. Each deck has its own
/// table, so the output can have fewer missing fields.
#[derive(Default)]
struct Size {
    notes: usize,
    fields: usize,
    most_fields: usize,
}

impl Size {
    fn missing_fields(&self) -> usize {
        self.notes * self.most_fields - self.fields
    }

    /// Adds a note with `fields`. Gives the missing fields that the note adds.
    fn add(&mut self, fields: usize) -> usize {
        let missing = self.missing_fields();
        self.notes += 1;
        self.fields += fields;
        self.most_fields = self.most_fields.max(fields);
        self.missing_fields() - missing
    }
}

/// Reads the notes with their numbers, in the order of the table.
fn notes(db: &Database<'_>, table: &Table, fuel: &mut NoteFuel<'_>) -> Result<Vec<(i64, Note)>> {
    let [id, note_type, tags, fields] =
        ["id", "mid", "tags", "flds"].map(|name| table.column(name));
    let (id, note_type, tags, fields) = (id?, note_type?, tags?, fields?);
    // After a failure the run ends, so it uses no fuel to release the notes.
    let mut notes = ManuallyDrop::new(Vec::new());
    let mut types: BTreeMap<i64, Size> = BTreeMap::new();
    db.rows(table, &mut |row| {
        let fields = row.text(fields)?.ok_or(Failure::Malformed)?;
        let tags = row.text(tags)?.unwrap_or_default();
        check_fuel((fields.len() + tags.len()) as u64 * UNITS_PER_BYTE)?;
        let mut units = Units::default();
        units.add(&fields, fuel.max_note());
        if !tags.is_empty() {
            units.add_tags(&tags, fuel.max_note());
        }
        fuel.note(&units)?;
        let note = Note {
            note_type: row.int(note_type).ok_or(Failure::Malformed)?,
            fields: fields.into_owned(),
            tags: tags.into_owned(),
            marks: units.marks,
            units: units.total(),
        };
        let missing = types.entry(note.note_type).or_default().add(units.fields);
        fuel.unusual(missing, UNITS_PER_MISSING_FIELD)?;
        notes.push((row.int(id).ok_or(Failure::Malformed)?, note));
        Ok(())
    })?;
    Ok(ManuallyDrop::into_inner(notes))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Card {
    note: i64,
    order: i64,
    deck: i64,
}

fn first_cards(db: &Database<'_>, table: &Table, work: &Work) -> Result<Vec<Card>> {
    let [note, deck, order, home] = ["nid", "did", "ord", "odid"].map(|name| table.column(name));
    let (note, deck, order, home) = (note?, deck?, order?, home?);
    let mut cards = Vec::new();
    db.rows(table, &mut |row| {
        work.spend(1, UNITS_PER_CARD)?;
        // A card in a filtered deck goes back to its home deck.
        let home = row.int(home).filter(|&home| home != 0);
        if let (Some(note), Some(deck)) = (row.int(note), home.or(row.int(deck))) {
            let order = row.int(order).unwrap_or(i64::MAX);
            cards.push(Card { note, order, deck });
        }
        Ok(())
    })?;
    if !cards.is_sorted() {
        work.spend(cards.len(), UNITS_PER_SORTED_CARD)?;
        cards.sort_unstable();
    }
    cards.dedup_by_key(|card| card.note);
    Ok(cards)
}

type Settings = (BTreeMap<i64, NoteType>, BTreeMap<i64, DeckPath>);

/// Reads the note types and the decks of an old collection, which are JSON
/// text in the one row of the table `col`.
fn settings(db: &Database<'_>, work: &Work) -> Result<Settings> {
    let table = db.table("col")?.ok_or(Failure::Malformed)?;
    let (models, decks) = (table.column("models")?, table.column("decks")?);
    let mut settings = None;
    db.rows(&table, &mut |row| {
        let text = |column| row.text(column)?.ok_or(Failure::Malformed);
        let note_types = json_note_types(&text(models)?, work)?;
        settings = Some((note_types, json_decks(&text(decks)?, work)?));
        Ok(())
    })?;
    settings.ok_or(Failure::Malformed)
}

fn json_entries<T>(
    text: &str,
    work: &Work,
    read: impl Fn(&JsonValue<'_>) -> Option<T>,
) -> Result<BTreeMap<i64, T>> {
    let marks = text.bytes().map(|byte| match byte {
        b'\\' => 400,
        b',' | b'{' | b'[' => 240,
        b'"' | b':' => 130,
        _ => 0,
    });
    let units = marks.sum::<u64>() + text.len() as u64 * UNITS_PER_JSON_BYTE;
    work.spend(1, units)?;
    let tape = parse_value(text, MAX_JSON_DEPTH).map_err(|_| Failure::Malformed)?;
    work.spend(tape.root().entries().count(), UNITS_PER_JSON_ENTRY)?;
    let entries = tape.root().entries();
    let entry = |(key, value): (&str, JsonValue<'_>)| Some((key.parse().ok()?, read(&value)?));
    let entries: Option<BTreeMap<i64, T>> = entries.map(entry).collect();
    entries.ok_or(Failure::Malformed)
}

fn name(value: &JsonValue<'_>) -> Option<String> {
    Some(value.lookup("name")?.as_str()?.to_owned())
}

fn json_note_types(text: &str, work: &Work) -> Result<BTreeMap<i64, NoteType>> {
    json_entries(text, work, |value| {
        let fields = value.lookup("flds")?;
        Some(NoteType {
            name: name(value)?,
            fields: fields
                .items()
                .map(|field| name(&field))
                .collect::<Option<_>>()?,
        })
    })
}

fn json_decks(text: &str, work: &Work) -> Result<BTreeMap<i64, DeckPath>> {
    json_entries(text, work, |value| name(value).map(|name| deck_path(&name)))
}

fn note_types(db: &Database<'_>, work: &Work) -> Result<BTreeMap<i64, NoteType>> {
    let mut types = BTreeMap::new();
    let table = db.table("notetypes")?.ok_or(Failure::Malformed)?;
    let (id, name) = (table.column("id")?, table.column("name")?);
    db.rows(&table, &mut |row| {
        work.spend(1, UNITS_PER_NAME)?;
        let note_type = NoteType {
            name: row.text(name)?.unwrap_or_default().into_owned(),
            fields: Vec::new(),
        };
        types.insert(row.int(id).ok_or(Failure::Malformed)?, note_type);
        Ok(())
    })?;
    // The key of this table is the note type and then the order.
    let table = db.table("fields")?.ok_or(Failure::Malformed)?;
    let (id, name) = (table.column("ntid")?, table.column("name")?);
    db.rows(&table, &mut |row| {
        work.spend(1, UNITS_PER_NAME)?;
        let note_type = row.int(id).and_then(|id| types.get_mut(&id));
        if let Some(note_type) = note_type {
            let name = row.text(name)?.unwrap_or_default();
            note_type.fields.push(name.into_owned());
        }
        Ok(())
    })?;
    Ok(types)
}

fn deck_names(db: &Database<'_>, work: &Work) -> Result<BTreeMap<i64, DeckPath>> {
    let table = db.table("decks")?.ok_or(Failure::Malformed)?;
    let (id, name) = (table.column("id")?, table.column("name")?);
    let mut names = BTreeMap::new();
    db.rows(&table, &mut |row| {
        let path = deck_path(&row.text(name)?.unwrap_or_default());
        work.spend(1, UNITS_PER_NAME)?;
        names.insert(row.int(id).ok_or(Failure::Malformed)?, path);
        Ok(())
    })?;
    Ok(names)
}
