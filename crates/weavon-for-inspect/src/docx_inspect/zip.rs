//! The parts of a ZIP package.

use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::error::{Budget, InspectError};
use crate::flate::{self, FlateError};

#[derive(Debug, Clone, Copy)]
enum Data<'a> {
    Plain(&'a [u8]),
    Entry {
        bytes: &'a [u8],
        deflated: bool,
        size: usize,
        crc: u32,
    },
}

/// The parts of a package by name. Part names ignore the case of ASCII letters, so the keys are
/// in lower case.
#[derive(Debug, Default)]
pub(super) struct Package<'a> {
    parts: BTreeMap<String, Data<'a>>,
}

impl<'a> Package<'a> {
    pub(super) fn from_parts(
        parts: impl IntoIterator<Item = (&'a str, &'a [u8])>,
        budget: &Budget,
    ) -> Result<Self, InspectError> {
        let mut package = Self::default();
        for (name, data) in parts {
            budget.item()?;
            if package.parts.insert(key(name), Data::Plain(data)).is_some() {
                return Err(InspectError::Damaged("two parts have one name"));
            }
        }
        Ok(package)
    }

    pub(super) fn open(bytes: &'a [u8], budget: &Budget) -> Result<Self, InspectError> {
        const END_LEN: usize = 22;
        let tail_at = bytes.len().saturating_sub(END_LEN + usize::from(u16::MAX));
        let tail = bytes.get(tail_at..).unwrap_or_default();
        let end = tail
            .windows(4)
            .rposition(|window| window == b"PK\x05\x06")
            .and_then(|at| tail.get(at..))
            .ok_or(InspectError::Damaged("the ZIP directory is missing"))?;
        let damaged = InspectError::Damaged("the ZIP directory");
        let count = u16_at(end, 10).ok_or(damaged)?;
        let mut at = u32_at(end, 16).ok_or(damaged)?;
        let end_at = bytes.len() - end.len();
        if END_LEN + u16_at(end, 20).ok_or(damaged)? != end.len()
            || u32_at(end, 4) != Some(0)
            || u16_at(end, 8) != Some(count)
            || at.checked_add(u32_at(end, 12).ok_or(damaged)?) != Some(end_at)
        {
            return Err(damaged);
        }
        let directory = at;
        let mut package = Self::default();
        for _ in 0..count {
            budget.item()?;
            let entry = bytes
                .get(at..)
                .filter(|entry| entry.starts_with(b"PK\x01\x02"))
                .ok_or(damaged)?;
            let field = |offset| u16_at(entry, offset).ok_or(damaged);
            let name_len = field(28)?;
            let name = entry.get(46..46 + name_len).ok_or(damaged)?;
            let name = std::str::from_utf8(name).map_err(|_| damaged)?;
            let len = u32_at(entry, 20).ok_or(damaged)?;
            let local = u32_at(entry, 42).ok_or(damaged)?;
            let header = bytes
                .get(local..directory)
                .filter(|header| header.starts_with(b"PK\x03\x04"))
                .ok_or(damaged)?;
            let start = u16_at(header, 26)
                .zip(u16_at(header, 28))
                .map(|(name, extra)| 30 + name + extra)
                .ok_or(damaged)?;
            if u16_at(header, 6) != Some(field(8)?)
                || u16_at(header, 8) != Some(field(10)?)
                || u16_at(header, 26) != Some(name_len)
                || header.get(30..30 + name_len) != Some(name.as_bytes())
            {
                return Err(damaged);
            }
            let data = header
                .get(start..start.saturating_add(len))
                .ok_or(damaged)?;
            let deflated = match (field(8)? & 1, field(10)?) {
                (0, 0) => false,
                (0, 8) => true,
                _ => {
                    return Err(InspectError::Damaged(
                        "a ZIP entry is encrypted or not DEFLATE",
                    ));
                }
            };
            let size = u32_at(entry, 24).ok_or(damaged)?;
            let crc = u32_at(entry, 16).ok_or(damaged)? as u32;
            if field(8)? & 8 == 0 && entry.get(16..28) != header.get(14..26) {
                return Err(damaged);
            }
            let data = Data::Entry {
                bytes: data,
                deflated,
                size,
                crc,
            };
            if package.parts.insert(key(name), data).is_some() {
                return Err(InspectError::Damaged("two ZIP entries have one name"));
            }
            at = at
                .checked_add(46 + name_len + field(30)? + field(32)?)
                .ok_or(damaged)?;
        }
        if at != end_at {
            return Err(damaged);
        }
        Ok(package)
    }

    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        self.parts.keys().map(String::as_str)
    }

    pub(super) fn read(
        &self,
        name: &str,
        budget: &Budget,
    ) -> Result<Option<Cow<'a, [u8]>>, InspectError> {
        match self.parts.get(&key(name)) {
            None => Ok(None),
            Some(Data::Plain(data)) => {
                budget.scan(data.len())?;
                Ok(Some(Cow::Borrowed(data)))
            }
            Some(Data::Entry {
                bytes,
                deflated,
                size,
                crc,
            }) => {
                budget.scan(bytes.len())?;
                let data = if *deflated {
                    let data =
                        flate::inflate(bytes, budget.expandable().min(*size)).map_err(|error| {
                            match error {
                                FlateError::Damaged => InspectError::Damaged("a compressed part"),
                                FlateError::OverLimit => InspectError::OverLimit("expanded bytes"),
                            }
                        })?;
                    budget.expand(data.len())?;
                    Cow::Owned(data)
                } else {
                    Cow::Borrowed(*bytes)
                };
                if data.len() != *size || crate::crc32(&data) != *crc {
                    return Err(InspectError::Damaged("the size or checksum of a ZIP entry"));
                }
                Ok(Some(data))
            }
        }
    }
}

fn key(name: &str) -> String {
    name.trim_start_matches('/').to_ascii_lowercase()
}

fn u16_at(bytes: &[u8], at: usize) -> Option<usize> {
    let (field, _) = bytes.get(at..)?.split_first_chunk::<2>()?;
    Some(usize::from(u16::from_le_bytes(*field)))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    let (field, _) = bytes.get(at..)?.split_first_chunk::<4>()?;
    usize::try_from(u32::from_le_bytes(*field)).ok()
}
