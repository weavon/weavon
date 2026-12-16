//! A varint of the Protocol Buffers wire format holds at most 64 bits. The
//! reader refuses the deprecated group wire types 3 and 4.

use weavon_plugin_sdk::Failure;

use crate::store::ObjectId;

const MAX_FIELDS: usize = 1 << 20;

pub(crate) fn varint(bytes: &[u8], pos: &mut usize) -> Result<u64, Failure> {
    let mut value: u64 = 0;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.get(*pos).ok_or(Failure::Malformed)?;
        *pos += 1;
        let bits = u64::from(byte & 0x7F);
        if shift == 63 && bits > 1 {
            return Err(Failure::Malformed);
        }
        value |= bits << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(Failure::Malformed)
}

pub(crate) fn take<'a>(bytes: &'a [u8], pos: &mut usize, len: u64) -> Result<&'a [u8], Failure> {
    let len = usize::try_from(len).map_err(|_| Failure::Malformed)?;
    let end = pos.checked_add(len).ok_or(Failure::Malformed)?;
    let slice = bytes.get(*pos..end).ok_or(Failure::Malformed)?;
    *pos = end;
    Ok(slice)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Value<'a> {
    Varint(u64),
    Fixed64(u64),
    Bytes(&'a [u8]),
    Fixed32(u32),
}

impl<'a> Value<'a> {
    pub(crate) fn uint(self) -> Option<u64> {
        match self {
            Value::Varint(value) | Value::Fixed64(value) => Some(value),
            Value::Fixed32(value) => Some(u64::from(value)),
            Value::Bytes(_) => None,
        }
    }

    fn bytes(self) -> Option<&'a [u8]> {
        match self {
            Value::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    /// Appends the integers of a repeated integer field, which the message
    /// writes as one packed run or as one value for each integer.
    pub(crate) fn extend_uints(self, values: &mut Vec<u64>) -> Result<(), Failure> {
        match self {
            Value::Bytes(packed) => {
                let mut pos = 0;
                while pos < packed.len() {
                    values.push(varint(packed, &mut pos)?);
                }
            }
            other => values.extend(other.uint()),
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Message<'a>(pub(crate) &'a [u8]);

pub(crate) struct Fields<'a> {
    bytes: &'a [u8],
    pos: usize,
    count: usize,
}

impl<'a> Fields<'a> {
    fn field(&mut self) -> Result<(u64, Value<'a>), Failure> {
        self.count += 1;
        if self.count > MAX_FIELDS {
            return Err(Failure::Limit);
        }
        let key = varint(self.bytes, &mut self.pos)?;
        let number = key >> 3;
        if number == 0 {
            return Err(Failure::Malformed);
        }
        let value = match key & 7 {
            0 => Value::Varint(varint(self.bytes, &mut self.pos)?),
            1 => {
                let bytes = take(self.bytes, &mut self.pos, 8)?;
                Value::Fixed64(u64::from_le_bytes(
                    bytes.try_into().map_err(|_| Failure::Malformed)?,
                ))
            }
            2 => {
                let len = varint(self.bytes, &mut self.pos)?;
                Value::Bytes(take(self.bytes, &mut self.pos, len)?)
            }
            5 => {
                let bytes = take(self.bytes, &mut self.pos, 4)?;
                Value::Fixed32(u32::from_le_bytes(
                    bytes.try_into().map_err(|_| Failure::Malformed)?,
                ))
            }
            _ => return Err(Failure::Malformed),
        };
        Ok((number, value))
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = Result<(u64, Value<'a>), Failure>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.bytes.len() {
            return None;
        }
        let field = self.field();
        if field.is_err() {
            self.pos = self.bytes.len();
        }
        Some(field)
    }
}

impl<'a> Message<'a> {
    pub(crate) fn fields(self) -> Fields<'a> {
        Fields {
            bytes: self.0,
            pos: 0,
            count: 0,
        }
    }

    pub(crate) fn repeated(self, number: u64) -> impl Iterator<Item = Result<Value<'a>, Failure>> {
        self.fields().filter_map(move |field| match field {
            Ok((found, value)) => (found == number).then_some(Ok(value)),
            Err(failure) => Some(Err(failure)),
        })
    }

    fn last(self, number: u64) -> Result<Option<Value<'a>>, Failure> {
        let mut last = None;
        for value in self.repeated(number) {
            last = Some(value?);
        }
        Ok(last)
    }

    pub(crate) fn uint(self, number: u64) -> Result<Option<u64>, Failure> {
        Ok(self.last(number)?.and_then(Value::uint))
    }

    pub(crate) fn bytes(self, number: u64) -> Result<Option<&'a [u8]>, Failure> {
        Ok(self.last(number)?.and_then(Value::bytes))
    }

    pub(crate) fn message(self, number: u64) -> Result<Option<Message<'a>>, Failure> {
        Ok(self.bytes(number)?.map(Message))
    }

    pub(crate) fn string(self, number: u64) -> Result<Option<&'a str>, Failure> {
        self.bytes(number)?
            .map(|bytes| std::str::from_utf8(bytes).map_err(|_| Failure::Malformed))
            .transpose()
    }

    /// Returns the identifier of the `TSP.Reference` in field `number`.
    pub(crate) fn reference(self, number: u64) -> Result<Option<ObjectId>, Failure> {
        match self.message(number)? {
            Some(reference) => reference.uint(1),
            None => Ok(None),
        }
    }

    pub(crate) fn messages(
        self,
        number: u64,
    ) -> impl Iterator<Item = Result<Message<'a>, Failure>> {
        self.repeated(number).map(|value| {
            value.and_then(|value| value.bytes().map(Message).ok_or(Failure::Malformed))
        })
    }
}
