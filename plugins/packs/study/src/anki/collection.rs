use std::collections::BTreeMap;

use weavon_ast::json::{JsonValue, parse_value};
use weavon_plugin_kit::work::Work;
use weavon_plugin_sdk::Failure;

use crate::sqlite::Database;

type Result<T> = std::result::Result<T, Failure>;

const MAX_JSON_DEPTH: usize = 32;

/// The mark between the names of a deck and the deck in it. An old
/// collection has two colons.
const DECK_MARK: char = '\u{1F}';
const FIELD_MARK: char = '\u{1F}';

/// The measured fuel to keep a card, and to put it in the order of the notes.
const UNITS_PER_CARD: u64 = 800;
const UNITS_PER_SORTED_CARD: u64 = 1_100;
/// The fuel of the rows of a usual note and of its card. A note with a card and
/// a text gives this fuel back, because it writes output. The number of these
/// notes has a cap, because an error can come after them.
const UNITS_PER_USUAL_NOTE: u64 = 3_500;
const MAX_USUAL_NOTES: usize = 2_000;
/// The measured fuel to keep a note type, a field name, or a deck.
const UNITS_PER_NAME: u64 = 2_200;
/// The measured fuel of a deck in a different deck, with its heading.
const UNITS_PER_DECK_PART: u64 = 2_600;
/// The measured fuel to read JSON, for each byte of a text, each value or
/// escaped character, and each note type or deck.
const UNITS_PER_JSON_BYTE: u64 = 10;
const UNITS_PER_JSON_VALUE: u64 = 320;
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
}

impl Note {
    pub(crate) fn fields(&self) -> impl Iterator<Item = &str> {
        self.fields.split(FIELD_MARK)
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
    pub(crate) fn read(db: &Database<'_>, work: &Work) -> Result<Self> {
        let (note_types, names) = match db.table("notetypes")? {
            Some(_) => (note_types(db, work)?, deck_names(db, work)?),
            None => settings(db, work)?,
        };
        let parts = names.values().map(Vec::len).sum();
        work.spend(parts, UNITS_PER_DECK_PART)?;
        let mut cards = first_cards(db, work)?.into_iter().peekable();
        let table = db.table("notes")?.ok_or(Failure::Malformed)?;
        let [id, note_type, tags, fields] =
            ["id", "mid", "tags", "flds"].map(|name| table.column(name));
        let (id, note_type, tags, fields) = (id?, note_type?, tags?, fields?);
        let mut notes: BTreeMap<Option<i64>, Vec<Note>> = BTreeMap::new();
        let mut usual_notes = 0;
        db.rows(&table, &mut |row| {
            let id = row.int(id).ok_or(Failure::Malformed)?;
            while cards.next_if(|card| card.note < id).is_some() {}
            let deck = cards.peek().filter(|card| card.note == id);
            let deck = deck.map(|card| card.deck);
            let fields = row.text(fields)?.ok_or(Failure::Malformed)?;
            let has_text = !fields.starts_with(FIELD_MARK) && !fields.is_empty();
            if deck.is_some() && has_text && usual_notes < MAX_USUAL_NOTES {
                usual_notes += 1;
                work.give_back(UNITS_PER_USUAL_NOTE);
            }
            notes.entry(deck).or_default().push(Note {
                note_type: row.int(note_type).ok_or(Failure::Malformed)?,
                fields: fields.into_owned(),
                tags: row.text(tags)?.unwrap_or_default().into_owned(),
            });
            Ok(())
        })?;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Card {
    note: i64,
    order: i64,
    deck: i64,
}

fn first_cards(db: &Database<'_>, work: &Work) -> Result<Vec<Card>> {
    let table = db.table("cards")?.ok_or(Failure::Malformed)?;
    let [note, deck, order, home] = ["nid", "did", "ord", "odid"].map(|name| table.column(name));
    let (note, deck, order, home) = (note?, deck?, order?, home?);
    let mut cards = Vec::new();
    db.rows(&table, &mut |row| {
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
    let is_value = |byte: &u8| matches!(byte, b',' | b'\\');
    let values = text.bytes().filter(is_value).count();
    work.spend(text.len(), UNITS_PER_JSON_BYTE)?;
    work.spend(values, UNITS_PER_JSON_VALUE)?;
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
