//! The formatted pages. Each page gives the property modifiers
//! for ranges of bytes of the `WordDocument` stream.

use crate::bytes::{index, slice, u16_at};

use super::fib::Span;
use super::plc::Plc;

const PAGE: usize = 512;

#[derive(Debug, Clone, Copy)]
pub(super) struct Pages<'a> {
    stream: &'a [u8],
    pages: Plc<'a>,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ParagraphRun<'a> {
    pub(super) style: u16,
    pub(super) sprms: &'a [u8],
}

impl<'a> Pages<'a> {
    pub(super) fn new(stream: &'a [u8], pages: &'a [u8]) -> Self {
        const PAGE_NUMBER: usize = 4;
        Pages {
            stream,
            pages: Plc::new(pages, PAGE_NUMBER),
        }
    }

    fn find(&self, offset: u32, item_size: usize) -> Option<(&'a [u8], Span, &'a [u8])> {
        const PAGE_NUMBER_BITS: u32 = 0x3F_FFFF;
        let number = self.pages.item_u32(self.pages.find(offset)?)?;
        let at = index(number & PAGE_NUMBER_BITS).checked_mul(PAGE)?;
        let page = slice(self.stream, at, PAGE)?;
        let count = usize::from(*page.last()?);
        let runs = Plc::with_len(page, count, item_size);
        let run = runs.find(offset)?;
        Some((page, runs.range(run)?, runs.item(run)?))
    }

    pub(super) fn characters(&self, offset: u32) -> (Span, &'a [u8]) {
        let alone = Span {
            start: offset,
            end: offset.saturating_add(1),
        };
        let Some((page, span, item)) = self.find(offset, 1) else {
            return (alone, &[]);
        };
        let at = usize::from(item.first().copied().unwrap_or_default()) * 2;
        let sprms = if at == 0 {
            None
        } else {
            page.get(at)
                .and_then(|&len| slice(page, at + 1, len.into()))
        };
        (span, sprms.unwrap_or_default())
    }

    pub(super) fn paragraph(&self, offset: u32) -> ParagraphRun<'a> {
        const ITEM: usize = 13;
        self.find(offset, ITEM)
            .and_then(|(page, _, item)| paragraph_run(page, usize::from(*item.first()?) * 2))
            .unwrap_or_default()
    }
}

/// Reads the `PapxInFkp` structure at `at`.
fn paragraph_run(page: &[u8], at: usize) -> Option<ParagraphRun<'_>> {
    if at == 0 {
        return None;
    }
    let words = usize::from(*page.get(at)?);
    let properties = if words == 0 {
        let words = usize::from(*page.get(at + 1)?);
        slice(page, at + 2, words * 2)?
    } else {
        slice(page, at + 1, words * 2 - 1)?
    };
    Some(ParagraphRun {
        style: u16_at(properties, 0)?,
        sprms: properties.get(2..)?,
    })
}
