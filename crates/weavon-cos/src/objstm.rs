//! Object streams (ISO 32000-1, 7.5.7) and the cache of decoded ones.

use crate::gather::{Gather as _, Put as _};
use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;

use weavon_core::byte_source::SliceSource;

use crate::cursor::Cursor;
use crate::error::{Fault, Result};
use crate::limits::{CosLimits, Limit};
use crate::object::{Dict, Object};
use crate::parser::parse;
use crate::sort::sorted_by;
use crate::syntax::{Lexer, ParsePolicy, Token};

const CACHE_BYTES: usize = 8 << 20;

fn pair(
    number: Option<Token<'_>>,
    offset: Option<Token<'_>>,
) -> std::result::Result<(u32, usize), &'static str> {
    let (Some(Token::Int(num)), Some(Token::Int(at))) = (number, offset) else {
        return Err("the header of an object stream is not pairs of integers");
    };
    match (u32::try_from(num), usize::try_from(at)) {
        (Ok(num), Ok(at)) => Ok((num, at)),
        _ => Err(cold!("the header of an object stream has a negative value")),
    }
}

/// Why a decoded object stream cannot be indexed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PackedFault {
    /// The header or object count cannot fit in the decoded data.
    Header,
    /// The next pair would exceed the object limit.
    TooMany,
}

/// Offsets in an object stream, in header order and in stable number order.
pub struct PackedIndex {
    first: usize,
    pairs: Vec<(u32, u32)>,
    by_number: Vec<(u32, u32)>,
}

impl PackedIndex {
    /// Indexes the valid pair prefix before `first`.
    ///
    /// # Errors
    ///
    /// Returns [`PackedFault::Header`] for invalid bounds or [`PackedFault::TooMany`]
    /// when reading another pair would exceed `limit`.
    pub fn read(
        data: &[u8],
        first: usize,
        count: usize,
        limit: usize,
    ) -> std::result::Result<Self, PackedFault> {
        let header = data.get(..first).ok_or(PackedFault::Header)?;
        if count > data.len() / 2 + 1 {
            return Err(PackedFault::Header);
        }
        let mut lexer = Lexer::new(header, 0, ParsePolicy::Repair);
        let mut next = || lexer.read_token().ok().flatten();
        let mut pairs = Vec::new();
        for i in 0..count {
            if i >= limit {
                return Err(PackedFault::TooMany);
            }
            let Ok((num, at)) = pair(next(), next()) else {
                break;
            };
            let Ok(at) = u32::try_from(at) else { break };
            pairs.put((num, at));
        }
        pairs.shrink_to_fit();
        let by_number = sorted_by(pairs.clone(), |a, b| a.0.cmp(&b.0));
        Ok(Self {
            first,
            pairs,
            by_number,
        })
    }

    /// Lists the numbers in the order used by a compressed cross-reference entry.
    pub fn numbers(&self) -> impl Iterator<Item = u32> + '_ {
        self.pairs.iter().map(|&(number, _)| number)
    }

    /// Returns the start in decoded data, even if the offset runs past its end.
    /// If the index names another object, the first matching number wins.
    pub fn start(&self, number: u32, index: u32) -> Option<usize> {
        let matches = |&&(n, _): &&(u32, u32)| n == number;
        let &(_, at) = self.pairs.get(index as usize).filter(matches).or_else(|| {
            let first = self.by_number.partition_point(|&(n, _)| n < number);
            self.by_number.get(first).filter(matches)
        })?;
        Some(self.first.saturating_add(at as usize))
    }

    /// Bytes occupied by both tables, excluding the decoded stream.
    pub fn storage_bytes(&self) -> usize {
        std::mem::size_of_val(self.pairs.as_slice())
            + std::mem::size_of_val(self.by_number.as_slice())
    }
}

pub(crate) struct ObjStm {
    data: Vec<u8>,
    offset: u64,
    pub(crate) objects: Vec<(u32, Range<usize>)>,
}

impl ObjStm {
    pub(crate) fn parse(
        data: Vec<u8>,
        dict: &Dict,
        offset: u64,
        limits: &CosLimits,
    ) -> Result<Self> {
        let malformed = |reason| Fault::malformed(offset, reason);
        if !dict.has_name(b"Type", b"ObjStm") {
            return Err(malformed(cold!(
                "a compressed object names a stream that is not an object stream"
            )));
        }
        let count = dict
            .get_int(b"N")
            .and_then(|count| u32::try_from(count).ok());
        let first = dict
            .get_int(b"First")
            .and_then(|first| usize::try_from(first).ok());
        let (Some(count), Some(first)) = (count, first) else {
            return Err(malformed(cold!(
                "an object stream has no valid /N or /First"
            )));
        };
        if count > limits.max_objects {
            return Err(Fault::limit(Limit::Objects));
        }
        let repair = limits.policy == ParsePolicy::Repair;
        let src = SliceSource(data.as_slice());
        let mut cur = Cursor::new(&src, 0, limits);
        let mut header = Vec::new();
        for _ in 0..count {
            let (num, at) = match pair(cur.next_token()?, cur.next_token()?) {
                Ok(pair) => pair,
                Err(_) if repair => break,
                Err(reason) => return Err(malformed(reason)),
            };
            header.put((num, first.saturating_add(at)));
        }
        if !repair && (cur.pos() > first as u64 || first > data.len()) {
            return Err(malformed(cold!(
                "the /First value of an object stream is not between its header and its end"
            )));
        }
        let ends = header.iter().skip(1).map(|&(_, start)| start);
        let objects = header
            .iter()
            .zip(ends.chain([data.len()]))
            .map(|(&(num, start), end)| {
                if start <= end && end <= data.len() {
                    Some((num, start..end))
                } else {
                    repair.then_some((num, start.min(data.len())..data.len()))
                }
            })
            .gather_all()
            .ok_or_else(|| {
                malformed(cold!(
                    "the offsets of an object stream go down or past its end"
                ))
            })?;
        Ok(ObjStm {
            data,
            offset,
            objects,
        })
    }

    pub(crate) fn get(&self, num: u32, index: u32, limits: &CosLimits) -> Result<Object> {
        parse(&self.data[self.range(num, index)?], limits)
    }

    pub(crate) fn range(&self, num: u32, index: u32) -> Result<Range<usize>> {
        match self.objects.get(index as usize) {
            Some((found, range)) if *found == num => Ok(range.clone()),
            _ => Err(Fault::malformed(
                self.offset,
                cold!("the place of a compressed object in its object stream holds another object"),
            )),
        }
    }
}

pub(crate) struct Member {
    pub(crate) objstm: Arc<ObjStm>,
    pub(crate) range: Range<usize>,
}

impl AsRef<[u8]> for Member {
    fn as_ref(&self) -> &[u8] {
        &self.objstm.data[self.range.clone()]
    }
}

#[derive(Default)]
pub(crate) struct ObjStmCache {
    entries: VecDeque<(u32, Arc<ObjStm>)>,
}

impl ObjStmCache {
    pub(crate) fn get(&mut self, num: u32) -> Option<Arc<ObjStm>> {
        let place = self.entries.iter().position(|(found, _)| *found == num)?;
        let entry = self.entries.remove(place)?;
        let objstm = Arc::clone(&entry.1);
        self.entries.push_back(entry);
        Some(objstm)
    }

    pub(crate) fn put(&mut self, num: u32, objstm: Arc<ObjStm>) {
        self.entries.push_back((num, objstm));
        while self.entries.len() > 1
            && self
                .entries
                .iter()
                .map(|(_, objstm)| objstm.data.len())
                .sum::<usize>()
                > CACHE_BYTES
        {
            self.entries.pop_front();
        }
    }
}
