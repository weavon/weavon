//! The objects of a PDF file, backed by `weavon-cos`.

use std::borrow::Cow;

use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, CosError, CosLimits, Dict, Indirect, ObjRef, Object, XrefEntry};

use super::filter::{self, FilterError};
use crate::error::{Budget, InspectError, Limits};

pub(super) fn obj_number(obj: &Object) -> Option<f64> {
    obj.as_number()
}

pub(super) fn obj_integer(obj: &Object) -> Option<i64> {
    match obj {
        Object::Int(v) => Some(*v),
        Object::Real(r) if r.fract() == 0.0 && *r >= i64::MIN as f64 && *r < -(i64::MIN as f64) => {
            Some(*r as i64)
        }
        _ => None,
    }
}

pub(super) fn obj_size(obj: &Object) -> Option<usize> {
    usize::try_from(obj_integer(obj)?).ok()
}

pub(super) fn obj_name(obj: &Object) -> Option<&str> {
    std::str::from_utf8(obj.as_name()?.as_bytes()).ok()
}

pub(super) fn obj_text(obj: &Object) -> Option<&[u8]> {
    Some(&obj.as_string()?.bytes)
}

pub(super) fn obj_ref(obj: &Object) -> Option<u32> {
    obj.as_reference().map(|r| r.num)
}

pub(super) fn obj_items(obj: &Object) -> &[Object] {
    obj.as_array().unwrap_or(&[])
}

#[derive(Debug)]
struct Entry {
    num: u32,
    value: Object,
    /// Offset and length of stream bytes in `Pdf::bytes`.
    stream_range: Option<(usize, usize)>,
}

#[derive(Debug)]
pub(super) struct Pdf<'a> {
    pub(super) bytes: &'a [u8],
    pub(super) trailer: Dict,
    pub(super) budget: Budget,
    pub(super) limits: Limits,
    objects: Vec<Entry>,
}

/// The place of the header.
pub(super) fn header(bytes: &[u8]) -> Option<usize> {
    find(bytes.get(..1024).unwrap_or(bytes), b"%PDF-")
}

impl<'a> Pdf<'a> {
    /// Opens the PDF via `weavon-cos` (xref tables, xref streams, object streams, and repair scan).
    pub(super) fn open(bytes: &'a [u8], limits: Limits) -> Result<Self, InspectError> {
        let _ = header(bytes).ok_or(InspectError::UnknownFormat)?;
        let budget = Budget::new(limits);
        let cos_limits = CosLimits {
            max_repair_len: bytes.len() as u64,
            max_decoded_len: limits.expanded_bytes as u64,
            max_total_decoded_len: limits.expanded_bytes as u64,
            max_objects: u32::try_from(limits.items).unwrap_or(u32::MAX),
            max_depth: limits.depth.min(64),
            ..CosLimits::default()
        };

        let source = SliceSource(bytes);
        let doc = match CosDoc::open(&source, cos_limits) {
            Ok(doc) => doc,
            Err(CosError::Encrypted) => {
                let mut trailer = Dict::new();
                trailer.insert("Encrypt", Object::Bool(true));
                return Ok(Self {
                    bytes,
                    trailer,
                    budget,
                    limits,
                    objects: Vec::new(),
                });
            }
            Err(CosError::Limit(_)) => return Err(InspectError::OverLimit("PDF structure")),
            Err(_) => return Err(InspectError::Damaged("the PDF structure")),
        };

        let decoded = usize::try_from(doc.decoded_len()).unwrap_or(usize::MAX);
        budget.expand(decoded)?;

        let trailer = doc.trailer().clone();
        let mut objects = Vec::new();
        for num in doc.object_numbers() {
            let r = match doc.xref_entry(num) {
                Some(XrefEntry::InUse { generation, .. }) => ObjRef::new(num, generation),
                Some(XrefEntry::Compressed { .. }) => ObjRef::new(num, 0),
                _ => continue,
            };
            budget.item()?;
            match doc.get_object(r) {
                Ok(Indirect::Object(value)) => objects.push(Entry {
                    num,
                    value,
                    stream_range: None,
                }),
                Ok(Indirect::Stream(st)) => {
                    let start = usize::try_from(st.data_offset)
                        .map_err(|_| InspectError::Damaged("a PDF stream"))?;
                    let len = usize::try_from(st.data_len)
                        .map_err(|_| InspectError::Damaged("a PDF stream"))?;
                    let end = start
                        .checked_add(len)
                        .filter(|&end| end <= bytes.len())
                        .ok_or(InspectError::Damaged("a PDF stream"))?;
                    objects.push(Entry {
                        num,
                        value: Object::Dict(st.dict),
                        stream_range: Some((start, end - start)),
                    });
                }
                Err(CosError::Limit(_)) => return Err(InspectError::OverLimit("PDF objects")),
                Err(_) => return Err(InspectError::Damaged("a PDF object")),
            }
        }
        weavon_base::sort::sort_by(&mut objects, |a, b| a.num.cmp(&b.num));

        Ok(Self {
            bytes,
            trailer,
            budget,
            limits,
            objects,
        })
    }

    fn find_object(&self, num: u32) -> Option<&Entry> {
        let idx = self.objects.binary_search_by_key(&num, |e| e.num).ok()?;
        self.objects.get(idx)
    }

    pub(super) fn is_encrypted(&self) -> bool {
        self.trailer.get(b"Encrypt").is_some()
    }

    pub(super) fn catalog(&self) -> Option<&Dict> {
        let catalog = self.dict(&self.trailer, "Root")?;
        catalog.get(b"Pages").map(|_| catalog)
    }

    /// Follows references to a value. A missing object and a loop give [`Object::Null`].
    pub(super) fn resolve<'v>(&'v self, value: &'v Object) -> &'v Object {
        let mut value = value;
        for _ in 0..16 {
            let Some(number) = obj_ref(value) else {
                return value;
            };
            match self.find_object(number) {
                Some(entry) => value = &entry.value,
                None => return &Object::Null,
            }
        }
        &Object::Null
    }

    pub(super) fn get<'v>(&'v self, dict: &'v Dict, key: &str) -> Option<&'v Object> {
        dict.get(key.as_bytes())
            .map(|value| self.resolve(value))
            .filter(|value| !matches!(value, Object::Null))
    }

    pub(super) fn dict<'v>(&'v self, dict: &'v Dict, key: &str) -> Option<&'v Dict> {
        self.get(dict, key)?.as_dict()
    }

    pub(super) fn name<'v>(&'v self, dict: &'v Dict, key: &str) -> Option<&'v str> {
        obj_name(self.get(dict, key)?)
    }

    pub(super) fn number(&self, dict: &Dict, key: &str) -> Option<f64> {
        self.get(dict, key)?.as_number()
    }

    pub(super) fn numbers(&self, dict: &Dict, key: &str) -> Vec<f64> {
        self.get(dict, key)
            .map(obj_items)
            .unwrap_or_default()
            .iter()
            .filter_map(|item| self.resolve(item).as_number())
            .collect()
    }

    /// The stored data of a stream object.
    pub(super) fn raw_stream(
        &self,
        value: &Object,
    ) -> Result<Option<(&Dict, &'a [u8])>, InspectError> {
        let mut number = obj_ref(value);
        for _ in 0..16 {
            let Some(entry) = number.and_then(|num| self.find_object(num)) else {
                break;
            };
            if let (Object::Dict(dict), Some((start, len))) = (&entry.value, entry.stream_range) {
                let data = self
                    .bytes
                    .get(start..start + len)
                    .ok_or(InspectError::Damaged("a PDF stream"))?;
                return Ok(Some((dict, data)));
            }
            self.budget.item()?;
            number = obj_ref(&entry.value);
        }
        Ok(None)
    }

    /// The expanded data of a stream object.
    pub(super) fn stream(&self, value: &Object) -> Result<Cow<'a, [u8]>, FilterError> {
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
        let no_parameters = Dict::new();
        let parameters = self
            .get(dict, "DecodeParms")
            .or_else(|| self.get(dict, "DP"));
        for (at, name) in self.filters(dict).into_iter().enumerate() {
            let own = match parameters {
                Some(Object::Array(items)) => {
                    items.get(at).and_then(|item| self.resolve(item).as_dict())
                }
                Some(value) => value.as_dict(),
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
            Some(obj) if obj_name(obj).is_some() => obj_name(obj).into_iter().collect(),
            Some(Object::Array(items)) => items
                .iter()
                .filter_map(|item| obj_name(self.resolve(item)))
                .collect(),
            _ => Vec::new(),
        }
    }
}

pub(super) fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
