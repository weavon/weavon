//! The objects of the object streams (ISO 32000-1, clause 7.5.7).

use std::collections::{HashMap, HashSet};
use weavon_ast::{SortCold as _, slicing::SliceExt as _};

use super::object::{Lexer, Object, REREAD_UNCLOSED, get, whole};
use super::revisions::{Entry, Table};
use super::{Document, Message, Revision, Sink, check, note, object_site, rules};

/// The limit counts an object of an object stream as this many values.
const OBJECT_ITEMS: usize = 4;

/// The most times that the scan goes back to the streams that wait for an
/// object of a different stream.
const MAX_ROUNDS: usize = 32;

/// The most values that the scan follows to see if one stream waits.
const MAX_PARAMETER_VALUES: usize = 256;

/// The entries that a reader needs before it can read an object stream.
const PARAMETERS: [&str; 8] = [
    "Type",
    "Length",
    "Filter",
    "F",
    "DecodeParms",
    "DP",
    "N",
    "First",
];

impl Document<'_> {
    /// Reads the object streams that the table selects, and the last copy of
    /// each object stream in the file. A stream can need an object of a
    /// different one, so it waits for that object.
    #[inline(never)]
    pub(super) fn object_streams(
        &mut self,
        sink: &mut Sink<'_>,
        table: &Table,
        last_copies: Vec<(usize, usize)>,
    ) {
        let listed = table.object_streams();
        let mut waiting = last_copies;
        waiting.extend(&self.order);
        waiting.sort_cold();
        waiting.dedup();
        waiting.retain(|&(_, index)| self.can_be_object_stream(index, table, &listed));
        let candidates = waiting.clone();
        for round in 0..=MAX_ROUNDS {
            let mut later = Vec::new();
            for &(number, index) in &waiting {
                if round < MAX_ROUNDS && self.waits(index, table, &PARAMETERS) {
                    later.push((number, index));
                } else {
                    self.object_stream(sink, index, table, &listed);
                }
            }
            if later.len() == waiting.len()
                && let Some((_, index)) = later.pop()
            {
                self.object_stream(sink, index, table, &listed);
            }
            waiting = later;
        }
        if !table.found && self.has_disputed_copies(&candidates) {
            note(sink, Message::AmbiguousDictionary);
        }
    }

    /// Viewers do not agree about the copy of an object that a later copy
    /// replaces, when that copy is in an object stream or is a parameter of one.
    fn has_disputed_copies(&self, object_streams: &[(usize, usize)]) -> bool {
        let older = self.older.iter().map(|&index| self.revisions.at(index));
        let numbers: HashSet<_> = older.clone().map(|copy| copy.number as usize).collect();
        older.clone().any(|copy| copy.source_stm.is_some())
            || object_streams
                .iter()
                .any(|&(_, index)| self.refers_to(index, &PARAMETERS, |n| numbers.contains(&n)))
    }

    fn can_be_object_stream(&self, index: usize, table: &Table, listed: &HashSet<u32>) -> bool {
        let revision = self.revisions.at(index);
        let Object::Stream(dict, ..) = &revision.object else {
            return false;
        };
        listed.contains(&revision.number)
            || self.name(dict, "Type") == Some("ObjStm")
            || self.waits(index, table, &["Type"])
    }

    fn waits(&self, index: usize, table: &Table, keys: &[&str]) -> bool {
        self.refers_to(index, keys, |number| {
            !self.current.contains_key(&number)
                && (!table.found
                    || table.corrupt
                    || matches!(table.entry(number), Some(Entry::Compressed(_))))
        })
    }

    /// Follows the references in the entries `keys` of a stream. The result is
    /// also `true` when the entries have too many values.
    fn refers_to(&self, index: usize, keys: &[&str], test: impl Fn(usize) -> bool) -> bool {
        let Some(dict) = self.revisions.at(index).object.dict() else {
            return false;
        };
        let mut values: Vec<&Object> = keys.iter().filter_map(|key| get(dict, key)).collect();
        let mut left = MAX_PARAMETER_VALUES;
        while let Some(value) = values.pop() {
            let Some(rest) = left.checked_sub(1) else {
                return true;
            };
            left = rest;
            match value {
                Object::Ref(number) => {
                    let number = *number as usize;
                    if test(number) {
                        return true;
                    }
                    if let Some(&index) = self.current.get(&number) {
                        values.push(&self.revisions.at(index).object);
                    }
                }
                Object::Array(items) => values.extend(items.iter().take(left + 1)),
                Object::Dict(dict) => values.extend(dict.iter().take(left + 1).map(|(_, v)| v)),
                _ => {}
            }
        }
        false
    }

    /// Reads the objects of one object stream. When the table has no entry for
    /// an object, the last copy in the file is current, as in an incremental
    /// update (ISO 32000-1, clause 7.5.6).
    fn object_stream(
        &mut self,
        sink: &mut Sink<'_>,
        index: usize,
        table: &Table,
        listed: &HashSet<u32>,
    ) {
        self.fix_indirect_length(index);
        let Revision {
            number: stm_number,
            offset: position,
            ref object,
            ..
        } = *self.revisions.at(index);
        let Some(dict) = object.dict() else { return };
        let site = object_site(stm_number);
        let is_object_stream =
            listed.contains(&stm_number) || self.name(dict, "Type") == Some("ObjStm");
        if !is_object_stream {
            if self.waits(index, table, &["Type"]) {
                sink.note(&site, Message::ObjectStreamHeader);
            }
            return;
        }
        let mut damaged = self.waits(index, table, &PARAMETERS);
        let Some(data) = self.stream_data(sink, object, &site) else {
            return;
        };
        let (Some(count), Some(first)) = (self.whole(dict, "N"), self.whole(dict, "First")) else {
            sink.note(&site, Message::ObjectStreamHeader);
            return;
        };
        let mut header = Lexer::new(&data, 0, self.max_depth);
        let mut offsets = HashMap::new();
        let mut repeated = false;
        for _ in 0..count {
            let (Some(number), Some(offset)) = (header.next_float(), header.next_float()) else {
                damaged = true;
                break;
            };
            let (Some(key), Some(offset)) = (whole(number), whole(offset)) else {
                damaged = true;
                continue;
            };
            let Ok(inner) = u32::try_from(key) else {
                damaged = true;
                continue;
            };
            self.room.take(OBJECT_ITEMS);
            if self.room.full {
                break;
            }
            let object = match offsets.get(&offset) {
                None => {
                    offsets.insert(offset, key);
                    let start = first.saturating_add(offset);
                    let mut lexer = self.room.lexer(&data, start, self.max_depth);
                    let object = lexer.object();
                    self.room.settle_read(&lexer, start);
                    damaged |= object.is_none();
                    object
                }
                Some(&same) => {
                    repeated = true;
                    u32::try_from(same)
                        .ok()
                        .filter(|&same| same != inner)
                        .map(Object::Ref)
                }
            };
            let Some(object) = object else { continue };
            let is_listed = table.entry(key) == Some(Entry::Compressed(stm_number));
            let is_newer = self
                .current
                .get(&key)
                .is_none_or(|&index| self.revisions.at(index).offset < position);
            if !is_listed && !is_newer && table.found && !table.corrupt {
                continue;
            }
            let revision = Revision {
                number: inner,
                offset: position,
                source_stm: Some(stm_number),
                object,
            };
            let is_current = table.selects(&revision) && (is_listed || is_newer);
            let index = self.revisions.len();
            self.revisions.push(revision);
            if is_current {
                self.index_object(index);
            } else {
                self.older.push(index);
            }
        }
        self.room.too_deep |= header.too_deep;
        let mut lexer = self.room.lexer(&data, 0, self.max_depth);
        lexer.tokens.open_string = REREAD_UNCLOSED;
        lexer.skip_to_end();
        self.room.settle(&lexer);
        let comments: Vec<_> = lexer.comments.iter().map(|&(_, text)| text).collect();
        let comments = comments.join(&b'\n');
        check(
            sink,
            rules::PDF_COMMENT,
            &site,
            &String::from_utf8_lossy(&comments),
        );
        if damaged {
            sink.note(&site, Message::ObjectStreamHeader);
        }
        if repeated {
            sink.note(&site, Message::ObjectStreamOffset);
        }
    }
}
