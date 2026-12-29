//! The objects of a PDF file.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use super::filter::{self, FilterError};
use super::value::{Dict, Lexer, Value};
use crate::error::{Budget, InspectError, Limits};

#[derive(Debug)]
struct Object {
    value: Value,
    /// The place of the stream data in the file.
    stream_at: Option<usize>,
}

#[derive(Debug, Clone, Copy)]
enum Entry {
    At(usize),
    InStream(u32),
    Free,
}

#[derive(Debug)]
pub(super) struct Pdf<'a> {
    pub(super) bytes: &'a [u8],
    pub(super) trailer: Dict,
    pub(super) budget: Budget,
    pub(super) limits: Limits,
    objects: HashMap<u32, Object>,
}

/// The place of the header.
pub(super) fn header(bytes: &[u8]) -> Option<usize> {
    find(bytes.get(..1024).unwrap_or(bytes), b"%PDF-")
}

impl<'a> Pdf<'a> {
    /// Reads the objects through the cross-reference data. When that data is damaged, it finds
    /// each object by its header, as PDF viewers do.
    pub(super) fn open(bytes: &'a [u8], limits: Limits) -> Result<Self, InspectError> {
        let start = header(bytes).ok_or(InspectError::UnknownFormat)?;
        let mut pdf = Self {
            bytes: bytes.get(start..).unwrap_or_default(),
            trailer: Dict::default(),
            budget: Budget::new(limits),
            limits,
            objects: HashMap::new(),
        };
        let is_read = pdf.read_tables()?.is_some();
        if !is_read || pdf.catalog().is_none() && !pdf.is_encrypted() {
            pdf.objects.clear();
            pdf.trailer = Dict::default();
            pdf.search_objects()?;
        }
        Ok(pdf)
    }

    pub(super) fn is_encrypted(&self) -> bool {
        self.trailer.get("Encrypt").is_some()
    }

    pub(super) fn catalog(&self) -> Option<&Dict> {
        let catalog = self.dict(&self.trailer, "Root")?;
        catalog.get("Pages").map(|_| catalog)
    }

    /// Follows references to a value. A missing object and a loop give [`Value::Null`].
    pub(super) fn resolve<'v>(&'v self, value: &'v Value) -> &'v Value {
        let mut value = value;
        for _ in 0..16 {
            let Value::Ref(number) = value else {
                return value;
            };
            match self.objects.get(number) {
                Some(object) => value = &object.value,
                None => return &Value::Null,
            }
        }
        &Value::Null
    }

    pub(super) fn get<'v>(&'v self, dict: &'v Dict, key: &str) -> Option<&'v Value> {
        dict.get(key)
            .map(|value| self.resolve(value))
            .filter(|value| **value != Value::Null)
    }

    pub(super) fn dict<'v>(&'v self, dict: &'v Dict, key: &str) -> Option<&'v Dict> {
        self.get(dict, key)?.dict()
    }

    pub(super) fn name<'v>(&'v self, dict: &'v Dict, key: &str) -> Option<&'v str> {
        self.get(dict, key)?.name()
    }

    pub(super) fn number(&self, dict: &Dict, key: &str) -> Option<f64> {
        self.get(dict, key)?.number()
    }

    pub(super) fn numbers(&self, dict: &Dict, key: &str) -> Vec<f64> {
        self.get(dict, key)
            .map(Value::items)
            .unwrap_or_default()
            .iter()
            .filter_map(|item| self.resolve(item).number())
            .collect()
    }

    /// The stored data of a stream object.
    pub(super) fn raw_stream(
        &self,
        value: &Value,
    ) -> Result<Option<(&Dict, &'a [u8])>, InspectError> {
        let mut number = value.reference();
        for _ in 0..16 {
            let Some(object) = number.and_then(|number| self.objects.get(&number)) else {
                break;
            };
            if let (Value::Dict(dict), Some(at)) = (&object.value, object.stream_at) {
                return Ok(Some((dict, self.stream_data(dict, at)?)));
            }
            self.budget.item()?;
            number = object.value.reference();
        }
        Ok(None)
    }

    fn stream_data(&self, dict: &Dict, at: usize) -> Result<&'a [u8], InspectError> {
        let rest = self.bytes.get(at..).unwrap_or_default();
        if let Some(len) = self.get(dict, "Length").and_then(Value::size)
            && let Some((data, after)) = rest.split_at_checked(len)
            && let after = after.trim_ascii_start()
            && after.starts_with(b"endstream")
        {
            return Ok(data);
        }
        let len =
            find(rest, b"endstream").ok_or(InspectError::Damaged("a PDF stream has no end"))?;
        self.budget.scan(len)?;
        let data = rest.get(..len).unwrap_or_default();
        let data = data.strip_suffix(b"\n").unwrap_or(data);
        Ok(data.strip_suffix(b"\r").unwrap_or(data))
    }

    /// The expanded data of a stream object.
    pub(super) fn stream(&self, value: &Value) -> Result<Cow<'a, [u8]>, FilterError> {
        let (dict, raw) = self
            .raw_stream(value)
            .map_err(|error| match error {
                InspectError::OverLimit(_) => FilterError::OverLimit,
                _ => FilterError::Damaged,
            })?
            .ok_or(FilterError::Damaged)?;
        self.expand(dict, raw)
    }

    /// Runs the filters that `dict` names on `raw`.
    pub(super) fn expand(&self, dict: &Dict, raw: &'a [u8]) -> Result<Cow<'a, [u8]>, FilterError> {
        self.budget
            .scan(raw.len())
            .map_err(|_| FilterError::OverLimit)?;
        let mut data = Cow::Borrowed(raw);
        let no_parameters = Dict::default();
        let parameters = self
            .get(dict, "DecodeParms")
            .or_else(|| self.get(dict, "DP"));
        for (at, name) in self.filters(dict).into_iter().enumerate() {
            let own = match parameters {
                Some(Value::Array(items)) => {
                    items.get(at).and_then(|item| self.resolve(item).dict())
                }
                Some(value) => value.dict(),
                None => None,
            };
            let own = own.unwrap_or(&no_parameters);
            data = Cow::Owned(filter::run(name, own, &data, self.budget.expandable())?);
            self.budget
                .expand(data.len())
                .map_err(|_| FilterError::OverLimit)?;
        }
        Ok(data)
    }

    pub(super) fn filters<'v>(&'v self, dict: &'v Dict) -> Vec<&'v str> {
        match self.get(dict, "Filter").or_else(|| self.get(dict, "F")) {
            Some(Value::Name(name)) => vec![name],
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|item| self.resolve(item).name())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Reads the chain of cross-reference sections. `None` means that a part is damaged.
    fn read_tables(&mut self) -> Result<Option<()>, InspectError> {
        let tail_at = self.bytes.len().saturating_sub(2048);
        let tail = self.bytes.get(tail_at..).unwrap_or_default();
        let Some(found) = rfind(tail, b"startxref") else {
            return Ok(None);
        };
        let mut lexer = Lexer::new(tail, found + 9, &self.budget);
        lexer.space();
        let mut next = lexer.unsigned().map(|at| at as usize);
        let mut entries: BTreeMap<u32, Entry> = BTreeMap::new();
        let mut trailer = Dict::default();
        let mut seen = HashSet::new();
        while let Some(at) = next {
            if !seen.insert(at) {
                break;
            }
            let Some(section) = self.read_section(at, &mut entries)? else {
                return Ok(None);
            };
            if let Some(hybrid) = section.get("XRefStm").and_then(Value::size)
                && seen.insert(hybrid)
                && self.read_section(hybrid, &mut entries)?.is_none()
            {
                return Ok(None);
            }
            next = section.get("Prev").and_then(Value::size);
            if trailer.0.is_empty() {
                trailer = section;
            }
        }
        self.trailer = trailer;
        self.load(entries)
    }

    /// Reads one table or one cross-reference stream, and returns its trailer dictionary.
    fn read_section(
        &self,
        at: usize,
        entries: &mut BTreeMap<u32, Entry>,
    ) -> Result<Option<Dict>, InspectError> {
        let mut lexer = Lexer::new(self.bytes, at, &self.budget);
        lexer.space();
        if !lexer.eat(b"xref") {
            return self.read_section_stream(lexer.at, entries);
        }
        loop {
            lexer.space();
            if lexer.eat(b"trailer") {
                return Ok(match lexer.value() {
                    Some(Value::Dict(trailer)) => Some(trailer),
                    _ => None,
                });
            }
            let Some(first) = lexer.unsigned() else {
                return Ok(None);
            };
            lexer.space();
            let Some(count) = lexer.unsigned() else {
                return Ok(None);
            };
            for number in first..first.saturating_add(count) {
                self.budget.item()?;
                lexer.space();
                let offset = lexer.unsigned();
                lexer.space();
                let generation = lexer.unsigned();
                lexer.space();
                let entry = match (offset, generation) {
                    (Some(offset), Some(_)) if lexer.eat(b"n") => Entry::At(offset as usize),
                    (Some(_), Some(_)) if lexer.eat(b"f") => Entry::Free,
                    _ => return Ok(None),
                };
                entries.entry(number).or_insert(entry);
            }
        }
    }

    fn read_section_stream(
        &self,
        at: usize,
        entries: &mut BTreeMap<u32, Entry>,
    ) -> Result<Option<Dict>, InspectError> {
        let Some((_, object, _)) = self.object_at(at)? else {
            return Ok(None);
        };
        let (Value::Dict(dict), Some(data_at)) = (object.value, object.stream_at) else {
            return Ok(None);
        };
        let data = match self.expand(&dict, self.stream_data(&dict, data_at)?) {
            Ok(data) => data,
            Err(FilterError::OverLimit) => return Err(InspectError::OverLimit("expanded bytes")),
            Err(_) => return Ok(None),
        };
        let widths: Vec<usize> = dict
            .get("W")
            .map(Value::items)
            .unwrap_or_default()
            .iter()
            .filter_map(Value::size)
            .collect();
        let [kind_len, first_len, second_len] = widths.as_slice() else {
            return Ok(None);
        };
        let row_len = kind_len
            .saturating_add(*first_len)
            .saturating_add(*second_len);
        if row_len == 0 || row_len > 24 {
            return Ok(None);
        }
        let size = dict.get("Size").cloned().unwrap_or(Value::Null);
        let whole = [Value::Number(0.0), size];
        let ranges = dict.get("Index").map_or(whole.as_slice(), Value::items);
        let mut rows = data.chunks_exact(row_len);
        for range in ranges.as_chunks::<2>().0 {
            let (Some(first), Some(count)) = (
                range.first().and_then(Value::size),
                range.get(1).and_then(Value::size),
            ) else {
                return Ok(None);
            };
            for (number, row) in (first..=usize::MAX).zip(rows.by_ref().take(count)) {
                self.budget.item()?;
                let (kind, rest) = row.split_at(*kind_len);
                let (one, _) = rest.split_at(*first_len);
                let kind = if kind.is_empty() { 1 } else { big_endian(kind) };
                let entry = match kind {
                    0 => Entry::Free,
                    1 => Entry::At(big_endian(one)),
                    2 => Entry::InStream(big_endian(one) as u32),
                    _ => continue,
                };
                if let Ok(number) = u32::try_from(number) {
                    entries.entry(number).or_insert(entry);
                }
            }
        }
        Ok(Some(dict))
    }

    fn load(&mut self, entries: BTreeMap<u32, Entry>) -> Result<Option<()>, InspectError> {
        let mut containers: BTreeMap<u32, HashSet<u32>> = BTreeMap::new();
        for (number, entry) in entries {
            match entry {
                Entry::At(at) => match self.object_at(at)? {
                    Some((found, object, _)) if found == number => {
                        self.objects.insert(number, object);
                    }
                    _ => return Ok(None),
                },
                Entry::InStream(container) => {
                    containers.entry(container).or_default().insert(number);
                }
                Entry::Free => {}
            }
        }
        if !self.is_encrypted() {
            for (container, wanted) in containers {
                let Some(found) = self.unpack(container)? else {
                    return Ok(None);
                };
                let wanted = found
                    .into_iter()
                    .filter(|(number, _)| wanted.contains(number));
                self.objects.extend(wanted);
            }
        }
        Ok(Some(()))
    }

    /// Reads the objects of an object stream.
    fn unpack(&self, container: u32) -> Result<Option<Vec<(u32, Object)>>, InspectError> {
        let reference = Value::Ref(container);
        let Some((dict, raw)) = self.raw_stream(&reference)? else {
            return Ok(None);
        };
        let data = match self.expand(dict, raw) {
            Ok(data) => data,
            Err(FilterError::OverLimit) => return Err(InspectError::OverLimit("expanded bytes")),
            Err(_) => return Ok(None),
        };
        let size = |key| self.get(dict, key).and_then(Value::size);
        let (Some(count), Some(first)) = (size("N"), size("First")) else {
            return Ok(None);
        };
        let mut index = Lexer::new(&data, 0, &self.budget);
        let mut objects = Vec::new();
        for _ in 0..count {
            index.space();
            let number = index.unsigned();
            index.space();
            let (Some(number), Some(offset)) = (number, index.unsigned()) else {
                return Ok(None);
            };
            let at = first.saturating_add(offset as usize);
            let value = Lexer::new(&data, at, &self.budget).value();
            self.budget.item()?;
            objects.push((
                number,
                Object {
                    value: value.unwrap_or(Value::Null),
                    stream_at: None,
                },
            ));
        }
        Ok(Some(objects))
    }

    /// Reads the object at `at`, with its number and the place after it.
    fn object_at(&self, at: usize) -> Result<Option<(u32, Object, usize)>, InspectError> {
        let mut lexer = Lexer::new(self.bytes, at, &self.budget);
        lexer.space();
        let Some(number) = lexer.numbered(b"obj") else {
            return Ok(None);
        };
        let Some(value) = lexer.value() else {
            self.budget.scan(lexer.at.saturating_sub(at))?;
            return Ok(None);
        };
        lexer.space();
        let is_stream = matches!(value, Value::Dict(_)) && lexer.eat(b"stream");
        let stream_at = is_stream.then(|| {
            if !lexer.eat(b"\r\n") {
                lexer.eat(b"\n");
            }
            lexer.at
        });
        Ok(Some((number, Object { value, stream_at }, lexer.at)))
    }

    /// Finds each object by its header. A later object replaces an earlier one.
    fn search_objects(&mut self) -> Result<(), InspectError> {
        let mut at = 0;
        let mut containers = Vec::new();
        while let Some(rest) = self.bytes.get(at..).filter(|rest| !rest.is_empty()) {
            let is_start = at == 0
                || self
                    .bytes
                    .get(at - 1)
                    .is_none_or(|byte| !byte.is_ascii_alphanumeric());
            if is_start
                && rest.first().is_some_and(u8::is_ascii_digit)
                && let Some((number, object, end)) = self.object_at(at)?
            {
                at = end;
                if let (Value::Dict(dict), Some(data_at)) = (&object.value, object.stream_at) {
                    at = data_at + self.stream_data(dict, data_at)?.len();
                    match dict.get("Type").and_then(Value::name) {
                        Some("XRef") => self.trailer.0.extend(dict.0.iter().cloned()),
                        Some("ObjStm") => containers.push(number),
                        _ => {}
                    }
                }
                self.objects.insert(number, object);
            } else if is_start && rest.starts_with(b"trailer") {
                let mut lexer = Lexer::new(self.bytes, at + 7, &self.budget);
                if let Some(Value::Dict(trailer)) = lexer.value() {
                    self.trailer.0.extend(trailer.0);
                }
                at += 7;
            } else {
                at += 1;
            }
        }
        if !self.is_encrypted() {
            for container in containers.into_iter().rev() {
                for (number, object) in self.unpack(container)?.unwrap_or_default() {
                    self.objects.entry(number).or_insert(object);
                }
            }
        }
        if self.trailer.get("Root").is_none() {
            let is_catalog = |object: &Object| {
                let kind = object.value.dict().and_then(|dict| dict.get("Type"));
                kind.and_then(Value::name) == Some("Catalog")
            };
            let catalogs = self.objects.iter().filter(|(_, object)| is_catalog(object));
            if let Some(number) = catalogs.map(|(number, _)| *number).max() {
                self.trailer.0.push(("Root".to_owned(), Value::Ref(number)));
            }
        }
        Ok(())
    }
}

pub(super) fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .rposition(|window| window == needle)
}

fn big_endian(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .fold(0usize, |value, byte| value << 8 | usize::from(*byte))
}
