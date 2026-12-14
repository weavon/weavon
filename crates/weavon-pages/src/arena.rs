use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::mem;

use crate::page::{Page, PageSummary};

/// The storage where a [`PageArena`] writes the pages that do not fit its
/// memory budget.
///
/// Each type that can read, write and seek is a spill store, for example a
/// temporary file or an `io::Cursor<Vec<u8>>`. The arena does no file access
/// of its own.
pub trait SpillStore: Read + Write + Seek + Send {}

impl<T: Read + Write + Seek + Send> SpillStore for T {}

/// A list of pages that keeps at most a budget of bytes of pages in memory.
///
/// The arena keeps the [`PageSummary`] of each page in memory. It keeps a
/// page itself in its cache while the estimated bytes of all cached pages
/// ([`Page::estimated_bytes`]) stay within the budget. Before a new page
/// would go over the budget, the arena moves the oldest cached pages to its
/// spill store. It writes each page to the store at most once.
///
/// An arena with no spill store returns an error of the kind
/// [`io::ErrorKind::OutOfMemory`] for a page that does not fit.
pub struct PageArena {
    budget: usize,
    summaries: Vec<PageSummary>,
    slots: Vec<Slot>,
    oldest_first: VecDeque<usize>,
    cached_bytes: usize,
    spill: Option<Spill>,
}

struct Cached {
    page: Page,
    bytes: usize,
}

#[derive(Clone, Copy)]
struct Extent {
    offset: u64,
    len: usize,
}

enum Slot {
    Memory(Cached),
    Spilled(Extent),
    Both(Cached, Extent),
}

struct Spill {
    store: Box<dyn SpillStore>,
    end: u64,
    pages: usize,
}

impl Spill {
    fn write(&mut self, page: &Page) -> io::Result<Extent> {
        let bytes = page.encode().map_err(invalid_input)?;
        let end = u64::try_from(bytes.len())
            .ok()
            .and_then(|len| self.end.checked_add(len))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::FileTooLarge,
                    "the spill store would pass u64::MAX bytes",
                )
            })?;
        self.store.seek(SeekFrom::Start(self.end))?;
        self.store.write_all(&bytes)?;
        self.store.flush()?;
        let extent = Extent {
            offset: self.end,
            len: bytes.len(),
        };
        self.end = end;
        self.pages += 1;
        Ok(extent)
    }

    fn read(&mut self, extent: Extent) -> io::Result<Page> {
        self.store.seek(SeekFrom::Start(extent.offset))?;
        let mut bytes = vec![0; extent.len];
        self.store.read_exact(&mut bytes)?;
        Page::decode(&bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }
}

impl PageArena {
    /// An arena with no spill store. All pages together must fit the budget.
    pub fn new(memory_budget_bytes: usize) -> Self {
        Self {
            budget: memory_budget_bytes,
            summaries: Vec::new(),
            slots: Vec::new(),
            oldest_first: VecDeque::new(),
            cached_bytes: 0,
            spill: None,
        }
    }

    /// An arena that writes the pages that do not fit the budget to the
    /// store. The arena writes from the start of the store.
    pub fn with_spill(memory_budget_bytes: usize, store: impl SpillStore + 'static) -> Self {
        Self {
            spill: Some(Spill {
                store: Box::new(store),
                end: 0,
                pages: 0,
            }),
            ..Self::new(memory_budget_bytes)
        }
    }

    /// Adds a page and returns its index. A page that breaks a rule of
    /// [`Page::validate`] gives an error of the kind
    /// [`io::ErrorKind::InvalidInput`]. On an error, the arena does not hold
    /// the page, and each page from before stays readable.
    pub fn push(&mut self, page: Page) -> io::Result<usize> {
        page.validate().map_err(invalid_input)?;
        let summary = page.summary();
        let bytes = page.estimated_bytes();
        let slot = if bytes <= self.budget {
            self.make_room(bytes)?;
            self.cache(self.slots.len(), bytes);
            Slot::Memory(Cached { page, bytes })
        } else {
            Slot::Spilled(self.spill()?.write(&page)?)
        };
        self.slots.push(slot);
        self.summaries.push(summary);
        Ok(self.slots.len() - 1)
    }

    /// The number of pages.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// Whether the arena has no page.
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// The summary of the page at this index.
    pub fn summary(&self, index: usize) -> Option<&PageSummary> {
        self.summaries.get(index)
    }

    /// The summary of each page, in the order of the pages.
    pub fn summaries(&self) -> &[PageSummary] {
        &self.summaries
    }

    /// A copy of the page at this index. A page from the spill store goes
    /// into the cache when it fits the budget and the arena can move older
    /// pages to the store to make room. The error kind is
    /// [`io::ErrorKind::NotFound`] for an index with no page, and
    /// [`io::ErrorKind::InvalidData`] when the bytes in the spill store do
    /// not decode. A failed read of the store gives the error of the store.
    pub fn get(&mut self, index: usize) -> io::Result<Page> {
        let extent = match self.slots.get(index) {
            None => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "no page at this index",
                ));
            }
            Some(Slot::Memory(cached) | Slot::Both(cached, _)) => return Ok(cached.page.clone()),
            Some(Slot::Spilled(extent)) => *extent,
        };
        let page = self.spill()?.read(extent)?;
        let bytes = page.estimated_bytes();
        if bytes <= self.budget && self.make_room(bytes).is_ok() {
            self.cache(index, bytes);
            self.slots[index] = Slot::Both(
                Cached {
                    page: page.clone(),
                    bytes,
                },
                extent,
            );
        }
        Ok(page)
    }

    /// Each page in order. A page from the spill store does not go into the
    /// cache, so the memory of the arena does not grow.
    pub fn iter(&mut self) -> impl Iterator<Item = io::Result<Page>> + '_ {
        (0..self.slots.len()).map(move |index| {
            let extent = match &self.slots[index] {
                Slot::Memory(cached) | Slot::Both(cached, _) => return Ok(cached.page.clone()),
                Slot::Spilled(extent) => *extent,
            };
            self.spill()?.read(extent)
        })
    }

    /// The estimated bytes of the cached pages. It is never more than the
    /// budget.
    pub fn cached_bytes(&self) -> usize {
        self.cached_bytes
    }

    /// The number of pages in the spill store.
    pub fn spilled_pages(&self) -> usize {
        self.spill.as_ref().map_or(0, |spill| spill.pages)
    }

    fn spill(&mut self) -> io::Result<&mut Spill> {
        self.spill.as_mut().ok_or_else(no_spill_store)
    }

    fn cache(&mut self, index: usize, bytes: usize) {
        self.cached_bytes += bytes;
        self.oldest_first.push_back(index);
    }

    fn make_room(&mut self, bytes: usize) -> io::Result<()> {
        while self.cached_bytes.saturating_add(bytes) > self.budget {
            let Some(&oldest) = self.oldest_first.front() else {
                break;
            };
            self.evict(oldest)?;
            self.oldest_first.pop_front();
        }
        Ok(())
    }

    fn evict(&mut self, index: usize) -> io::Result<()> {
        let extent = match &self.slots[index] {
            Slot::Memory(cached) => self
                .spill
                .as_mut()
                .ok_or_else(no_spill_store)?
                .write(&cached.page)?,
            Slot::Both(_, extent) => *extent,
            Slot::Spilled(_) => return Ok(()),
        };
        if let Slot::Memory(cached) | Slot::Both(cached, _) =
            mem::replace(&mut self.slots[index], Slot::Spilled(extent))
        {
            self.cached_bytes -= cached.bytes;
        }
        Ok(())
    }
}

fn invalid_input(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, error)
}

fn no_spill_store() -> io::Error {
    io::Error::new(
        io::ErrorKind::OutOfMemory,
        "the page does not fit the memory budget, and the arena has no spill store",
    )
}

impl fmt::Debug for PageArena {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PageArena")
            .field("pages", &self.len())
            .field("budget", &self.budget)
            .field("cached_bytes", &self.cached_bytes)
            .field("spilled_pages", &self.spilled_pages())
            .finish_non_exhaustive()
    }
}
