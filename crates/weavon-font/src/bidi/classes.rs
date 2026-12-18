use unicode_bidi::BidiClass::{
    self, AL, AN, B, BN, CS, EN, ES, ET, FSI, L, LRE, LRI, LRO, NSM, ON, PDF, PDI, R, RLE, RLI,
    RLO, S, WS,
};

pub(crate) const NUMBER_BITS: u32 = 5;
pub(crate) const BLOCK_BITS: u32 = u16::BITS - NUMBER_BITS;
pub(crate) const BLOCK_MASK: u32 = (1 << BLOCK_BITS) - 1;

pub(crate) const BY_NUMBER: [BidiClass; 23] = [
    AL, AN, B, BN, CS, EN, ES, ET, FSI, L, LRE, LRI, LRO, NSM, ON, PDF, PDI, R, RLE, RLI, RLO, S,
    WS,
];

const _: () = assert!(BY_NUMBER.len() <= 1 << NUMBER_BITS);
