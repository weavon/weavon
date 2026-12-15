use std::collections::BTreeMap;
use std::fmt;
use std::num::NonZeroU32;

/// A dictionary. Each key is a name without its slash, after the `#xx`
/// escapes are decoded.
pub type Dict = BTreeMap<Vec<u8>, CosValue>;

/// The object number and the generation of an indirect object.
///
/// The object number is never 0, because object 0 is the head of the free
/// list and holds no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjId {
    number: NonZeroU32,
    generation: u16,
}

impl ObjId {
    /// Returns the identifier of object `number` with `generation`, or
    /// `None` for object 0.
    pub const fn new(number: u32, generation: u16) -> Option<ObjId> {
        match NonZeroU32::new(number) {
            Some(number) => Some(ObjId { number, generation }),
            None => None,
        }
    }

    /// Returns the object number.
    pub const fn number(self) -> u32 {
        self.number.get()
    }

    /// Returns the generation.
    pub const fn generation(self) -> u16 {
        self.generation
    }
}

impl fmt::Display for ObjId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} R", self.number, self.generation)
    }
}

/// One PDF value.
#[derive(Debug, Clone, PartialEq)]
pub enum CosValue {
    /// The null object.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A real number. The reader gives only finite numbers, and the writer
    /// refuses a number that is not finite.
    Real(f64),
    /// A name, without its slash, after the `#xx` escapes are decoded.
    Name(Vec<u8>),
    /// The bytes of a literal string or of a hexadecimal string.
    String(Vec<u8>),
    /// An array.
    Array(Vec<CosValue>),
    /// A dictionary.
    Dict(Dict),
    /// A stream. Only an indirect object can be a stream.
    Stream(CosStream),
    /// A reference to an indirect object.
    Ref(ObjId),
}

impl CosValue {
    /// Returns the value of a boolean.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            CosValue::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the value of an integer.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            CosValue::Int(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the value of an integer or of a real number.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            CosValue::Int(value) => Some(*value as f64),
            CosValue::Real(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the bytes of a name.
    pub fn as_name(&self) -> Option<&[u8]> {
        match self {
            CosValue::Name(name) => Some(name),
            _ => None,
        }
    }

    /// Returns the bytes of a string.
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            CosValue::String(bytes) => Some(bytes),
            _ => None,
        }
    }

    /// Returns the items of an array.
    pub fn as_array(&self) -> Option<&[CosValue]> {
        match self {
            CosValue::Array(items) => Some(items),
            _ => None,
        }
    }

    /// Returns a dictionary. A stream gives no dictionary here. Use
    /// [`CosValue::as_stream`] for its dictionary.
    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            CosValue::Dict(dict) => Some(dict),
            _ => None,
        }
    }

    /// Returns a stream.
    pub fn as_stream(&self) -> Option<&CosStream> {
        match self {
            CosValue::Stream(stream) => Some(stream),
            _ => None,
        }
    }

    /// Returns the target of a reference.
    pub fn as_ref(&self) -> Option<ObjId> {
        match self {
            CosValue::Ref(id) => Some(*id),
            _ => None,
        }
    }
}

/// A stream, with its dictionary and the place of its bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct CosStream {
    /// The stream dictionary.
    pub dict: Dict,
    /// The bytes of the stream before the filters are reversed.
    pub data: StreamData,
}

impl CosStream {
    /// Returns a stream with the bytes `data` in memory.
    pub fn new(dict: Dict, data: Vec<u8>) -> Self {
        CosStream {
            dict,
            data: StreamData::Owned(data),
        }
    }
}

/// The place of the bytes of a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamData {
    /// The bytes are in the source at `offset`. The reader reads them only
    /// when a caller asks for them.
    Range {
        /// The offset in the source of the first byte.
        offset: u64,
        /// The number of bytes.
        length: u64,
    },
    /// The bytes are in memory.
    Owned(Vec<u8>),
}
