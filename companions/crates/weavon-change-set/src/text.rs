use crate::{Buf, D, Error, R};
use alloc::{string::String, vec::Vec};
use core::fmt;
use weavon_base::{BudgetError, Fuel, hash::Sha256, reserve_bounded};

pub(crate) struct Text<'f> {
    out: Buf,
    fuel: &'f mut Fuel,
    error: Option<BudgetError>,
}

impl fmt::Write for Text<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let charged = self
            .fuel
            .step(s.len())
            .and_then(|()| self.out.extend_from_slice(s.as_bytes(), self.fuel));
        charged.map_err(|e| {
            self.error = Some(e);
            fmt::Error
        })
    }
}

/// Collect formatted text and charge each byte.
pub(crate) fn text(fuel: &mut Fuel, write: impl FnOnce(&mut Text<'_>) -> fmt::Result) -> R<String> {
    let mut w = Text {
        out: Buf::new(),
        fuel,
        error: None,
    };
    match (write(&mut w), w.error) {
        (Ok(()), _) => String::from_utf8(w.out.into_vec()).map_err(|_| Error::Invalid),
        (Err(_), Some(e)) => Err(e.into()),
        (Err(_), None) => Err(Error::Invalid),
    }
}

pub(crate) fn own(s: &str, f: &mut Fuel) -> R<String> {
    f.step(s.len())?;
    let mut out = Vec::new();
    reserve_bounded(&mut out, s.len(), f)?;
    out.extend_from_slice(s.as_bytes());
    String::from_utf8(out).map_err(|_| Error::Invalid)
}

pub(crate) fn hash(bytes: &[u8], f: &mut Fuel) -> R<D> {
    f.step(bytes.len())?;
    Ok(Sha256::digest(bytes))
}

/// A name that is one path component on each file system and one RFC 11 file ID.
pub(crate) fn managed(s: &str) -> bool {
    (1..=126).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && !s.ends_with('.')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

/// The `ItemId` form of RFC 11. It needs no JSON escape.
pub(crate) fn item(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:/-".contains(&c))
}

fn rounds(n: usize) -> usize {
    n.max(1).ilog2() as usize + 1
}

/// The sorted lowercase names. Two names that differ only in case are one file.
pub(crate) fn fold<'a>(
    names: impl ExactSizeIterator<Item = &'a str>,
    f: &mut Fuel,
) -> R<Vec<String>> {
    let mut out = Vec::new();
    let rounds = rounds(names.len());
    reserve_bounded(&mut out, names.len(), f)?;
    for name in names {
        f.step(name.len().saturating_mul(rounds))?;
        let mut name = own(name, f)?;
        name.make_ascii_lowercase();
        out.push(name);
    }
    out.sort_unstable();
    if out.windows(2).any(|w| w[0] == w[1]) {
        return Err(Error::Alias);
    }
    Ok(out)
}

pub(crate) fn holds(folded: &[String], name: &str, f: &mut Fuel) -> R<bool> {
    f.step(name.len().saturating_mul(rounds(folded.len())))?;
    let name = || name.bytes().map(|b| b.to_ascii_lowercase());
    Ok(folded.binary_search_by(|x| x.bytes().cmp(name())).is_ok())
}
