use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

const LC: usize = 2;
const NUM_STATES: usize = 12;
const BIT_MODEL_BITS: u32 = 11;
const PROB_INIT: u16 = 1 << (BIT_MODEL_BITS - 1);
const MOVE_BITS: u32 = 5;
const MATCH_MIN_LEN: usize = 2;
const ALIGN_BITS: u32 = 4;
const END_POS_MODEL_INDEX: u32 = 14;

static HAS_RUN: AtomicBool = AtomicBool::new(false);

/// Returns `true` when this process has unpacked an LZMA stream.
#[doc(hidden)]
pub fn lzma_has_run() -> bool {
    HAS_RUN.load(Ordering::Relaxed)
}

/// Decompresses the first `limit` bytes of a clean-room LZMA1 (`lc=2, lp=0, pb=0`)
/// stream from `weavon_buildutil::lzma_compress`.
#[inline(never)]
pub fn lzma_decompress_prefix(data: &[u8], limit: usize) -> Option<Vec<u8>> {
    let raw_len = u32::from_le_bytes(data.get(0..4)?.try_into().ok()?) as usize;
    let target_len = limit.min(raw_len);
    if target_len == 0 {
        return Some(Vec::new());
    }
    HAS_RUN.store(true, Ordering::Relaxed);
    let payload = data.get(4..)?;
    let mut rpos = 0usize;
    let mut code = 0u32;
    for _ in 0..4 {
        code = (code << 8) | u32::from(payload.get(rpos).copied().unwrap_or(0));
        rpos += 1;
    }
    let range = 0xFFFF_FFFFu32;

    let mut dec = Dec {
        payload,
        rpos,
        range,
        code,
    };
    let mut probs = Probs::new();
    let mut state = 0usize;
    let mut reps = [0usize; 4];
    let mut out = Vec::with_capacity(target_len);

    while out.len() < target_len {
        if dec.bit(&mut probs.is_match[state]) == 0 {
            decode_literal(&mut dec, &mut probs.lit, &mut out, state, reps[0])?;
            state = match state {
                0..=3 => 0,
                4..=9 => state - 3,
                _ => state - 6,
            };
        } else {
            decode_match(
                &mut dec, &mut probs, &mut out, &mut state, &mut reps, target_len,
            )?;
        }
    }
    Some(out)
}

struct Dec<'a> {
    payload: &'a [u8],
    rpos: usize,
    range: u32,
    code: u32,
}

impl Dec<'_> {
    fn bit(&mut self, prob: &mut u16) -> u32 {
        self.tree_bits(std::slice::from_mut(prob), 0, 0) as u32
    }

    #[cfg_attr(weavon_dist, optimize(speed))]
    fn tree_bits(&mut self, probs: &mut [u16], mut node: usize, end_node: usize) -> usize {
        let (mut range, mut code) = (self.range, self.code);
        while let Some(prob) = probs.get_mut(node) {
            let p = u32::from(*prob);
            let bound = (range >> BIT_MODEL_BITS) * p;
            node <<= 1;
            if code < bound {
                range = bound;
                *prob = (p + (((1 << BIT_MODEL_BITS) - p) >> MOVE_BITS)) as u16;
            } else {
                range -= bound;
                code -= bound;
                *prob = (p - (p >> MOVE_BITS)) as u16;
                node |= 1;
            }
            if range < (1 << 24) {
                range <<= 8;
                code = (code << 8) | u32::from(self.payload.get(self.rpos).copied().unwrap_or(0));
                self.rpos += 1;
            }
            if node >= end_node {
                break;
            }
        }
        (self.range, self.code) = (range, code);
        node
    }

    fn tree(&mut self, probs: &mut [u16], bits: u32) -> u32 {
        (self.tree_bits(probs, 1, 1 << bits) - (1 << bits)) as u32
    }

    fn rev_tree(&mut self, probs: &mut [u16], start: usize, bits: u32) -> u32 {
        let probs = probs.get_mut(start..).unwrap_or_default();
        (self.tree_bits(probs, 1, 1 << bits) as u32).reverse_bits() >> (31 - bits) >> 1
    }

    #[inline(always)]
    fn direct_bits(&mut self, bits: u32) -> u32 {
        let mut value = 0u32;
        for _ in 0..bits {
            self.range >>= 1;
            self.code = self.code.wrapping_sub(self.range);
            let t = 0u32.wrapping_sub(self.code >> 31);
            self.code = self.code.wrapping_add(self.range & t);
            value = (value << 1) | (1 - (t & 1));
            if self.range < (1 << 24) {
                self.range <<= 8;
                self.code =
                    (self.code << 8) | u32::from(self.payload.get(self.rpos).copied().unwrap_or(0));
                self.rpos += 1;
            }
        }
        value
    }

    fn len(
        &mut self,
        choice: &mut [u16; 2],
        low: &mut [u16; 8],
        mid: &mut [u16; 8],
        high: &mut [u16; 256],
    ) -> usize {
        let l = if self.bit(&mut choice[0]) == 0 {
            self.tree(low, 3) as usize
        } else if self.bit(&mut choice[1]) == 0 {
            8 + self.tree(mid, 3) as usize
        } else {
            16 + self.tree(high, 8) as usize
        };
        l + MATCH_MIN_LEN
    }
}

struct Probs {
    is_match: [u16; NUM_STATES],
    is_rep: [u16; NUM_STATES],
    is_rep_g0: [u16; NUM_STATES],
    is_rep_g1: [u16; NUM_STATES],
    is_rep_g2: [u16; NUM_STATES],
    is_rep0_long: [u16; NUM_STATES],
    pos_slot: [[u16; 64]; 4],
    spec_pos: [u16; 128 - 14 + 1],
    align: [u16; 16],
    len_choice: [u16; 2],
    len_low: [u16; 8],
    len_mid: [u16; 8],
    len_high: [u16; 256],
    rep_len_choice: [u16; 2],
    rep_len_low: [u16; 8],
    rep_len_mid: [u16; 8],
    rep_len_high: [u16; 256],
    lit: Vec<u16>,
}

impl Probs {
    fn new() -> Self {
        Self {
            is_match: [PROB_INIT; NUM_STATES],
            is_rep: [PROB_INIT; NUM_STATES],
            is_rep_g0: [PROB_INIT; NUM_STATES],
            is_rep_g1: [PROB_INIT; NUM_STATES],
            is_rep_g2: [PROB_INIT; NUM_STATES],
            is_rep0_long: [PROB_INIT; NUM_STATES],
            pos_slot: [[PROB_INIT; 64]; 4],
            spec_pos: [PROB_INIT; 128 - 14 + 1],
            align: [PROB_INIT; 16],
            len_choice: [PROB_INIT; 2],
            len_low: [PROB_INIT; 8],
            len_mid: [PROB_INIT; 8],
            len_high: [PROB_INIT; 256],
            rep_len_choice: [PROB_INIT; 2],
            rep_len_low: [PROB_INIT; 8],
            rep_len_mid: [PROB_INIT; 8],
            rep_len_high: [PROB_INIT; 256],
            lit: vec![PROB_INIT; 0x300 << LC],
        }
    }
}

#[inline(always)]
fn decode_literal(
    dec: &mut Dec<'_>,
    lit: &mut [u16],
    out: &mut Vec<u8>,
    state: usize,
    rep0: usize,
) -> Option<()> {
    let prev_byte = out.last().copied().unwrap_or(0);
    let lit_ctx = (usize::from(prev_byte) >> (8 - LC)) * 0x300;
    let mut sym = 1usize;
    if state >= 7 {
        let mut match_byte = u32::from(*out.get(out.len().checked_sub(rep0 + 1)?)?);
        while sym < 0x100 {
            let match_bit = (match_byte >> 7) & 1;
            match_byte <<= 1;
            let bit = dec.bit(lit.get_mut(lit_ctx + ((1 + match_bit as usize) << 8) + sym)?);
            sym = (sym << 1) | (bit as usize);
            if match_bit != bit {
                break;
            }
        }
    }
    if sym < 0x100 {
        sym = dec.tree_bits(lit.get_mut(lit_ctx..)?, sym, 0x100);
    }
    out.push(sym as u8);
    Some(())
}

#[inline(always)]
fn decode_match(
    dec: &mut Dec<'_>,
    probs: &mut Probs,
    out: &mut Vec<u8>,
    state: &mut usize,
    reps: &mut [usize; 4],
    target_len: usize,
) -> Option<()> {
    let len = if dec.bit(&mut probs.is_rep[*state]) != 0 {
        if dec.bit(&mut probs.is_rep_g0[*state]) == 0 {
            if dec.bit(&mut probs.is_rep0_long[*state]) == 0 {
                let b = *out.get(out.len().checked_sub(reps[0] + 1)?)?;
                out.push(b);
                *state = if *state < 7 { 9 } else { 11 };
                return Some(());
            }
        } else {
            let d = if dec.bit(&mut probs.is_rep_g1[*state]) == 0 {
                reps[1]
            } else if dec.bit(&mut probs.is_rep_g2[*state]) == 0 {
                let d = reps[2];
                reps[2] = reps[1];
                d
            } else {
                let d = reps[3];
                reps[3] = reps[2];
                reps[2] = reps[1];
                d
            };
            reps[1] = reps[0];
            reps[0] = d;
        }
        *state = if *state < 7 { 8 } else { 11 };
        dec.len(
            &mut probs.rep_len_choice,
            &mut probs.rep_len_low,
            &mut probs.rep_len_mid,
            &mut probs.rep_len_high,
        )
    } else {
        reps[3] = reps[2];
        reps[2] = reps[1];
        reps[1] = reps[0];
        let l = dec.len(
            &mut probs.len_choice,
            &mut probs.len_low,
            &mut probs.len_mid,
            &mut probs.len_high,
        );
        *state = if *state < 7 { 7 } else { 10 };
        reps[0] = decode_distance(dec, probs, l) as usize;
        l
    };
    let dist = reps[0] + 1;
    if dist > out.len() {
        return None;
    }
    let start = out.len() - dist;
    let mut left = len.min(target_len - out.len());
    while left > 0 {
        let count = left.min(out.len() - start);
        out.extend_from_within(start..start + count);
        left -= count;
    }
    Some(())
}

#[inline(always)]
fn decode_distance(dec: &mut Dec<'_>, probs: &mut Probs, len: usize) -> u32 {
    let lts = (len - MATCH_MIN_LEN).min(3);
    let slot = dec.tree(&mut probs.pos_slot[lts], 6);
    if slot < 4 {
        return slot;
    }
    let footer = (slot >> 1) - 1;
    let base = (2 | (slot & 1)) << footer;
    if slot < END_POS_MODEL_INDEX {
        base + dec.rev_tree(&mut probs.spec_pos, (base - slot) as usize, footer)
    } else {
        let direct = dec.direct_bits(footer - ALIGN_BITS);
        base + (direct << ALIGN_BITS) + dec.rev_tree(&mut probs.align, 0, ALIGN_BITS)
    }
}

/// Decodes up to `limit` bytes of `blob` as UTF-8 into `cell` once and returns it.
#[cold]
#[inline(never)]
pub fn lzma_str_once(
    cell: &'static OnceLock<String>,
    blob: &'static [u8],
    limit: usize,
) -> &'static str {
    cell.get_or_init(|| {
        lzma_decompress_prefix(blob, limit)
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .unwrap_or_default()
    })
}
