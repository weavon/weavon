//! Clean-room LZMA1 encoder (fixed lc=2, lp=0, pb=0).
//! The decoder is in `weavon-data`.

use std::io;
use std::ops::ControlFlow;

const LC: usize = 2;
const NUM_STATES: usize = 12;
const LEN_LOW_SYMS: usize = 8;
const LEN_MID_SYMS: usize = 8;
const LEN_HIGH_SYMS: usize = 256;
const MAX_MATCH_LEN: usize = 273;
const MATCH_MIN_LEN: usize = 2;
const NUM_LEN_TO_POS_STATES: usize = 4;
const ALIGN_BITS: usize = 4;
const END_POS_MODEL_INDEX: usize = 14;
const NUM_FULL_DISTANCES: usize = 128;
const BIT_MODEL_BITS: u32 = 11;
const PROB_INIT: u16 = 1 << (BIT_MODEL_BITS - 1);
const MOVE_BITS: u32 = 5;

struct ProbModel {
    is_match: [u16; NUM_STATES],
    is_rep: [u16; NUM_STATES],
    is_rep_g0: [u16; NUM_STATES],
    is_rep_g1: [u16; NUM_STATES],
    is_rep_g2: [u16; NUM_STATES],
    is_rep0_long: [u16; NUM_STATES],
    pos_slot: [[u16; 64]; NUM_LEN_TO_POS_STATES],
    spec_pos: [u16; NUM_FULL_DISTANCES - END_POS_MODEL_INDEX + 1],
    align: [u16; 1 << ALIGN_BITS],
    len_choice: [u16; 2],
    len_low: [u16; LEN_LOW_SYMS],
    len_mid: [u16; LEN_MID_SYMS],
    len_high: [u16; LEN_HIGH_SYMS],
    rep_len_choice: [u16; 2],
    rep_len_low: [u16; LEN_LOW_SYMS],
    rep_len_mid: [u16; LEN_MID_SYMS],
    rep_len_high: [u16; LEN_HIGH_SYMS],
    lit: [u16; 0x300 << LC],
}

impl ProbModel {
    fn new() -> Box<Self> {
        Box::new(Self {
            is_match: [PROB_INIT; NUM_STATES],
            is_rep: [PROB_INIT; NUM_STATES],
            is_rep_g0: [PROB_INIT; NUM_STATES],
            is_rep_g1: [PROB_INIT; NUM_STATES],
            is_rep_g2: [PROB_INIT; NUM_STATES],
            is_rep0_long: [PROB_INIT; NUM_STATES],
            pos_slot: [[PROB_INIT; 64]; NUM_LEN_TO_POS_STATES],
            spec_pos: [PROB_INIT; NUM_FULL_DISTANCES - END_POS_MODEL_INDEX + 1],
            align: [PROB_INIT; 1 << ALIGN_BITS],
            len_choice: [PROB_INIT; 2],
            len_low: [PROB_INIT; LEN_LOW_SYMS],
            len_mid: [PROB_INIT; LEN_MID_SYMS],
            len_high: [PROB_INIT; LEN_HIGH_SYMS],
            rep_len_choice: [PROB_INIT; 2],
            rep_len_low: [PROB_INIT; LEN_LOW_SYMS],
            rep_len_mid: [PROB_INIT; LEN_MID_SYMS],
            rep_len_high: [PROB_INIT; LEN_HIGH_SYMS],
            lit: [PROB_INIT; 0x300 << LC],
        })
    }
}

fn pos_slot_of(dist: u32) -> u32 {
    if dist < 4 {
        return dist;
    }
    let bits = 31 - dist.leading_zeros();
    (bits << 1) + ((dist >> (bits - 1)) & 1)
}

struct RangeEnc {
    low: u64,
    range: u32,
    cache: u8,
    cache_size: u64,
    out: Vec<u8>,
}

impl RangeEnc {
    fn new(cap: usize) -> Self {
        Self {
            low: 0,
            range: 0xFFFF_FFFF,
            cache: 0,
            cache_size: 1,
            out: Vec::with_capacity(cap),
        }
    }

    fn shift_low(&mut self) {
        if (self.low as u32) < 0xFF00_0000 || (self.low >> 32) != 0 {
            let mut temp = self.cache;
            let carry = (self.low >> 32) as u8;
            loop {
                self.out.push(temp.wrapping_add(carry));
                temp = 0xFF;
                self.cache_size -= 1;
                if self.cache_size == 0 {
                    break;
                }
            }
            self.cache = ((self.low >> 24) & 0xFF) as u8;
        }
        self.cache_size += 1;
        self.low = ((self.low as u32) << 8) as u64;
    }

    fn norm(&mut self) {
        if self.range < (1 << 24) {
            self.range <<= 8;
            self.shift_low();
        }
    }

    fn bit(&mut self, prob: &mut u16, bit: u32) {
        let p = u32::from(*prob);
        let bound = (self.range >> BIT_MODEL_BITS) * p;
        if bit == 0 {
            self.range = bound;
            *prob += ((1 << BIT_MODEL_BITS) - p) as u16 >> MOVE_BITS;
        } else {
            self.low += u64::from(bound);
            self.range -= bound;
            *prob -= (p >> MOVE_BITS) as u16;
        }
        self.norm();
    }

    fn direct(&mut self, val: u32, mut bits: u32) {
        while bits > 0 {
            bits -= 1;
            self.range >>= 1;
            if ((val >> bits) & 1) != 0 {
                self.low += u64::from(self.range);
            }
            self.norm();
        }
    }

    fn tree(&mut self, probs: &mut [u16], bits: u32, sym: u32) {
        let mut m = 1usize;
        for i in (0..bits).rev() {
            let b = (sym >> i) & 1;
            self.bit(&mut probs[m], b);
            m = (m << 1) | (b as usize);
        }
    }

    fn rev_tree(&mut self, probs: &mut [u16], start: usize, bits: u32, mut sym: u32) {
        let mut m = 1usize;
        for _ in 0..bits {
            let b = sym & 1;
            self.bit(&mut probs[start + m], b);
            m = (m << 1) | (b as usize);
            sym >>= 1;
        }
    }

    fn encode_len(
        &mut self,
        choice: &mut [u16; 2],
        low: &mut [u16; 8],
        mid: &mut [u16; 8],
        high: &mut [u16; 256],
        len: usize,
    ) {
        let l = len - MATCH_MIN_LEN;
        if l < 8 {
            self.bit(&mut choice[0], 0);
            self.tree(low, 3, l as u32);
        } else if l < 16 {
            self.bit(&mut choice[0], 1);
            self.bit(&mut choice[1], 0);
            self.tree(mid, 3, (l - 8) as u32);
        } else {
            self.bit(&mut choice[0], 1);
            self.bit(&mut choice[1], 1);
            self.tree(high, 8, (l - 16) as u32);
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "takes the encoder state of one LZMA1 step"
    )]
    fn emit_op(
        &mut self,
        m: &mut ProbModel,
        raw: &[u8],
        cur_p: usize,
        state: &mut usize,
        reps: &mut [usize; 4],
        len: usize,
        dist: usize,
        rep: i8,
    ) {
        if rep == -1 {
            self.bit(&mut m.is_match[*state], 0);
            let prev_byte = if cur_p == 0 { 0u8 } else { raw[cur_p - 1] };
            let lit_ctx = (usize::from(prev_byte) >> (8 - LC)) * 0x300;
            let cur_byte = u32::from(raw[cur_p]);
            let mut sym = 1usize;
            if *state >= 7 {
                let mut mb = u32::from(raw[cur_p - reps[0] - 1]);
                for i in (0..8).rev() {
                    let mbit = (mb >> 7) & 1;
                    mb <<= 1;
                    let b = (cur_byte >> i) & 1;
                    self.bit(&mut m.lit[lit_ctx + ((1 + mbit as usize) << 8) + sym], b);
                    sym = (sym << 1) | (b as usize);
                    if mbit != b {
                        for j in (0..i).rev() {
                            let b2 = (cur_byte >> j) & 1;
                            self.bit(&mut m.lit[lit_ctx + sym], b2);
                            sym = (sym << 1) | (b2 as usize);
                        }
                        break;
                    }
                }
            } else {
                for i in (0..8).rev() {
                    let b = (cur_byte >> i) & 1;
                    self.bit(&mut m.lit[lit_ctx + sym], b);
                    sym = (sym << 1) | (b as usize);
                }
            }
            *state = match *state {
                0..=3 => 0,
                4..=9 => *state - 3,
                _ => *state - 6,
            };
        } else if rep == 0 && len == 1 {
            self.bit(&mut m.is_match[*state], 1);
            self.bit(&mut m.is_rep[*state], 1);
            self.bit(&mut m.is_rep_g0[*state], 0);
            self.bit(&mut m.is_rep0_long[*state], 0);
            *state = if *state < 7 { 9 } else { 11 };
        } else if rep < 4 {
            let ri = rep as usize;
            self.bit(&mut m.is_match[*state], 1);
            self.bit(&mut m.is_rep[*state], 1);
            if ri == 0 {
                self.bit(&mut m.is_rep_g0[*state], 0);
                self.bit(&mut m.is_rep0_long[*state], 1);
            } else {
                self.bit(&mut m.is_rep_g0[*state], 1);
                if ri == 1 {
                    self.bit(&mut m.is_rep_g1[*state], 0);
                    reps.swap(0, 1);
                } else {
                    self.bit(&mut m.is_rep_g1[*state], 1);
                    if ri == 2 {
                        self.bit(&mut m.is_rep_g2[*state], 0);
                        let d = reps[2];
                        reps[2] = reps[1];
                        reps[1] = reps[0];
                        reps[0] = d;
                    } else {
                        self.bit(&mut m.is_rep_g2[*state], 1);
                        let d = reps[3];
                        reps[3] = reps[2];
                        reps[2] = reps[1];
                        reps[1] = reps[0];
                        reps[0] = d;
                    }
                }
            }
            self.encode_len(
                &mut m.rep_len_choice,
                &mut m.rep_len_low,
                &mut m.rep_len_mid,
                &mut m.rep_len_high,
                len,
            );
            *state = if *state < 7 { 8 } else { 11 };
        } else {
            self.bit(&mut m.is_match[*state], 1);
            self.bit(&mut m.is_rep[*state], 0);
            reps[3] = reps[2];
            reps[2] = reps[1];
            reps[1] = reps[0];
            reps[0] = dist;
            self.encode_len(
                &mut m.len_choice,
                &mut m.len_low,
                &mut m.len_mid,
                &mut m.len_high,
                len,
            );
            *state = if *state < 7 { 7 } else { 10 };
            let lts = (len - MATCH_MIN_LEN).min(NUM_LEN_TO_POS_STATES - 1);
            let slot = pos_slot_of(dist as u32);
            self.tree(&mut m.pos_slot[lts], 6, slot);
            if slot >= 4 {
                let footer = (slot >> 1) - 1;
                let base = (2 | (slot & 1)) << footer;
                let rem = (dist as u32) - base;
                if slot < END_POS_MODEL_INDEX as u32 {
                    self.rev_tree(&mut m.spec_pos, (base - slot) as usize, footer, rem);
                } else {
                    self.direct(rem >> ALIGN_BITS, footer - ALIGN_BITS as u32);
                    self.rev_tree(&mut m.align, 0, ALIGN_BITS as u32, rem & 15);
                }
            }
        }
    }

    fn finish(mut self) -> Vec<u8> {
        for _ in 0..5 {
            self.shift_low();
        }
        self.out
    }
}

struct PriceTable([u32; 512]);

impl PriceTable {
    fn new() -> Self {
        let mut t = [0u32; 512];
        for (i, slot) in t.iter_mut().enumerate() {
            let p = ((i as f64) * 4.0 + 2.0) / 2048.0;
            *slot = ((-p.log2()) * 16.0).round() as u32;
        }
        Self(t)
    }

    fn bit(&self, prob: u16, bit: u32) -> u32 {
        let p = if bit == 0 {
            usize::from(prob)
        } else {
            2048 - usize::from(prob)
        };
        self.0[(p >> 2).min(511)]
    }

    fn tree(&self, probs: &[u16], bits: u32, sym: u32) -> u32 {
        let mut price = 0u32;
        let mut m = 1usize;
        for i in (0..bits).rev() {
            let b = (sym >> i) & 1;
            price += self.bit(probs[m], b);
            m = (m << 1) | (b as usize);
        }
        price
    }

    fn rev_tree(&self, probs: &[u16], start: usize, bits: u32, mut sym: u32) -> u32 {
        let mut price = 0u32;
        let mut m = 1usize;
        for _ in 0..bits {
            let b = sym & 1;
            price += self.bit(probs[start + m], b);
            m = (m << 1) | (b as usize);
            sym >>= 1;
        }
        price
    }

    fn len(
        &self,
        choice: &[u16; 2],
        low: &[u16; 8],
        mid: &[u16; 8],
        high: &[u16; 256],
        len: usize,
    ) -> u32 {
        let l = len - MATCH_MIN_LEN;
        if l < 8 {
            self.bit(choice[0], 0) + self.tree(low, 3, l as u32)
        } else if l < 16 {
            self.bit(choice[0], 1) + self.bit(choice[1], 0) + self.tree(mid, 3, (l - 8) as u32)
        } else {
            self.bit(choice[0], 1) + self.bit(choice[1], 1) + self.tree(high, 8, (l - 16) as u32)
        }
    }

    fn lit(&self, m: &ProbModel, state: usize, prev_byte: u8, cur_byte: u8, match_byte: u8) -> u32 {
        let lit_ctx = (usize::from(prev_byte) >> (8 - LC)) * 0x300;
        let cur = u32::from(cur_byte);
        let mut price = self.bit(m.is_match[state], 0);
        let mut sym = 1usize;
        if state >= 7 {
            let mut mb = u32::from(match_byte);
            for i in (0..8).rev() {
                let mbit = (mb >> 7) & 1;
                mb <<= 1;
                let b = (cur >> i) & 1;
                price += self.bit(m.lit[lit_ctx + ((1 + mbit as usize) << 8) + sym], b);
                sym = (sym << 1) | (b as usize);
                if mbit != b {
                    for j in (0..i).rev() {
                        let b2 = (cur >> j) & 1;
                        price += self.bit(m.lit[lit_ctx + sym], b2);
                        sym = (sym << 1) | (b2 as usize);
                    }
                    return price;
                }
            }
        } else {
            for i in (0..8).rev() {
                let b = (cur >> i) & 1;
                price += self.bit(m.lit[lit_ctx + sym], b);
                sym = (sym << 1) | (b as usize);
            }
        }
        price
    }

    fn dist(&self, m: &ProbModel, len: usize, dist: usize) -> u32 {
        let lts = (len - MATCH_MIN_LEN).min(NUM_LEN_TO_POS_STATES - 1);
        let slot = pos_slot_of(dist as u32);
        let mut p = self.tree(&m.pos_slot[lts], 6, slot);
        if slot >= 4 {
            let footer = (slot >> 1) - 1;
            let base = (2 | (slot & 1)) << footer;
            let rem = (dist as u32) - base;
            if slot < END_POS_MODEL_INDEX as u32 {
                p += self.rev_tree(&m.spec_pos, (base - slot) as usize, footer, rem);
            } else {
                p += (footer - ALIGN_BITS as u32) * 16;
                p += self.rev_tree(&m.align, 0, ALIGN_BITS as u32, rem & 15);
            }
        }
        p
    }

    fn match_price(&self, m: &ProbModel, state: usize, len: usize, dist: usize) -> u32 {
        self.bit(m.is_match[state], 1)
            + self.bit(m.is_rep[state], 0)
            + self.len(&m.len_choice, &m.len_low, &m.len_mid, &m.len_high, len)
            + self.dist(m, len, dist)
    }

    fn rep_price(&self, m: &ProbModel, state: usize, ri: usize, len: usize) -> u32 {
        let mut p = self.bit(m.is_match[state], 1) + self.bit(m.is_rep[state], 1);
        if ri == 0 {
            p += self.bit(m.is_rep_g0[state], 0);
            if len == 1 {
                return p + self.bit(m.is_rep0_long[state], 0);
            }
            p += self.bit(m.is_rep0_long[state], 1);
        } else {
            p += self.bit(m.is_rep_g0[state], 1);
            if ri == 1 {
                p += self.bit(m.is_rep_g1[state], 0);
            } else {
                p += self.bit(m.is_rep_g1[state], 1)
                    + self.bit(m.is_rep_g2[state], u32::from(ri == 3));
            }
        }
        p + self.len(
            &m.rep_len_choice,
            &m.rep_len_low,
            &m.rep_len_mid,
            &m.rep_len_high,
            len,
        )
    }
}

/// Compress a data table for the shared Weavon decoder.
///
/// # Errors
///
/// Returns an error if the uncompressed length exceeds the stream header field.
pub fn lzma_compress(raw: &[u8]) -> io::Result<Vec<u8>> {
    let optimal = std::env::var("OPT_LEVEL").is_ok_and(|level| level != "0");
    let n = raw.len();
    let len_u32 = u32::try_from(n).map_err(io::Error::other)?;
    let mut out = Vec::with_capacity(n / 3 + 4);
    out.extend_from_slice(&len_u32.to_le_bytes());
    if n == 0 {
        return Ok(out);
    }

    let mut rc = RangeEnc::new(n / 3);
    if optimal {
        compress_optimal(raw, &mut rc);
    } else {
        compress_greedy(raw, &mut rc);
    }
    let coded = rc.finish();
    if let Some(p) = coded.get(1..) {
        out.extend_from_slice(p);
    }
    Ok(out)
}

const HASH_BITS: usize = 17;
const HASH_MASK: usize = (1 << HASH_BITS) - 1;
const WIN: usize = 128;
const MAX_CHAIN: usize = 128;

struct MatchFinder<'a> {
    raw: &'a [u8],
    head2: Vec<u32>,
    head3: Vec<u32>,
    prev3: Vec<u32>,
}

impl<'a> MatchFinder<'a> {
    fn new(raw: &'a [u8]) -> Self {
        Self {
            raw,
            head2: vec![u32::MAX; 1 << 16],
            head3: vec![u32::MAX; 1 << HASH_BITS],
            prev3: vec![u32::MAX; raw.len()],
        }
    }

    fn hash2(&self, i: usize) -> usize {
        usize::from(self.raw[i]) | (usize::from(self.raw[i + 1]) << 8)
    }

    fn hash3(&self, i: usize) -> usize {
        let raw = self.raw;
        if i + 2 >= raw.len() {
            return 0;
        }
        let v = u32::from(raw[i]) | (u32::from(raw[i + 1]) << 8) | (u32::from(raw[i + 2]) << 16);
        ((v.wrapping_mul(0x1E35_A7BD)) >> (32 - HASH_BITS)) as usize & HASH_MASK
    }

    fn insert(&mut self, i: usize) {
        let n = self.raw.len();
        if i + 1 < n {
            let h = self.hash2(i);
            self.head2[h] = i as u32;
        }
        if i + 2 < n {
            let h = self.hash3(i);
            self.prev3[i] = self.head3[h];
            self.head3[h] = i as u32;
        }
    }

    fn find_matches(&self, p: usize, max_len: usize, matches: &mut Vec<(usize, usize)>) -> usize {
        let raw = self.raw;
        matches.clear();
        let mut best_ml = 1usize;
        if max_len >= 2 {
            let c2 = self.head2[self.hash2(p)];
            if c2 != u32::MAX {
                let c = c2 as usize;
                let dist = p - c - 1;
                if dist < 256 && raw[c] == raw[p] && raw[c + 1] == raw[p + 1] {
                    matches.push((2, dist));
                    best_ml = 2;
                }
            }
        }
        if max_len >= 3 {
            let mut c_idx = self.head3[self.hash3(p)];
            let mut steps = 0usize;
            while c_idx != u32::MAX && steps < MAX_CHAIN {
                let c = c_idx as usize;
                let dist = p - c - 1;
                if dist >= (1 << 20) {
                    break;
                }
                if raw[c + best_ml] == raw[p + best_ml]
                    && raw[c] == raw[p]
                    && raw[c + 1] == raw[p + 1]
                    && raw[c + 2] == raw[p + 2]
                {
                    let mut l = 3usize;
                    while l < max_len && raw[c + l] == raw[p + l] {
                        l += 1;
                    }
                    if l > best_ml {
                        matches.push((l, dist));
                        best_ml = l;
                        if l == max_len {
                            break;
                        }
                    }
                }
                c_idx = self.prev3[c];
                steps += 1;
            }
        }
        best_ml
    }
}

/// Fast greedy encoder for unoptimized dev/test builds (~0.1s).
fn compress_greedy(raw: &[u8], rc: &mut RangeEnc) {
    let n = raw.len();
    let mut m = ProbModel::new();
    let mut mf = MatchFinder::new(raw);
    let mut state = 0usize;
    let mut reps = [0usize; 4];
    let mut pos = 0usize;
    while pos < n {
        let max_len = (n - pos).min(MAX_MATCH_LEN);
        let mut best_len = 0usize;
        let mut best_dist = 0usize;
        let mut best_rep: i8 = -1;
        for (ri, &d) in reps.iter().enumerate() {
            let dist = d + 1;
            if dist <= pos {
                let s = pos - dist;
                let mut l = 0usize;
                while l < max_len && raw[s + l] == raw[pos + l] {
                    l += 1;
                }
                if l >= 2 && l > best_len {
                    best_len = l;
                    best_dist = d;
                    best_rep = ri as i8;
                    if l == max_len {
                        break;
                    }
                }
            }
        }
        if max_len >= 3 && best_len < max_len {
            let mut cur = mf.head3[mf.hash3(pos)];
            let mut steps = 0usize;
            while cur != u32::MAX && steps < 8 {
                let c = cur as usize;
                let dist = pos - c - 1;
                if dist >= (1 << 20) {
                    break;
                }
                if raw[c] == raw[pos] && raw[c + 1] == raw[pos + 1] && raw[c + 2] == raw[pos + 2] {
                    let mut l = 3usize;
                    while l < max_len && raw[c + l] == raw[pos + l] {
                        l += 1;
                    }
                    if l > best_len + usize::from(best_rep >= 0) {
                        best_len = l;
                        best_dist = dist;
                        best_rep = 4;
                        if l == max_len {
                            break;
                        }
                    }
                }
                cur = mf.prev3[c];
                steps += 1;
            }
        }
        mf.insert(pos);
        if best_len < 2 {
            let short_rep0 = pos > reps[0] && raw[pos - reps[0] - 1] == raw[pos];
            rc.emit_op(
                &mut m,
                raw,
                pos,
                &mut state,
                &mut reps,
                1,
                0,
                if short_rep0 { 0 } else { -1 },
            );
            pos += 1;
        } else {
            rc.emit_op(
                &mut m, raw, pos, &mut state, &mut reps, best_len, best_dist, best_rep,
            );
            for k in 1..best_len {
                if pos + k < n {
                    mf.insert(pos + k);
                }
            }
            pos += best_len;
        }
    }
}

#[derive(Clone, Copy)]
struct Opt {
    price: u32,
    prev_idx: u16,
    len: u16,
    dist: u32,
    rep: i8,
    state: u8,
    reps: [usize; 4],
}

struct Window {
    opts: [Opt; WIN + MAX_MATCH_LEN + 2],
    furthest: usize,
}

impl Window {
    fn offer(&mut self, at: usize, opt: Opt) {
        if opt.price < self.opts[at].price {
            self.opts[at] = opt;
            self.furthest = self.furthest.max(at);
        }
    }

    fn cheapest_end(&self, win_len: usize) -> usize {
        if self.furthest <= win_len {
            return self.furthest;
        }
        let mut best_end = win_len;
        let mut best_ratio = u64::MAX;
        for (e, opt) in self
            .opts
            .iter()
            .enumerate()
            .take(self.furthest + 1)
            .skip(win_len)
        {
            if opt.price != u32::MAX {
                let ratio = (u64::from(opt.price) << 16) / (e as u64);
                if ratio < best_ratio {
                    best_ratio = ratio;
                    best_end = e;
                }
            }
        }
        best_end
    }
}

/// DP optimal parser over 128-byte windows for release/dist builds.
fn compress_optimal(raw: &[u8], rc: &mut RangeEnc) {
    let mut m = ProbModel::new();
    let mut parser = OptimalParser::new(raw);
    let mut state = 0usize;
    let mut reps = [0usize; 4];
    let mut pos = 0usize;
    while pos < raw.len() {
        let mut cur_p = pos;
        for &(len, dist, rep) in parser.parse_window(&m, pos, state, reps) {
            rc.emit_op(
                &mut m,
                raw,
                cur_p,
                &mut state,
                &mut reps,
                usize::from(len),
                dist as usize,
                rep,
            );
            cur_p += usize::from(len);
        }
        while parser.inserted_up_to < cur_p {
            parser.mf.insert(parser.inserted_up_to);
            parser.inserted_up_to += 1;
        }
        pos = cur_p;
    }
}

struct OptimalParser<'a> {
    raw: &'a [u8],
    pt: PriceTable,
    mf: MatchFinder<'a>,
    inserted_up_to: usize,
    window: Window,
    matches: Vec<(usize, usize)>,
    ops: Vec<(u16, u32, i8)>,
}

impl<'a> OptimalParser<'a> {
    fn new(raw: &'a [u8]) -> Self {
        Self {
            raw,
            pt: PriceTable::new(),
            mf: MatchFinder::new(raw),
            inserted_up_to: 0,
            window: Window {
                opts: [Opt {
                    price: u32::MAX,
                    prev_idx: 0,
                    len: 0,
                    dist: 0,
                    rep: -1,
                    state: 0,
                    reps: [0; 4],
                }; WIN + MAX_MATCH_LEN + 2],
                furthest: 0,
            },
            matches: Vec::with_capacity(64),
            ops: Vec::with_capacity(WIN),
        }
    }

    fn parse_window(
        &mut self,
        m: &ProbModel,
        pos: usize,
        state: usize,
        reps: [usize; 4],
    ) -> &[(u16, u32, i8)] {
        let n = self.raw.len();
        let win_end = (pos + WIN).min(n);
        let win_len = win_end - pos;
        let opts = &mut self.window.opts;
        let reset_end = (win_len + MAX_MATCH_LEN.min(n - pos)).min(opts.len() - 1);
        for slot in &mut opts[..=reset_end] {
            slot.price = u32::MAX;
        }
        opts[0].price = 0;
        opts[0].state = state as u8;
        opts[0].reps = reps;
        self.window.furthest = 0;

        for cur in 0..win_len {
            if self.relax(m, pos + cur, cur).is_break() {
                break;
            }
        }

        self.ops.clear();
        let mut k = self.window.cheapest_end(win_len);
        while k > 0 {
            let o = self.window.opts[k];
            self.ops.push((o.len, o.dist, o.rep));
            k = usize::from(o.prev_idx);
        }
        self.ops.reverse();
        &self.ops
    }

    fn insert_once(&mut self, p: usize) {
        if p >= self.inserted_up_to {
            self.mf.insert(p);
            self.inserted_up_to = p + 1;
        }
    }

    fn relax(&mut self, m: &ProbModel, p: usize, cur: usize) -> ControlFlow<()> {
        let from = self.window.opts[cur];
        if from.price == u32::MAX {
            self.insert_once(p);
            return ControlFlow::Continue(());
        }
        let max_len = (self.raw.len() - p).min(MAX_MATCH_LEN);
        self.relax_literal(m, p, cur, &from);
        let max_rep_len = self.relax_reps(m, p, cur, max_len, &from);
        let best_ml = self.mf.find_matches(p, max_len, &mut self.matches);
        self.insert_once(p);
        self.relax_matches(m, cur, &from);
        if cur == 0 && (best_ml >= 64 || max_rep_len >= 64) {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    }

    fn relax_literal(&mut self, m: &ProbModel, p: usize, cur: usize, from: &Opt) {
        let raw = self.raw;
        let st = usize::from(from.state);
        let rp = from.reps;
        let prev_b = if p == 0 { 0 } else { raw[p - 1] };
        let match_b = if p > rp[0] { raw[p - rp[0] - 1] } else { 0 };
        self.window.offer(
            cur + 1,
            Opt {
                price: from.price + self.pt.lit(m, st, prev_b, raw[p], match_b),
                prev_idx: cur as u16,
                len: 1,
                dist: 0,
                rep: -1,
                state: match st {
                    0..=3 => 0,
                    4..=9 => (st - 3) as u8,
                    _ => (st - 6) as u8,
                },
                reps: rp,
            },
        );
    }

    fn relax_reps(
        &mut self,
        m: &ProbModel,
        p: usize,
        cur: usize,
        max_len: usize,
        from: &Opt,
    ) -> usize {
        let raw = self.raw;
        let st = usize::from(from.state);
        let rp = from.reps;
        let mut max_rep_len = 0usize;
        for (ri, &d) in rp.iter().enumerate() {
            let dist = d + 1;
            if dist > p {
                continue;
            }
            let s = p - dist;
            let mut l = 0usize;
            while l < max_len && raw[s + l] == raw[p + l] {
                l += 1;
            }
            if l >= 1 && ri == 0 {
                self.window.offer(
                    cur + 1,
                    Opt {
                        price: from.price + self.pt.rep_price(m, st, 0, 1),
                        prev_idx: cur as u16,
                        len: 1,
                        dist: 0,
                        rep: 0,
                        state: if st < 7 { 9 } else { 11 },
                        reps: rp,
                    },
                );
            }
            if l < 2 {
                continue;
            }
            max_rep_len = max_rep_len.max(l);
            let mut nr = rp;
            if ri == 1 {
                nr.swap(0, 1);
            } else if ri == 2 {
                nr[2] = rp[1];
                nr[1] = rp[0];
                nr[0] = d;
            } else if ri == 3 {
                nr[3] = rp[2];
                nr[2] = rp[1];
                nr[1] = rp[0];
                nr[0] = d;
            }
            let nst = if st < 7 { 8 } else { 11 };
            for try_l in (2..=l.min(8)).chain((l > 8).then_some(l)) {
                self.window.offer(
                    cur + try_l,
                    Opt {
                        price: from.price + self.pt.rep_price(m, st, ri, try_l),
                        prev_idx: cur as u16,
                        len: try_l as u16,
                        dist: d as u32,
                        rep: ri as i8,
                        state: nst,
                        reps: nr,
                    },
                );
            }
        }
        max_rep_len
    }

    fn relax_matches(&mut self, m: &ProbModel, cur: usize, from: &Opt) {
        let st = usize::from(from.state);
        let rp = from.reps;
        let nst = if st < 7 { 7 } else { 10 };
        for &(ml, dist) in &self.matches {
            let nr = [dist, rp[0], rp[1], rp[2]];
            let start_l = if ml >= 4 { ml - 1 } else { ml };
            for try_l in start_l..=ml {
                self.window.offer(
                    cur + try_l,
                    Opt {
                        price: from.price + self.pt.match_price(m, st, try_l, dist),
                        prev_idx: cur as u16,
                        len: try_l as u16,
                        dist: dist as u32,
                        rep: 4,
                        state: nst,
                        reps: nr,
                    },
                );
            }
        }
    }
}
