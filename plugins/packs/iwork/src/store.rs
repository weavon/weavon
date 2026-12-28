//! A decompressed `.iwa` file is a sequence of records. Each record is a
//! varint length, a `TSP.ArchiveInfo` message of that length, and then the
//! payload of each `TSP.MessageInfo` of the archive info, in order.
//!
//! | Message | Field | Content |
//! | --- | --- | --- |
//! | `ArchiveInfo` | 1 | object identifier |
//! | `ArchiveInfo` | 2 | `MessageInfo`, repeated |
//! | `MessageInfo` | 1 | message type |
//! | `MessageInfo` | 3 | payload length |
//! | `MessageInfo` | 5 | identifiers of the objects that the payload refers to |
//!
//! The first message of a record is the object.

use std::collections::{BTreeSet, VecDeque};

use weavon_plugin_kit::work::{Kept, check_fuel, push, release, sort_by};
use weavon_plugin_sdk::{Failure, fueled, has_room, proceed};

use crate::proto::{Message, Value, take, varint};
use crate::{MAX_IWA_BYTES, MAX_OBJECTS, MAX_TOTAL_IWA_BYTES, snappy};

pub(crate) type ObjectId = u64;

/// The numbers below 1000 are from the registry of one application, so the
/// same number names another message in another application.
pub(crate) mod types {
    /// `TN.DocumentArchive` of Numbers.
    pub(crate) const TN_DOCUMENT: u32 = 1;
    /// `TN.SheetArchive` of Numbers.
    pub(crate) const TN_SHEET: u32 = 2;
    /// `KN.SlideNodeArchive` of Keynote.
    pub(crate) const KN_SLIDE_NODE: u32 = 4;
    /// `KN.SlideArchive` of Keynote.
    pub(crate) const KN_SLIDE: u32 = 5;
    pub(crate) const TSWP_STORAGE: u32 = 2001;
    pub(crate) const TSWP_PARAGRAPH_STYLE: u32 = 2022;
    pub(crate) const TST_TABLE_MODEL: u32 = 6001;
    pub(crate) const TST_TILE: u32 = 6002;
    pub(crate) const TST_DATA_LIST: u32 = 6005;

    pub(super) const WITH_PAYLOAD: [u32; 8] = [
        TN_DOCUMENT,
        TN_SHEET,
        KN_SLIDE,
        TSWP_STORAGE,
        TSWP_PARAGRAPH_STYLE,
        TST_TABLE_MODEL,
        TST_TILE,
        TST_DATA_LIST,
    ];
}

struct MessageInfo {
    kind: u32,
    len: u64,
    refs: Vec<ObjectId>,
}

impl MessageInfo {
    fn read(message: Message<'_>) -> Result<Self, Failure> {
        let (mut kind, mut len, mut refs) = (None, None, Vec::new());
        for field in message.fields() {
            match field? {
                (1, value) => kind = value.uint(),
                (3, value) => len = value.uint(),
                (5, value) => value.extend_uints(&mut refs)?,
                _ => {}
            }
        }
        let kind = kind.ok_or(Failure::Malformed)?;
        Ok(MessageInfo {
            kind: u32::try_from(kind).map_err(|_| Failure::Malformed)?,
            len: len.ok_or(Failure::Malformed)?,
            refs,
        })
    }
}

#[derive(Debug)]
pub(crate) struct Object {
    id: ObjectId,
    pub(crate) kind: u32,
    pub(crate) file: usize,
    /// Tells that no object before this one has the same identifier.
    is_first: bool,
    refs: Vec<ObjectId>,
    payload: Vec<u8>,
}

impl Object {
    pub(crate) fn payload(&self) -> Message<'_> {
        Message::One(&self.payload)
    }
}

fn copy(payload: &[u8]) -> Result<Vec<u8>, Failure> {
    let mut copy = Vec::new();
    if !has_room(copy.try_reserve_exact(payload.len())) {
        return Err(Failure::Limit);
    }
    copy.extend_from_slice(payload);
    Ok(copy)
}

fn read_file(
    file: usize,
    compressed: Vec<u8>,
    cap: u64,
    objects: &mut Vec<Object>,
) -> Result<u64, Failure> {
    let data = snappy::decompress(&compressed, cap)?;
    drop(compressed);
    let mut pos = 0;
    while pos < data.len() {
        check_fuel(0)?;
        let len = varint(&data, &mut pos)?;
        let mut id = None;
        let mut first = None;
        for field in Message::One(take(&data, &mut pos, len)?).fields() {
            match field? {
                (1, value) => id = value.uint(),
                (2, Value::Bytes(info)) => {
                    let info = MessageInfo::read(Message::One(info))?;
                    let payload = take(&data, &mut pos, info.len)?;
                    first.get_or_insert((info, payload));
                }
                (2, _) => return Err(Failure::Malformed),
                _ => {}
            }
        }
        let id = id.ok_or(Failure::Malformed)?;
        let Some((info, payload)) = first else {
            continue;
        };
        if objects.len() == MAX_OBJECTS {
            return Err(Failure::Limit);
        }
        let payload = if types::WITH_PAYLOAD.contains(&info.kind) {
            copy(payload)?
        } else {
            Vec::new()
        };
        let object = Object {
            id,
            kind: info.kind,
            file,
            is_first: false,
            refs: info.refs,
            payload,
        };
        push(objects, object)?;
    }
    Ok(data.len() as u64)
}

/// The first object with each identifier, in the order of the identifiers.
fn index(objects: &[Object]) -> Result<Vec<(ObjectId, usize)>, Failure> {
    const UNITS_PER_OBJECT: u64 = 30;
    const UNITS_PER_COMPARISON: u64 = 25;
    let units = objects.len() as u64 * UNITS_PER_OBJECT;
    let mut index = Vec::new();
    check_fuel(units)?;
    if !has_room(index.try_reserve_exact(objects.len())) {
        return Err(Failure::Limit);
    }
    let positions = objects.iter().enumerate();
    index.extend(positions.map(|(position, object)| (object.id, position)));
    sort_by(&mut index, UNITS_PER_COMPARISON, Ord::cmp);
    check_fuel(units)?;
    index.dedup_by_key(|(id, _)| *id);
    Ok(index)
}

#[derive(Debug)]
pub(crate) struct Store {
    objects: Kept<Vec<Object>>,
    index: Vec<(ObjectId, usize)>,
}

impl Store {
    pub(crate) fn read(
        files: impl IntoIterator<Item = Result<(usize, Vec<u8>), Failure>>,
    ) -> Result<Self, Failure> {
        const UNITS_PER_OBJECT: u64 = 30;
        const UNITS_PER_COMPARISON: u64 = 12;
        let mut objects = Kept::new(Vec::new());
        let mut decompressed: u64 = 0;
        for file in files {
            let (file, data) = file?;
            let cap = MAX_IWA_BYTES.min(MAX_TOTAL_IWA_BYTES.saturating_sub(decompressed));
            decompressed += read_file(file, data, cap, &mut objects)?;
        }
        sort_by(&mut objects, UNITS_PER_COMPARISON, |a, b| {
            a.file.cmp(&b.file)
        });
        let index = index(&objects)?;
        check_fuel(index.len() as u64 * UNITS_PER_OBJECT)?;
        for (_, position) in &index {
            if let Some(object) = objects.get_mut(*position) {
                object.is_first = true;
            }
        }
        Ok(Store { objects, index })
    }

    pub(crate) fn get(&self, id: ObjectId) -> Option<&Object> {
        let at = self
            .index
            .binary_search_by_key(&id, |(found, _)| *found)
            .ok()?;
        self.index
            .get(at)
            .and_then(|(_, position)| self.objects.get(*position))
    }

    pub(crate) fn message(&self, id: ObjectId, kind: u32) -> Option<Message<'_>> {
        self.get(id)
            .filter(|object| object.kind == kind)
            .map(Object::payload)
    }

    pub(crate) fn of_type(&self, kind: u32) -> impl Iterator<Item = (ObjectId, &Object)> {
        typed(&self.objects, kind)
    }

    pub(crate) fn in_file(
        &self,
        file: usize,
        kind: u32,
    ) -> impl Iterator<Item = (ObjectId, &Object)> {
        let start = self.objects.partition_point(|object| object.file < file);
        let end = self.objects.partition_point(|object| object.file <= file);
        typed(self.objects.get(start..end).unwrap_or_default(), kind)
    }

    pub(crate) fn reach(
        &self,
        start: &[ObjectId],
        kind: u32,
        depth: usize,
        allow: impl Fn(&Object) -> bool,
    ) -> Vec<ObjectId> {
        const UNITS_PER_REF: u64 = 40;
        const UNITS_TO_RELEASE: u64 = 40;
        let mut found = Vec::new();
        let mut seen = Kept::new(BTreeSet::new());
        let mut queue = VecDeque::new();
        let add = |queue: &mut VecDeque<(ObjectId, usize)>, ids: &[ObjectId], level| {
            let has_fuel = proceed(ids.len() as u64 * UNITS_PER_REF);
            if has_fuel && has_room(queue.try_reserve(ids.len())) {
                queue.extend(ids.iter().map(|id| (*id, level)));
            }
        };
        add(&mut queue, start, 0);
        while let Some((id, level)) = queue.pop_front()
            && proceed(0)
        {
            let Some(object) = self.get(id).filter(|object| allow(object)) else {
                continue;
            };
            if !seen.insert(id) {
                continue;
            }
            if object.kind == kind {
                found.push(id);
            } else if level < depth {
                add(&mut queue, &object.refs, level + 1);
            }
        }
        let units = seen.len() as u64 * UNITS_TO_RELEASE;
        release(seen, units);
        found
    }

    pub(crate) fn refs(&self, id: ObjectId) -> &[ObjectId] {
        self.get(id).map_or(&[], |object| &object.refs)
    }
}

fn typed(objects: &[Object], kind: u32) -> impl Iterator<Item = (ObjectId, &Object)> {
    const OBJECTS_PER_QUESTION: usize = 256;
    fueled(objects.chunks(OBJECTS_PER_QUESTION))
        .flatten()
        .filter(move |object| object.is_first && object.kind == kind)
        .map(|object| (object.id, object))
}
