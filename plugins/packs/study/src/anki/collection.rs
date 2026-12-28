use std::borrow::Cow;
use std::collections::BTreeMap;

use weavon_plugin_kit::doc::copy;
use weavon_plugin_kit::json::{self, JsonValue};
use weavon_plugin_kit::text::{parse_number, split};
use weavon_plugin_kit::work::{Kept, Work, append, check_fuel, collect, push};
use weavon_plugin_sdk::{Failure, fueled};

use crate::sqlite::{Database, Table};

use super::field::{FIELD_MARK, Marks, Units};
use super::fuel::{Caps, NoteFuel};

type Result<T> = std::result::Result<T, Failure>;

/// The mark between the names of a deck and the deck in it. An old
/// collection has two colons.
const DECK_MARK: &str = "\u{1F}";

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
/// The measured fuel to keep a note type or a deck of a JSON text.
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
    /// Asks the host for the fuel to find each field and each tag.
    pub(crate) fn check_search(&self) -> Result<()> {
        const UNITS_PER_BYTE: u64 = 40;
        check_fuel((self.fields.len() + self.tags.len()) as u64 * UNITS_PER_BYTE)
    }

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

fn deck_path(name: &str) -> Result<DeckPath> {
    let names = split(name, DECK_MARK).flat_map(|name| split(name, "::"));
    collect(names.map(|name| Ok(copy(name))))
}

impl Collection {
    pub(crate) fn read(db: &Database<'_>, work: &Work, caps: Caps) -> Result<Self> {
        let (note_types, mut names) = match db.table("notetypes")? {
            Some(_) => (note_types(db, work)?, deck_names(db, work)?),
            None => settings(db, work)?,
        };
        let parts = names.values().map(Vec::len).sum();
        work.spend(parts, UNITS_PER_DECK_PART)?;
        let table = db.table("notes")?.ok_or(Failure::Malformed)?;
        let cards = db.table("cards")?.ok_or(Failure::Malformed)?;
        let mut fuel = NoteFuel::new(work, caps, db.count(&table)?, db.count(&cards)?);
        let all = notes(db, &table, &mut fuel)?;
        let cards = first_cards(db, &cards, work)?;
        fuel.end()?;
        let mut cards = cards.into_iter().peekable();
        let mut notes: Kept<BTreeMap<Option<i64>, Vec<Note>>> = Kept::default();
        for (id, note) in fueled(Kept::into_inner(all)) {
            while cards.next_if(|card| card.note < id).is_some() {}
            let deck = cards.peek().filter(|card| card.note == id);
            push(notes.entry(deck.map(|card| card.deck)).or_default(), note)?;
        }
        let mut decks: Kept<BTreeMap<DeckPath, Vec<Note>>> = Kept::default();
        for (deck, notes) in fueled(Kept::into_inner(notes)) {
            let path = deck.and_then(|deck| names.remove(&deck));
            append(decks.entry(path.unwrap_or_default()).or_default(), notes)?;
        }
        Ok(Collection {
            note_types: Kept::into_inner(note_types),
            decks: Kept::into_inner(decks),
        })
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

/// The text of a row, which can be most of the file.
fn owned(text: Cow<'_, str>) -> String {
    match text {
        Cow::Borrowed(text) => copy(text),
        Cow::Owned(text) => text,
    }
}

/// Reads the notes with their numbers, in the order of the table.
fn notes(
    db: &Database<'_>,
    table: &Table,
    fuel: &mut NoteFuel<'_>,
) -> Result<Kept<Vec<(i64, Note)>>> {
    let [id, note_type, tags, fields] =
        ["id", "mid", "tags", "flds"].map(|name| table.column(name));
    let (id, note_type, tags, fields) = (id?, note_type?, tags?, fields?);
    let mut notes = Kept::new(Vec::new());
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
            fields: owned(fields),
            tags: owned(tags),
            marks: units.marks,
            units: units.total(),
        };
        let missing = types.entry(note.note_type).or_default().add(units.fields);
        fuel.unusual(missing, UNITS_PER_MISSING_FIELD)?;
        push(&mut notes, (row.int(id).ok_or(Failure::Malformed)?, note))
    })?;
    Ok(notes)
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
            push(&mut cards, Card { note, order, deck })?;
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

/// The entries of a table with their numbers. After a failure the run ends, so it uses no
/// fuel to release them.
type Numbered<T> = Kept<BTreeMap<i64, T>>;

type Settings = (Numbered<NoteType>, Numbered<DeckPath>);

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
    read: impl Fn(&JsonValue<'_>) -> Result<T>,
) -> Result<Numbered<T>> {
    json::read_with(work, text.as_bytes(), text.len(), |root| {
        work.spend(root.len(), UNITS_PER_JSON_ENTRY)?;
        let mut all = Kept::new(BTreeMap::new());
        for (key, value) in root.entries() {
            let id = parse_number(key).ok_or(Failure::Malformed)?;
            all.insert(id, read(&value)?);
        }
        Ok(all)
    })
}

fn name(value: &JsonValue<'_>) -> Result<String> {
    let name = value.lookup("name").and_then(|name| name.as_str());
    name.map(copy).ok_or(Failure::Malformed)
}

fn json_note_types(text: &str, work: &Work) -> Result<Numbered<NoteType>> {
    json_entries(text, work, |value| {
        let fields = value.lookup("flds").ok_or(Failure::Malformed)?;
        Ok(NoteType {
            name: name(value)?,
            fields: collect(fields.items().map(|field| name(&field)))?,
        })
    })
}

fn json_decks(text: &str, work: &Work) -> Result<Numbered<DeckPath>> {
    json_entries(text, work, |value| deck_path(&name(value)?))
}

fn note_types(db: &Database<'_>, work: &Work) -> Result<Numbered<NoteType>> {
    let mut types = Kept::new(BTreeMap::new());
    let table = db.table("notetypes")?.ok_or(Failure::Malformed)?;
    let (id, name) = (table.column("id")?, table.column("name")?);
    db.rows(&table, &mut |row| {
        work.spend(1, UNITS_PER_NAME)?;
        let note_type = NoteType {
            name: owned(row.text(name)?.unwrap_or_default()),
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
            push(&mut note_type.fields, owned(name))?;
        }
        Ok(())
    })?;
    Ok(types)
}

fn deck_names(db: &Database<'_>, work: &Work) -> Result<Numbered<DeckPath>> {
    let table = db.table("decks")?.ok_or(Failure::Malformed)?;
    let (id, name) = (table.column("id")?, table.column("name")?);
    let mut names = Kept::new(BTreeMap::new());
    db.rows(&table, &mut |row| {
        let path = deck_path(&row.text(name)?.unwrap_or_default())?;
        work.spend(1, UNITS_PER_NAME)?;
        names.insert(row.int(id).ok_or(Failure::Malformed)?, path);
        Ok(())
    })?;
    Ok(names)
}
