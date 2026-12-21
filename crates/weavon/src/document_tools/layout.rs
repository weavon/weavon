use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use weavon_ast::{Block, Pandoc};
use weavon_core::locator::Part;
use weavon_core::{CancelToken, CompatMode, Context, ConversionLimits, Error};

use crate::parts::{self, sheets};
use crate::pipeline::ReadDocument;

pub(super) enum Places {
    Blocks(Vec<Part>),
    Pages(OnceLock<Pages>),
    Sheets(OnceLock<Workbook>),
}

pub(super) struct Pages {
    pub(super) parts: Vec<Part>,
    pub(super) blocks: Vec<Block>,
    pub(super) of_document: Vec<Option<Part>>,
}

pub(super) struct Workbook {
    pub(super) sheets: Vec<sheets::Sheet>,
    pub(super) of_document: Vec<Option<Part>>,
}

#[derive(Clone, Copy)]
pub(super) enum Layout<'a> {
    Blocks(&'a [Part]),
    Pages(&'a Pages),
    Sheets(&'a Workbook),
}

pub(super) struct ReadAgain {
    pub(super) bytes: Vec<u8>,
    pub(super) limits: ConversionLimits,
    pub(super) cancel: Option<CancelToken>,
    pub(super) time_budget: Option<Duration>,
}

pub(super) enum Found {
    Blocks(Range<usize>),
    /// A part of the blocks, with its text.
    Clauses(Range<usize>, String),
    Cells(String),
}

impl<'a> Layout<'a> {
    pub(super) fn parts(self) -> &'a [Part] {
        match self {
            Layout::Blocks(parts) => parts,
            Layout::Pages(pages) => &pages.parts,
            Layout::Sheets(_) => &[],
        }
    }

    pub(super) fn part(self, index: usize) -> Option<&'a Part> {
        match self {
            Layout::Blocks(parts) => parts.get(index),
            Layout::Pages(Pages { of_document, .. })
            | Layout::Sheets(Workbook { of_document, .. }) => of_document.get(index)?.as_ref(),
        }
    }

    pub(super) fn blocks(self, part: &Part, found: &Found) -> Vec<usize> {
        let indices = |of_document: &[Option<Part>], named: &dyn Fn(&Part) -> bool| {
            let blocks = (0..).zip(of_document);
            let named = blocks.filter(|(_, part)| part.as_ref().is_some_and(named));
            named.map(|(index, _)| index).collect()
        };
        match (self, found, part) {
            (Layout::Blocks(_), Found::Blocks(parts) | Found::Clauses(parts, _), _) => {
                parts.clone().collect()
            }
            (Layout::Pages(pages), Found::Blocks(parts) | Found::Clauses(parts, _), _) => {
                let parts: HashSet<&Part> = pages.parts[parts.clone()].iter().collect();
                indices(&pages.of_document, &|part| parts.contains(part))
            }
            (Layout::Sheets(book), Found::Cells(_), Part::Range { range: wanted }) => indices(
                &book.of_document,
                &|part| matches!(part, Part::Range { range } if sheets::overlap(range, wanted)),
            ),
            _ => Vec::new(),
        }
    }
}

impl Workbook {
    pub(super) fn new(sheets: Vec<sheets::Sheet>, blocks: &[Block]) -> Self {
        let mut used = sheets.iter().map(sheets::Sheet::used);
        let mut range = None;
        let of_document = blocks
            .iter()
            .map(|block| {
                if matches!(block, Block::Header(_)) {
                    range = used.next().flatten();
                }
                range.clone().map(|range| Part::Range { range })
            })
            .collect();
        Workbook {
            sheets,
            of_document,
        }
    }
}

impl ReadAgain {
    pub(super) fn new(cx: &Context) -> Self {
        ReadAgain {
            bytes: Vec::new(),
            limits: cx.conversion_limits(),
            cancel: cx.cancel_token().cloned(),
            time_budget: cx
                .deadline()
                .map(|deadline| deadline.saturating_duration_since(Instant::now())),
        }
    }

    pub(super) fn context(&self) -> Context {
        let mut cx = Context::pure();
        cx.set_compat_mode(CompatMode::Native);
        cx.set_conversion_limits(self.limits);
        cx.set_cancel_token(self.cancel.clone());
        cx.set_deadline(
            self.time_budget
                .and_then(|time| Instant::now().checked_add(time)),
        );
        cx
    }
}

pub(super) fn get_or_read<T>(
    cell: &OnceLock<T>,
    read: impl FnOnce() -> Result<T, Error>,
) -> Result<&T, Error> {
    match cell.get() {
        Some(value) => Ok(value),
        None => {
            let value = read()?;
            Ok(cell.get_or_init(|| value))
        }
    }
}

pub(super) fn read_ods(bytes: &[u8], cx: &Context) -> Result<(ReadDocument, Workbook), Error> {
    let sheets = sheets::read("ods", bytes, cx)?;
    let mut empty_left = cx.limits.max_table_cells;
    let mut document = Pandoc::default();
    for sheet in &sheets {
        cx.check_deadline()?;
        document.blocks.extend(sheet.blocks(&mut empty_left)?);
    }
    let workbook = Workbook::new(sheets, &document.blocks);
    let text = None;
    Ok((ReadDocument { document, text }, workbook))
}

/// Gives each block of a PDF document the part of the page block with the same
/// text. The structure tree and the repeated page headers can divide the
/// document in a different way than its pages, so a text that the two
/// divisions do not have equally often gets no part.
pub(super) fn places_of_equal_texts(
    blocks: &[Block],
    parts: &[Part],
    page_blocks: &[Block],
) -> Vec<Option<Part>> {
    let key = |block: &Block| {
        let mut text = parts::block_text(block);
        text.retain(|c| !c.is_whitespace());
        text
    };
    let mut places: HashMap<String, (Vec<usize>, Vec<&Part>)> = HashMap::new();
    for (index, block) in blocks.iter().enumerate() {
        places.entry(key(block)).or_default().0.push(index);
    }
    for (part, block) in parts.iter().zip(page_blocks) {
        if let Some((_, found)) = places.get_mut(&key(block)) {
            found.push(part);
        }
    }
    let mut of_document = vec![None; blocks.len()];
    for (indices, found) in places.into_values() {
        if indices.len() == found.len() {
            for (index, part) in indices.into_iter().zip(found) {
                of_document[index] = Some(part.clone());
            }
        }
    }
    of_document
}
