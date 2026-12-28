//! Writes flashcards as an Anki package. The package has the collection
//! format 11, which each version of Anki since 2.0 reads.

use std::collections::{BTreeMap, BTreeSet};

use weavon_archive::media::sha1_hex;
use weavon_archive::zip::ArchiveWriter;
use weavon_ast::json::write_escaped_str;
use weavon_plugin_sdk::Failure;

use crate::MAX_NOTES;
use crate::anki::field::{cloze_numbers, plain};
use crate::sqlite::{Put, Writer};

const BASIC: i64 = 1_766_361_600_001;
const CLOZE: i64 = 1_766_361_600_002;
const MAX_TIME: i64 = 253_402_300_799;
const MAX_CLOZE: u32 = 499;

/// The update number of a row that no server has.
const CHANGED: Put<'static> = Put::Int(-1);

const CSS: &str = ".card { font-family: arial; font-size: 20px; text-align: center; } .cloze { font-weight: bold; color: blue; }";
const CONF: &str = r#"{"nextPos":1,"estTimes":true,"activeDecks":[1],"sortType":"noteFld","timeLim":0,"sortBackwards":false,"addToCur":true,"curDeck":1,"newBury":true,"newSpread":0,"dueCounts":true,"curModel":null,"collapseTime":1200}"#;
const DECK_CONF: &str = r#"{"1":{"id":1,"name":"Default","mod":0,"usn":0,"maxTaken":60,"autoplay":true,"timer":0,"replayq":true,"dyn":false,"new":{"bury":false,"delays":[1,10],"initialFactor":2500,"ints":[1,4,7],"order":1,"perDay":20,"separate":true},"rev":{"bury":false,"ease4":1.3,"fuzz":0.05,"ivlFct":1,"maxIvl":36500,"minSpace":1,"perDay":200},"lapse":{"delays":[10],"leechAction":0,"leechFails":8,"minInt":1,"mult":0}}}"#;

const COL: &str = "CREATE TABLE col (id integer primary key, crt integer not null, mod integer not null, scm integer not null, ver integer not null, dty integer not null, usn integer not null, ls integer not null, conf text not null, models text not null, decks text not null, dconf text not null, tags text not null)";
const NOTES: &str = "CREATE TABLE notes (id integer primary key, guid text not null, mid integer not null, mod integer not null, usn integer not null, tags text not null, flds text not null, sfld integer not null, csum integer not null, flags integer not null, data text not null)";
const CARDS: &str = "CREATE TABLE cards (id integer primary key, nid integer not null, did integer not null, ord integer not null, mod integer not null, usn integer not null, type integer not null, queue integer not null, due integer not null, ivl integer not null, factor integer not null, reps integer not null, lapses integer not null, left integer not null, odue integer not null, odid integer not null, flags integer not null, data text not null)";
const REVLOG: &str = "CREATE TABLE revlog (id integer primary key, cid integer not null, usn integer not null, ease integer not null, ivl integer not null, lastIvl integer not null, factor integer not null, time integer not null, type integer not null)";
const GRAVES: &str =
    "CREATE TABLE graves (usn integer not null, oid integer not null, type integer not null)";

/// A deck of flashcards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deck {
    /// The name. `Biology::Cells` is the deck `Cells` in the deck `Biology`.
    pub name: String,
    /// The flashcards.
    pub cards: Vec<Card>,
}

/// One flashcard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// The two sides.
    pub content: Content,
    /// The tags. Each white space character of a tag becomes `_`.
    pub tags: Vec<String>,
}

/// The two sides of a flashcard, in HTML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// A question and its answer.
    Basic {
        /// The question.
        front: String,
        /// The answer.
        back: String,
    },
    /// A text with gaps. Anki makes one card for each number of a gap.
    Cloze {
        /// The text, for example `The capital is {{c1::Paris}}`.
        text: String,
        /// The text that only the answer shows.
        extra: String,
    },
}

/// A file that the flashcards show, for example an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Media {
    /// The file name that the HTML of the flashcards uses.
    pub name: String,
    /// The content of the file.
    pub bytes: Vec<u8>,
}

impl Content {
    fn note_type(&self) -> i64 {
        match self {
            Content::Basic { .. } => BASIC,
            Content::Cloze { .. } => CLOZE,
        }
    }

    fn fields(&self) -> [&str; 2] {
        match self {
            Content::Basic { front, back } => [front, back],
            Content::Cloze { text, extra } => [text, extra],
        }
    }

    /// The numbers of the card templates that make a card, from 0.
    fn templates(&self) -> Result<BTreeSet<i64>, Failure> {
        match self {
            Content::Basic { .. } => Ok(BTreeSet::from([0])),
            Content::Cloze { text, .. } => {
                let numbers = cloze_numbers(text).ok_or(Failure::Malformed)?;
                let is_valid = |number: &u32| (1..=MAX_CLOZE).contains(number);
                if numbers.is_empty() || !numbers.iter().all(is_valid) {
                    return Err(Failure::Malformed);
                }
                Ok(numbers
                    .into_iter()
                    .map(|number| i64::from(number) - 1)
                    .collect())
            }
        }
    }
}

fn hash(text: &str, digits: usize) -> i64 {
    let hex = sha1_hex(text.as_bytes());
    let hex = hex.get(..digits).unwrap_or_default();
    i64::from_str_radix(hex, 16).unwrap_or_default()
}

fn json_text(text: &str) -> String {
    let mut json = String::new();
    write_escaped_str(&mut json, text);
    json
}

fn json_object(entries: impl Iterator<Item = (String, String)>) -> String {
    let entries: Vec<String> = entries
        .map(|(key, value)| format!("\"{key}\":{value}"))
        .collect();
    format!("{{{}}}", entries.join(","))
}

fn models(modified: i64) -> String {
    let model = |id: i64, name: &str, kind: u8, fields: [&str; 2], front: &str, back: &str| {
        let field = |(at, name): (usize, &str)| {
            format!(
                r#"{{"name":"{name}","ord":{at},"sticky":false,"rtl":false,"font":"Arial","size":20,"media":[]}}"#
            )
        };
        let fields = [(0, fields[0]), (1, fields[1])].map(field).join(",");
        let (front, back, css) = (json_text(front), json_text(back), json_text(CSS));
        let json = format!(
            r#"{{"id":{id},"name":"{name}","type":{kind},"mod":{modified},"usn":-1,"sortf":0,"did":1,"flds":[{fields}],"tmpls":[{{"name":"Card 1","ord":0,"qfmt":{front},"afmt":{back},"bqfmt":"","bafmt":"","did":null}}],"css":{css},"latexPre":"\\documentclass[12pt]{{article}}\n\\usepackage{{amssymb,amsmath}}\n\\begin{{document}}\n","latexPost":"\\end{{document}}","req":[[0,"any",[0]]],"tags":[],"vers":[]}}"#
        );
        (id.to_string(), json)
    };
    json_object(
        [
            model(
                BASIC,
                "Weavon Basic",
                0,
                ["Front", "Back"],
                "{{Front}}",
                "{{FrontSide}}<hr id=answer>{{Back}}",
            ),
            model(
                CLOZE,
                "Weavon Cloze",
                1,
                ["Text", "Extra"],
                "{{cloze:Text}}",
                "{{cloze:Text}}<br>{{Extra}}",
            ),
        ]
        .into_iter(),
    )
}

struct NoteRow {
    guid: String,
    note_type: i64,
    tags: String,
    fields: String,
    sort: String,
    checksum: i64,
}

impl NoteRow {
    fn values(&self, modified: i64) -> Vec<Put<'_>> {
        // The column has the type integer, so a number in it is an integer.
        let number: Option<i64> = self.sort.parse().ok();
        let number = number.filter(|number| number.to_string() == self.sort);
        vec![
            Put::Null,
            Put::Text(&self.guid),
            Put::Int(self.note_type),
            Put::Int(modified),
            CHANGED,
            Put::Text(&self.tags),
            Put::Text(&self.fields),
            number.map_or(Put::Text(&self.sort), Put::Int),
            Put::Int(self.checksum),
            Put::Int(0),
            Put::Text(""),
        ]
    }
}

struct CardRow {
    note: i64,
    deck: i64,
    template: i64,
}

/// Writes `decks` as an Anki package.
///
/// `modified` is the time of the package in seconds since 1970. Anki updates
/// a card that it has when the new package has the same deck name and first
/// field, and a later time.
///
/// # Errors
///
/// [`Failure::Malformed`] for a cloze text with no gap or with a gap number
/// that is not from 1 to 499, or for a time after the year 9999, and [`Failure::Limit`] for more than
/// [`MAX_NOTES`] flashcards or a package that is too large.
pub fn write(decks: &[Deck], media: &[Media], modified: i64) -> Result<Vec<u8>, Failure> {
    if !(0..=MAX_TIME).contains(&modified) {
        return Err(Failure::Malformed);
    }
    let first_id = modified * 1_000 + 1;
    let mut deck_names = BTreeMap::from([(1, "Default")]);
    let mut notes = Vec::new();
    let mut cards = Vec::new();
    let mut guids = BTreeSet::new();
    for deck in decks {
        // An identifier of Anki has 13 digits.
        let deck_id = 1_000_000_000_000 + hash(&deck.name, 10);
        deck_names.insert(deck_id, &deck.name);
        for card in &deck.cards {
            if notes.len() == MAX_NOTES {
                return Err(Failure::Limit);
            }
            let fields = card
                .content
                .fields()
                .map(|field| field.replace('\u{1F}', " "));
            let note_type = card.content.note_type();
            let key = format!("{}\u{1F}{note_type}\u{1F}{}", deck.name, fields[0]);
            let mut guid = sha1_hex(key.as_bytes());
            while !guids.insert(guid.clone()) {
                guid = sha1_hex(guid.as_bytes());
            }
            let note = first_id + notes.len() as i64;
            for template in card.content.templates()? {
                cards.push(CardRow {
                    note,
                    deck: deck_id,
                    template,
                });
            }
            let tags = card
                .tags
                .iter()
                .map(|tag| tag.replace(char::is_whitespace, "_"));
            let sort = plain(&fields[0]);
            notes.push(NoteRow {
                guid,
                note_type,
                tags: tags.map(|tag| format!(" {tag}")).collect::<String>() + " ",
                checksum: hash(&sort, 8),
                sort,
                fields: fields.join("\u{1F}"),
            });
        }
    }

    let deck_json = |(id, name): (&i64, &&str)| {
        let name = json_text(name);
        let json = format!(
            r#"{{"id":{id},"name":{name},"mod":{modified},"usn":-1,"lrnToday":[0,0],"revToday":[0,0],"newToday":[0,0],"timeToday":[0,0],"collapsed":false,"desc":"","dyn":0,"conf":1,"extendNew":0,"extendRev":0}}"#
        );
        (id.to_string(), json)
    };
    let deck_json = json_object(deck_names.iter().map(deck_json));
    let models = models(modified);
    let mut db = Writer::new();
    let (time, zero, id) = (Put::Int(modified), Put::Int(0), Put::Null);
    let collection = vec![
        id,
        time,
        Put::Int(first_id),
        Put::Int(first_id),
        Put::Int(11),
        zero,
        zero,
        zero,
        Put::Text(CONF),
        Put::Text(&models),
        Put::Text(&deck_json),
        Put::Text(DECK_CONF),
        Put::Text("{}"),
    ];
    db.table("col", COL, [(1, collection)])?;
    let note_rows = notes.iter().zip(first_id..);
    let note_rows = note_rows.map(|(note, id)| (id, note.values(modified)));
    db.table("notes", NOTES, note_rows)?;
    let card_row = |(row, at): (&CardRow, i64)| {
        let mut values = vec![
            id,
            Put::Int(row.note),
            Put::Int(row.deck),
            Put::Int(row.template),
            time,
            CHANGED,
            zero,
            zero,
            Put::Int(at + 1),
        ];
        values.resize(17, zero);
        values.push(Put::Text(""));
        (first_id + at, values)
    };
    db.table("cards", CARDS, cards.iter().zip(0..).map(card_row))?;
    db.table("revlog", REVLOG, [])?;
    db.table("graves", GRAVES, [])?;

    let names = media.iter().enumerate();
    let names = names.map(|(at, media)| (at.to_string(), json_text(&media.name)));
    let names = json_object(names);
    let mut archive = ArchiveWriter::new();
    let mut add = |name: &str, bytes: &[u8]| {
        archive
            .write_deflated(name, bytes)
            .map_err(|_| Failure::Limit)
    };
    add("collection.anki2", &db.finish())?;
    add("media", names.as_bytes())?;
    for (at, media) in media.iter().enumerate() {
        add(&at.to_string(), &media.bytes)?;
    }
    archive.finish().map_err(|_| Failure::Limit)
}
