use std::io;

use weavon_core::byte_source::ByteSource;

use super::header::{Header, u32s};
use super::{CfbError, CfbFault, CfbLimits};

const MAX_REGULAR: u32 = 0xFFFF_FFFA;
const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
const MINI_SECTOR_LEN: usize = 64;

#[derive(Debug, Clone, Copy)]
pub(super) struct Geometry {
    pub(super) shift: u32,
    pub(super) count: u32,
    source_len: u64,
}

impl Geometry {
    pub(super) fn new(shift: u32, source_len: u64) -> Self {
        let count = (source_len.saturating_sub(1) >> shift).min(u64::from(MAX_REGULAR) + 1);
        Geometry {
            shift,
            count: u32::try_from(count).unwrap_or(MAX_REGULAR),
            source_len,
        }
    }

    pub(super) fn sector_len(&self) -> usize {
        1 << self.shift
    }

    pub(super) fn offset(&self, sector: u32) -> u64 {
        (u64::from(sector) + 1) << self.shift
    }

    fn piece(&self, offset: u64, len: usize) -> Result<Piece, CfbFault> {
        let end = offset.saturating_add(len as u64);
        if end > self.source_len {
            return Err(CfbFault::Truncated);
        }
        Ok(Piece { offset, len })
    }
}

#[derive(Default)]
struct SectorSet(Vec<u64>);

impl SectorSet {
    fn insert(&mut self, sector: u32) -> bool {
        let (word, bit) = (sector as usize / 64, 1u64 << (sector % 64));
        if word >= self.0.len() {
            self.0.resize(word + 1, 0);
        }
        let seen = self.0[word] & bit != 0;
        self.0[word] |= bit;
        !seen
    }

    fn contains(&self, sector: u32) -> bool {
        self.0
            .get(sector as usize / 64)
            .is_some_and(|word| word & (1u64 << (sector % 64)) != 0)
    }
}

pub(super) struct Chain<'t> {
    table: &'t [u32],
    start: u32,
    next: u32,
    sector_count: u32,
    seen: SectorSet,
}

impl<'t> Chain<'t> {
    pub(super) fn new(table: &'t [u32], start: u32, sector_count: u32) -> Self {
        Chain {
            table,
            start,
            next: start,
            sector_count,
            seen: SectorSet::default(),
        }
    }

    fn rewind(&mut self) {
        self.next = self.start;
        self.seen.0.fill(0);
    }

    fn link(&self, sector: u32) -> Option<u32> {
        self.table
            .get(sector as usize)
            .copied()
            .filter(|_| sector < self.sector_count)
    }

    fn check_next_link(&self, link: u32) -> Result<(), CfbFault> {
        if link == END_OF_CHAIN {
            Ok(())
        } else if self.link(link).is_none() {
            Err(CfbFault::SectorOutOfRange { sector: link })
        } else if self.seen.contains(link) {
            Err(CfbFault::ChainLoop { sector: link })
        } else {
            Ok(())
        }
    }
}

impl Iterator for Chain<'_> {
    type Item = Result<u32, CfbFault>;

    fn next(&mut self) -> Option<Self::Item> {
        let sector = self.next;
        if sector == END_OF_CHAIN {
            return None;
        }
        self.next = END_OF_CHAIN;
        let Some(link) = self.link(sector) else {
            return Some(Err(CfbFault::SectorOutOfRange { sector }));
        };
        self.seen.insert(sector);
        if let Err(fault) = self.check_next_link(link) {
            return Some(Err(fault));
        }
        self.next = link;
        Some(Ok(sector))
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Piece {
    pub(super) offset: u64,
    pub(super) len: usize,
}

#[derive(Debug)]
pub(super) struct MiniStream {
    mini_fat: Vec<u32>,
    host_sectors: Vec<u32>,
    mini_sector_count: u32,
    size: u64,
}

pub(super) enum Layout<'s> {
    Regular(&'s [u32]),
    Mini(&'s MiniStream),
}

pub(super) struct Pieces<'s> {
    chain: Chain<'s>,
    layout: Layout<'s>,
    geometry: Geometry,
    size: u64,
    remaining: u64,
}

impl<'s> Pieces<'s> {
    pub(super) fn new(layout: Layout<'s>, geometry: Geometry, start: u32, size: u64) -> Self {
        let chain = match &layout {
            Layout::Regular(fat) => Chain::new(fat, start, geometry.count),
            Layout::Mini(mini) => Chain::new(&mini.mini_fat, start, mini.mini_sector_count),
        };
        Pieces {
            chain,
            layout,
            geometry,
            size,
            remaining: size,
        }
    }

    pub(super) fn rewind(&mut self) {
        self.chain.rewind();
        self.remaining = self.size;
    }

    fn locate(&self, sector: u32, len: usize) -> Result<Piece, CfbFault> {
        match self.layout {
            Layout::Regular(_) => self.geometry.piece(self.geometry.offset(sector), len),
            Layout::Mini(mini) => {
                let at = u64::from(sector) * MINI_SECTOR_LEN as u64;
                let host = at
                    .checked_add(len as u64)
                    .filter(|&end| end <= mini.size)
                    .and_then(|_| usize::try_from(at >> self.geometry.shift).ok())
                    .and_then(|index| mini.host_sectors.get(index))
                    .ok_or(CfbFault::SectorOutOfRange { sector })?;
                let within = at & (self.geometry.sector_len() as u64 - 1);
                self.geometry
                    .piece(self.geometry.offset(*host) + within, len)
            }
        }
    }
}

impl Iterator for Pieces<'_> {
    type Item = Result<Piece, CfbFault>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        let unit = match self.layout {
            Layout::Regular(_) => self.geometry.sector_len(),
            Layout::Mini(_) => MINI_SECTOR_LEN,
        };
        let piece = match self.chain.next() {
            None => Err(CfbFault::ChainTooShort),
            Some(Err(fault)) => Err(fault),
            Some(Ok(sector)) => {
                let len = usize::try_from(self.remaining).map_or(unit, |rest| rest.min(unit));
                self.remaining -= len as u64;
                self.locate(sector, len)
            }
        };
        if piece.is_err() {
            self.remaining = 0;
        }
        Some(piece)
    }
}

pub(super) fn read_exact(
    source: &dyn ByteSource,
    offset: u64,
    buf: &mut [u8],
) -> Result<(), CfbError> {
    source.read_exact_at(offset, buf).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            CfbError::Malformed(CfbFault::Truncated)
        } else {
            CfbError::Io {
                detail: error.to_string(),
            }
        }
    })
}

pub(super) fn read_chain(
    source: &dyn ByteSource,
    geometry: Geometry,
    fat: &[u32],
    start: u32,
    max_sectors: usize,
    too_many: impl Fn() -> CfbError,
) -> Result<Vec<u8>, CfbError> {
    let mut bytes = Vec::new();
    for (index, sector) in Chain::new(fat, start, geometry.count).enumerate() {
        if index == max_sectors {
            return Err(too_many());
        }
        let at = bytes.len();
        bytes.resize(at + geometry.sector_len(), 0);
        read_exact(source, geometry.offset(sector?), &mut bytes[at..])?;
    }
    Ok(bytes)
}

pub(super) fn read_fat(
    source: &dyn ByteSource,
    header: &Header,
    geometry: Geometry,
    limits: &CfbLimits,
) -> Result<Vec<u32>, CfbError> {
    let count = header.fat_sectors;
    if count as usize > limits.max_fat_sectors {
        return Err(CfbError::TooManyFatSectors {
            limit: limits.max_fat_sectors,
        });
    }
    if count > geometry.count {
        return Err(CfbFault::FatCount.into());
    }
    let count = count as usize;
    let mut fat_sectors: Vec<u32> = header.difat.iter().copied().take(count).collect();
    let per_difat = geometry.sector_len() / 4 - 1;
    let mut next = header.first_difat;
    let mut seen = SectorSet::default();
    let mut difat = vec![0; geometry.sector_len()];
    while fat_sectors.len() < count {
        if next >= geometry.count {
            return Err(CfbFault::FatCount.into());
        }
        if !seen.insert(next) {
            return Err(CfbFault::ChainLoop { sector: next }.into());
        }
        read_exact(source, geometry.offset(next), &mut difat)?;
        let wanted = count - fat_sectors.len();
        fat_sectors.extend(u32s(&difat).take(per_difat.min(wanted)));
        next = u32s(&difat).nth(per_difat).unwrap_or(END_OF_CHAIN);
    }

    if let Some(&sector) = fat_sectors.iter().find(|&&sector| sector >= geometry.count) {
        return Err(CfbFault::SectorOutOfRange { sector }.into());
    }
    let mut fat = Vec::new();
    fat.try_reserve_exact(count.saturating_mul(geometry.sector_len() / 4))
        .map_err(|_| CfbError::TooManyFatSectors {
            limit: limits.max_fat_sectors,
        })?;
    let mut sector_bytes = vec![0; geometry.sector_len()];
    for sector in fat_sectors {
        read_exact(source, geometry.offset(sector), &mut sector_bytes)?;
        fat.extend(u32s(&sector_bytes));
    }
    Ok(fat)
}

pub(super) fn read_mini_stream(
    source: &dyn ByteSource,
    geometry: Geometry,
    fat: &[u32],
    first_mini_fat: u32,
    (stream_start, stream_size): (u32, u64),
    limits: &CfbLimits,
) -> Result<MiniStream, CfbError> {
    let mini_fat_bytes = read_chain(
        source,
        geometry,
        fat,
        first_mini_fat,
        limits.max_mini_fat_sectors,
        || CfbError::TooManyFatSectors {
            limit: limits.max_mini_fat_sectors,
        },
    )?;
    let needed =
        usize::try_from(stream_size.div_ceil(geometry.sector_len() as u64)).unwrap_or(usize::MAX);
    let host_sectors = Chain::new(fat, stream_start, geometry.count)
        .take(needed)
        .collect::<Result<Vec<u32>, CfbFault>>()?;
    if host_sectors.len() < needed {
        return Err(CfbFault::ChainTooShort.into());
    }
    let mini_sector_count = stream_size.div_ceil(MINI_SECTOR_LEN as u64);
    Ok(MiniStream {
        mini_fat: u32s(&mini_fat_bytes).collect(),
        host_sectors,
        mini_sector_count: u32::try_from(mini_sector_count).unwrap_or(u32::MAX),
        size: stream_size,
    })
}
