use super::{CfbError, CfbFault, CfbVersion};

pub(super) const HEADER_LEN: usize = 512;
const HEADER_DIFAT_SLOTS: usize = 109;
const SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const LITTLE_ENDIAN: u16 = 0xFFFE;
const MINI_SECTOR_SHIFT: u16 = 6;
pub(super) const MINI_STREAM_CUTOFF: u64 = 4096;

#[derive(Debug, Clone)]
pub(super) struct Header {
    pub(super) version: CfbVersion,
    pub(super) shift: u32,
    pub(super) fat_sectors: u32,
    pub(super) first_directory: u32,
    pub(super) first_mini_fat: u32,
    pub(super) first_difat: u32,
    pub(super) difat: [u32; HEADER_DIFAT_SLOTS],
}

pub(super) fn starts_with_signature(bytes: &[u8]) -> bool {
    bytes.starts_with(&SIGNATURE)
}

pub(super) fn parse(bytes: &[u8; HEADER_LEN]) -> Result<Header, CfbError> {
    if !starts_with_signature(bytes) {
        return Err(CfbError::NotCompoundFile);
    }
    if u16_at(bytes, 0x1C) != LITTLE_ENDIAN {
        return Err(CfbFault::ByteOrder.into());
    }
    let major = u16_at(bytes, 0x1A);
    let sector_shift = u16_at(bytes, 0x1E);
    let version = match (major, sector_shift) {
        (3, 9) => CfbVersion::V3,
        (4, 12) => CfbVersion::V4,
        _ => {
            return Err(CfbError::UnsupportedVersion {
                major,
                sector_shift,
            });
        }
    };
    if u16_at(bytes, 0x20) != MINI_SECTOR_SHIFT {
        return Err(CfbFault::MiniSectorShift.into());
    }
    if u64::from(u32_at(bytes, 0x38)) != MINI_STREAM_CUTOFF {
        return Err(CfbFault::MiniStreamCutoff.into());
    }
    let mut difat = [0; HEADER_DIFAT_SLOTS];
    for (slot, value) in difat.iter_mut().zip(u32s(&bytes[0x4C..])) {
        *slot = value;
    }
    Ok(Header {
        version,
        shift: u32::from(sector_shift),
        fat_sectors: u32_at(bytes, 0x2C),
        first_directory: u32_at(bytes, 0x30),
        first_mini_fat: u32_at(bytes, 0x3C),
        first_difat: u32_at(bytes, 0x44),
        difat,
    })
}

pub(super) fn u16_at(bytes: &[u8], at: usize) -> u16 {
    let mut le = [0; 2];
    if let Some(field) = bytes.get(at..at + 2) {
        le.copy_from_slice(field);
    }
    u16::from_le_bytes(le)
}

pub(super) fn u32_at(bytes: &[u8], at: usize) -> u32 {
    let mut le = [0; 4];
    if let Some(field) = bytes.get(at..at + 4) {
        le.copy_from_slice(field);
    }
    u32::from_le_bytes(le)
}

pub(super) fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut le = [0; 8];
    if let Some(field) = bytes.get(at..at + 8) {
        le.copy_from_slice(field);
    }
    u64::from_le_bytes(le)
}

pub(super) fn u32s(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
}
