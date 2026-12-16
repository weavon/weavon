//! Object streams (ISO 32000-1, 7.5.7) and the cache of decoded ones.

use std::collections::VecDeque;
use std::sync::Arc;

use weavon_core::byte_source::SliceSource;

use crate::cursor::Cursor;
use crate::error::{CosError, Result};
use crate::lexer::{Token, next_token};
use crate::limits::{CosLimits, Limit};
use crate::object::{Dict, Object};
use crate::parser::Parser;

/// The decoded bytes that the cache keeps. The newest object stream stays
/// in the cache even when it alone passes this size.
const CACHE_BYTES: usize = 8 << 20;

/// A decoded object stream, with the number and offset of each object in
/// it.
pub(crate) struct ObjStm {
    data: Vec<u8>,
    first: u64,
    pub(crate) objects: Vec<(u32, u64)>,
}

impl ObjStm {
    /// Reads the header of the decoded data of an object stream.
    pub(crate) fn parse(
        data: Vec<u8>,
        dict: &Dict,
        offset: u64,
        limits: &CosLimits,
    ) -> Result<Self> {
        let malformed = |reason| CosError::malformed(offset, reason);
        if !dict.has_name(b"Type", b"ObjStm") {
            return Err(malformed(
                "a compressed object names a stream that is not an object stream",
            ));
        }
        let count = dict
            .get_int(b"N")
            .and_then(|count| u32::try_from(count).ok());
        let first = dict
            .get_int(b"First")
            .and_then(|first| u64::try_from(first).ok());
        let (Some(count), Some(first)) = (count, first) else {
            return Err(malformed("an object stream has no valid /N or /First"));
        };
        if count > limits.max_objects {
            return Err(CosError::Limit(Limit::Objects));
        }
        let src = SliceSource(data.as_slice());
        let mut cur = Cursor::new(&src, 0);
        let mut objects = Vec::new();
        for _ in 0..count {
            let pair = (next_token(&mut cur, limits)?, next_token(&mut cur, limits)?);
            let (Some(Token::Int(num)), Some(Token::Int(at))) = pair else {
                return Err(malformed(
                    "the header of an object stream is not pairs of integers",
                ));
            };
            let (Ok(num), Ok(at)) = (u32::try_from(num), u64::try_from(at)) else {
                return Err(malformed(
                    "the header of an object stream has a negative value",
                ));
            };
            objects.push((num, at));
        }
        Ok(ObjStm {
            data,
            first,
            objects,
        })
    }

    /// Returns object `num`, which the cross-reference entry puts at place
    /// `index`. A wrong place falls back to a search of the header. An
    /// object that the stream does not hold is null.
    pub(crate) fn get(&self, num: u32, index: u32, limits: &CosLimits) -> Result<Object> {
        let at_index = self
            .objects
            .get(index as usize)
            .filter(|(found, _)| *found == num);
        let Some(&(_, at)) =
            at_index.or_else(|| self.objects.iter().find(|(found, _)| *found == num))
        else {
            return Ok(Object::Null);
        };
        let src = SliceSource(self.data.as_slice());
        let mut cur = Cursor::new(&src, self.first.saturating_add(at));
        Parser::new(&mut cur, limits).object(0)
    }
}

/// The object streams that were decoded last, newest at the back.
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
