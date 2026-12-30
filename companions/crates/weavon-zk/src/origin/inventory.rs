use super::{
    form::Form,
    grid::{Grid, bytes},
    net::{Bit, Bits, I, Logic, O, literal},
};
use crate::{Entropy, Error, Fuel, Result, Statement};
use alloc::{vec, vec::Vec};
use weavon_base::{
    hash::Sha256,
    json::{JsonKind, JsonRef, JsonValue},
};
use weavon_disclose::{DocumentHandle, encode_logical_json};

pub(super) const LEAVES: usize = 32768;
const NODES: usize = 35;
const DOMAIN: &[u8] = b"weavon.form.random\0";
pub(super) const WORD: &[u8] = b"weavon.unit.word.v1\0";
const FIXED: &[u8] = b"weavon.unit.fixed_slot.v1\0form.record\0code\0\0\0\0\x04";

#[derive(Clone, Copy)]
struct Entry {
    id: usize,
    from: usize,
    to: usize,
    tag: [u8; 2],
    step: Option<(usize, Option<usize>)>,
}
fn entries() -> Vec<Entry> {
    let mut result = Vec::new();
    for (i, kind) in [1, 1, 2, 3].into_iter().enumerate() {
        result.push(Entry {
            id: i,
            from: i,
            to: i + 1,
            tag: [1, kind],
            step: (i != 1).then_some((i, None)),
        });
    }
    for layer in 0..7 {
        for pos in 0..5 {
            for d in 0..3 {
                let delta = if layer == 0 {
                    1 + d
                } else {
                    d * 3usize.pow(layer as u32)
                };
                if pos + delta < 5 {
                    let from = layer * 5 + pos;
                    let to = ((layer + 1) % 7) * 5 + pos + delta;
                    let opened = d == 0 && pos == if layer == 0 { 1 } else { 2 };
                    result.push(Entry {
                        id: 4 + 3 * from + d,
                        from,
                        to,
                        tag: [2, layer as u8],
                        step: opened.then_some((1, Some(layer))),
                    });
                }
            }
        }
    }
    result
}
pub(super) fn hash(parts: &[&[u8]]) -> [u8; 32] {
    let mut s = Sha256::new();
    for p in parts {
        s.update(p)
    }
    s.finalize().into_bytes()
}
fn filler_seed(id: &str) -> [u8; 32] {
    hash(&[b"weavon.form.filler\0", id.as_bytes()])
}
fn filler(seed: &[u8; 32], slot: usize) -> ([u8; 32], [u8; 16]) {
    let mut nonce = *seed;
    let mut salt = [0; 16];
    salt[..14].copy_from_slice(&seed[..14]);
    salt[0] &= 127;
    let index = (slot as u16).to_le_bytes();
    nonce[30..].copy_from_slice(&index);
    salt[14..].copy_from_slice(&index);
    (nonce, salt)
}
fn public_heap(seed: &[u8; 32]) -> Vec<[u8; 32]> {
    let mut h = vec![[0; 32]; 2 * LEAVES];
    for (i, v) in h[LEAVES..].iter_mut().enumerate() {
        let (nonce, salt) = filler(seed, i);
        *v = hash(&[&[3, 0], &nonce, &salt]);
    }
    for i in (1..LEAVES).rev() {
        h[i] = hash(&[&[0], &h[2 * i], &h[2 * i + 1]])
    }
    h
}

pub struct FormCoins {
    stream: Vec<u8>,
    at: usize,
}
impl Drop for FormCoins {
    fn drop(&mut self) {
        self.stream.fill(0);
        core::hint::black_box(&self.stream);
    }
}
impl Entropy for FormCoins {
    fn fill(&mut self, out: &mut [u8], f: &mut Fuel) -> weavon_disclose::Result<()> {
        f.step(out.len())?;
        let n = self
            .at
            .checked_add(out.len())
            .ok_or(weavon_disclose::Error::Entropy)?;
        out.copy_from_slice(
            self.stream
                .get(self.at..n)
                .ok_or(weavon_disclose::Error::Entropy)?,
        );
        self.at = n;
        Ok(())
    }
}
impl FormCoins {
    pub fn new(seed: &[u8; 32], proof_id: &str, f: &mut Fuel) -> Result<Self> {
        f.step(proof_id.len())?;
        f.step(5_000_000)?;
        f.reserve(5_000_000)?;
        let fill = filler_seed(proof_id);
        let random = |i: usize| hash(&[DOMAIN, seed, &(i as u16).to_be_bytes()]);
        let mut placement = vec![usize::MAX; LEAVES];
        let mut used = vec![false; LEAVES];
        let mut salts = vec![[0; 16]; LEAVES];
        for e in entries() {
            let v = random(NODES + e.id);
            let slot = usize::from(u16::from_le_bytes([v[16], v[17]])) & (LEAVES - 1);
            if used[slot] {
                return Err(Error::Commitment);
            }
            used[slot] = true;
            placement[e.id] = slot;
            salts[e.id].copy_from_slice(&v[..16]);
            salts[e.id][0] |= 128;
        }
        let mut free = (0..LEAVES).filter(|&i| !used[i]);
        let mut fillers = Vec::new();
        for (x, salt) in placement.iter_mut().zip(&mut salts) {
            if *x == usize::MAX {
                *x = free.next().ok_or(Error::Commitment)?;
                let (nonce, s) = filler(&fill, *x);
                *salt = s;
                fillers.push(nonce);
            }
        }
        let nodes = (0..NODES)
            .map(|i| <[u8; 16]>::try_from(&random(i)[..16]).map_err(|_| Error::Commitment))
            .collect::<Result<Vec<_>>>()?;
        Self::assemble(placement, nodes, salts, fillers)
    }
    pub(super) fn assemble(
        placement: Vec<usize>,
        mut nodes: Vec<[u8; 16]>,
        mut salts: Vec<[u8; 16]>,
        fillers: Vec<[u8; 32]>,
    ) -> Result<Self> {
        let mut at: Vec<_> = (0..placement.len()).collect();
        let mut slots = at.clone();
        let mut stream = Vec::with_capacity(placement.len() * 56 + 16 * nodes.len());
        for i in (1..placement.len()).rev() {
            let j = at[placement[i]];
            stream.extend(((i + 1 + j) as u64).to_be_bytes());
            slots.swap(i, j);
            at[slots[i]] = i;
            at[slots[j]] = j;
        }
        stream.extend(nodes.as_flattened());
        stream.extend(salts.as_flattened());
        stream.extend(fillers.as_flattened());
        for list in [&mut nodes, &mut salts] {
            list.sort_unstable();
            if list.windows(2).any(|w| w[0] == w[1]) {
                return Err(Error::Commitment);
            }
        }
        Ok(Self { stream, at: 0 })
    }
}

fn get<'a>(v: JsonRef<'a>, k: &str) -> Result<JsonRef<'a>> {
    v.get(k).ok_or(Error::Statement)
}
fn read16(v: JsonRef<'_>, k: &str) -> Result<Bits> {
    let JsonKind::String(value) = get(v, k)?.kind() else {
        return Err(Error::Statement);
    };
    let mut out = [0; 16];
    if value.len() != 32 || !value.is_ascii() {
        return Err(Error::Statement);
    }
    for (i, t) in out.iter_mut().enumerate() {
        *t = u8::from_str_radix(&value[i * 2..i * 2 + 2], 16).map_err(|_| Error::Statement)?;
    }
    Ok(literal(&out))
}

impl Grid {
    fn unique(&mut self, items: &[Bits]) {
        for (i, a) in items.iter().enumerate() {
            for b in &items[..i] {
                let mut eq = I;
                for (&x, &y) in a.iter().zip(b) {
                    let d = self.xor(x, y);
                    let same = self.not(d);
                    eq = self.and(eq, same);
                }
                self.zero(eq);
            }
        }
    }
    fn random(&mut self, seed: &[Bit], i: usize) -> Bits {
        self.sha(
            &[
                literal(DOMAIN),
                seed.to_vec(),
                literal(&(i as u16).to_be_bytes()),
            ]
            .concat(),
            false,
        )
    }
    pub(super) fn word_digest(&mut self, word: &[Bit], lengths: &[Bit]) -> Bits {
        let style = hash(&[b"Helvetica 12 WinAnsi"]);
        let mut words: Vec<_> = (1..=24).map(|n| vec![0; n]).collect();
        let hidden = self.varying_hash(&words, lengths, 0, word, false);
        for w in &mut words {
            *w = [WORD, w, &[0], &style, &[0; 32], &[0]].concat();
        }
        let mut m = self.constant_choice(
            lengths,
            &words
                .iter()
                .map(|v| [v.as_slice(), &super::digest::pad(v.len(), false)].concat())
                .collect::<Vec<_>>(),
        );
        for (a, &b) in m[8 * WORD.len()..].iter_mut().zip(word) {
            *a = self.xor(*a, b)
        }
        for (i, &s) in lengths.iter().enumerate() {
            let start = 8 * (WORD.len() + i + 1 + 1 + 32);
            for (a, &b) in m[start..].iter_mut().zip(&hidden) {
                let x = self.and(s, b);
                *a = self.xor(*a, x)
            }
        }
        self.padded(&m, false, &[])
    }
    fn contents(&mut self, form: &Form) -> [Bits; 4] {
        let style = hash(&[b"Helvetica 12 WinAnsi"]);
        let masked = self.word_digest(&form.word, &form.lengths);
        let outline = self.sha(&form.first, false);
        let first = self.sha(
            &[
                literal(WORD),
                form.first.clone(),
                literal(&[0]),
                literal(&style),
                outline,
                literal(&[0]),
            ]
            .concat(),
            false,
        );
        let outline = self.sha(&form.code, false);
        let code = self.sha(
            &[literal(FIXED), form.code.clone(), literal(&[0]), outline].concat(),
            false,
        );
        [first, masked, vec![], code]
    }
    fn parent(&mut self, child: &[Bit], sibling: &[Bit], right: Bit) -> Bits {
        let mut data = vec![O; 8 + 512];
        for i in 0..256 {
            let d = self.xor(child[i], sibling[i]);
            let mask = self.and(right, d);
            data[8 + i] = self.xor(child[i], mask);
            data[264 + i] = self.xor(sibling[i], mask);
        }
        self.sha(&data, false)
    }
    pub fn inventory(&mut self, s: &Statement<'_>, form: &Form, f: &mut Fuel) -> Result<()> {
        let DocumentHandle::SignedBy { witness, .. } = s.path.handle() else {
            return Err(Error::Statement);
        };
        let json = encode_logical_json(s.path.path(), f)?;
        let doc = JsonValue::parse_bytes(&json, f).map_err(weavon_disclose::Error::from)?;
        let steps = get(doc.root(), "steps")?;
        let seed = filler_seed(&witness.proof_id);
        let mut heap = public_heap(&seed);
        let mut root = literal(&heap[1]);
        let nodes: Vec<_> = (0..NODES)
            .map(|i| self.random(&form.seed, i)[..128].to_vec())
            .collect();
        self.unique(&nodes);
        self.equal(&nodes[0], &literal(&s.path.commitment().start));
        self.equal(&nodes[4], &literal(&s.path.commitment().end));
        let contents = self.contents(form);
        let mut salts = Vec::new();
        let mut positions = Vec::new();
        for e in entries() {
            let entropy = self.random(&form.seed, NODES + e.id);
            let mut salt = entropy[..128].to_vec();
            salt[7] = I;
            let mut position = entropy[128..143].to_vec();
            position.push(O);
            let from = &nodes[e.from];
            let to = &nodes[e.to];
            if let Some((step, edge)) = e.step {
                let mut v = steps.element(step).ok_or(Error::Statement)?;
                if let Some(layer) = edge {
                    v = get(v, "edges")?.element(layer).ok_or(Error::Statement)?;
                }
                self.equal(&read16(v, "from_node")?, from);
                self.equal(&read16(v, "to_node")?, to);
                self.equal(&read16(v, "salt")?, &salt);
                let JsonKind::Number(slot) = get(v, "tree_slot")?.kind() else {
                    return Err(Error::Statement);
                };
                let i = slot.parse::<u16>().map_err(|_| Error::Statement)?;
                self.equal(&position, &literal(&i.to_le_bytes()));
            }
            let mut data = literal(&e.tag);
            data.extend(from);
            data.extend(to);
            data.extend(&salt);
            if let Some(d) = contents.get(e.id) {
                data.extend(d);
            }
            let mut new = self.sha(&data, false);
            let (nonce, filler_salt) = filler(&seed, 0);
            let mut empty = literal(&[3, 0]);
            empty.extend(literal(&nonce[..30]));
            empty.extend(&position);
            empty.extend(literal(&filler_salt[..14]));
            empty.extend(&position);
            let mut old = self.sha(&empty, false);
            let mut slot = LEAVES
                + if self.proving {
                    let v = bytes(&position);
                    usize::from(u16::from_le_bytes([v[0], v[1]]))
                } else {
                    0
                };
            for &dir in &position[..15] {
                let side = if self.proving {
                    heap[slot ^ 1]
                } else {
                    [0; 32]
                };
                let sibling = self.input(&side);
                if self.proving {
                    heap[slot].copy_from_slice(&bytes(&new))
                }
                old = self.parent(&old, &sibling, dir);
                new = self.parent(&new, &sibling, dir);
                slot /= 2;
            }
            self.equal(&old, &root);
            root = new;
            salts.push(salt);
            positions.push(position);
        }
        self.unique(&salts);
        self.unique(&positions);
        self.equal(&root, &literal(s.path.root().as_bytes()));
        Ok(())
    }
}
