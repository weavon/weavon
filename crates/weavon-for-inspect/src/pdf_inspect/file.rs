//! The objects of a PDF file, backed by `weavon-cos`.

use std::borrow::Cow;
use std::collections::HashMap;

use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    CosDoc, CosError, CosLimits, Dict as CosDict, Indirect, ObjRef, Object as CosObject, XrefEntry,
};

use super::filter::{self, FilterError};
use super::value::{Dict, Value};
use crate::error::{Budget, InspectError, Limits};

#[derive(Debug)]
struct Object {
    value: Value,
    /// Offset and length of stream bytes in `Pdf::bytes`.
    stream_range: Option<(usize, usize)>,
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
                let mut trailer = Dict::default();
                trailer.0.push(("Encrypt".to_owned(), Value::Bool(true)));
                return Ok(Self {
                    bytes,
                    trailer,
                    budget,
                    limits,
                    objects: HashMap::new(),
                });
            }
            Err(CosError::Limit(_)) => return Err(InspectError::OverLimit("PDF structure")),
            Err(_) => return Err(InspectError::Damaged("the PDF structure")),
        };

        let decoded = usize::try_from(doc.decoded_len()).unwrap_or(usize::MAX);
        budget.expand(decoded)?;

        let trailer = dict_from_cos(doc.trailer().clone());
        let mut objects = HashMap::new();
        for num in doc.object_numbers() {
            let r = match doc.xref_entry(num) {
                Some(XrefEntry::InUse { generation, .. }) => ObjRef::new(num, generation),
                Some(XrefEntry::Compressed { .. }) => ObjRef::new(num, 0),
                _ => continue,
            };
            budget.item()?;
            match doc.get_object(r) {
                Ok(Indirect::Object(obj)) => {
                    objects.insert(
                        num,
                        Object {
                            value: value_from_cos(obj),
                            stream_range: None,
                        },
                    );
                }
                Ok(Indirect::Stream(st)) => {
                    let start = usize::try_from(st.data_offset)
                        .map_err(|_| InspectError::Damaged("a PDF stream"))?;
                    let len = usize::try_from(st.data_len)
                        .map_err(|_| InspectError::Damaged("a PDF stream"))?;
                    let end = start
                        .checked_add(len)
                        .filter(|&end| end <= bytes.len())
                        .ok_or(InspectError::Damaged("a PDF stream"))?;
                    objects.insert(
                        num,
                        Object {
                            value: Value::Dict(dict_from_cos(st.dict)),
                            stream_range: Some((start, end - start)),
                        },
                    );
                }
                Err(CosError::Limit(_)) => return Err(InspectError::OverLimit("PDF objects")),
                Err(_) => return Err(InspectError::Damaged("a PDF object")),
            }
        }

        Ok(Self {
            bytes,
            trailer,
            budget,
            limits,
            objects,
        })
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
            if let (Value::Dict(dict), Some((start, len))) = (&object.value, object.stream_range) {
                let data = self
                    .bytes
                    .get(start..start + len)
                    .ok_or(InspectError::Damaged("a PDF stream"))?;
                return Ok(Some((dict, data)));
            }
            self.budget.item()?;
            number = object.value.reference();
        }
        Ok(None)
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
}

fn dict_from_cos(dict: CosDict) -> Dict {
    Dict(
        dict.iter()
            .map(|(k, v)| (k.clone().into_string_lossy(), value_from_cos(v.clone())))
            .collect(),
    )
}

fn value_from_cos(obj: CosObject) -> Value {
    match obj {
        CosObject::Null => Value::Null,
        CosObject::Bool(b) => Value::Bool(b),
        CosObject::Int(i) => Value::Number(i as f64),
        CosObject::Real(r) => Value::Number(r),
        CosObject::Name(n) => Value::Name(n.into_string_lossy()),
        CosObject::String(s) => Value::Text(s.bytes),
        CosObject::Array(items) => Value::Array(items.into_iter().map(value_from_cos).collect()),
        CosObject::Dict(dict) => Value::Dict(dict_from_cos(dict)),
        CosObject::Ref(r) => Value::Ref(r.num),
    }
}

pub(super) fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
