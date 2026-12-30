use super::super::{
    grid::Grid,
    inventory::hash,
    net::{Bit, Bits, I, Kind, Logic, O, literal},
};
use super::{FormCoins, UNITS, pdf::Form};
use crate::{Digest32, Error, Fuel, Result, Statement};
use alloc::{vec, vec::Vec};

const WIDTH: usize = UNITS + 1;
const LAYERS: usize = 9;
const SLOTS: usize = 256;
const LEAVES: usize = 1 << 19;
const DOMAIN: &[u8] = b"weavon.multi.coins\0";

#[derive(Clone, Copy)]
struct Edge {
    layer: usize,
    start: usize,
    digit: usize,
    end: usize,
}
fn edges() -> impl Iterator<Item = Edge> {
    (0..LAYERS).flat_map(|layer| {
        (0..WIDTH).flat_map(move |start| {
            (0..3).filter_map(move |digit| {
                let end = start
                    + if layer == 0 {
                        1 + digit
                    } else {
                        digit * 3usize.pow(layer as u32)
                    };
                (end < WIDTH).then_some(Edge {
                    layer,
                    start,
                    digit,
                    end,
                })
            })
        })
    })
}
fn switches() -> impl Iterator<Item = (usize, usize)> {
    (0..8).chain((0..7).rev()).flat_map(|level| {
        let stride = 1 << level;
        (0..SLOTS)
            .filter(move |i| i & stride == 0)
            .map(move |i| (i, i + stride))
    })
}

impl FormCoins {
    /// Supplies the permutation, names, salts and filler nonces for the locked tree.
    /// Pass the private number of units after removing blank cells.
    pub fn multipage(seed: &[u8; 32], units: usize, f: &mut Fuel) -> Result<Self> {
        if !(UNITS / 2..=UNITS).contains(&units) {
            return Err(Error::Commitment);
        }
        f.reserve(LEAVES * 144)?;
        f.step(LEAVES * 64)?;
        let draw = |i: usize| hash(&[DOMAIN, seed, &(i as u16).to_be_bytes()]);
        let mut order: Vec<_> = (0..SLOTS).collect();
        let controls: Vec<_> = (0..8).flat_map(|i| draw(2 * SLOTS + i)).collect();
        for (k, (a, b)) in switches().enumerate() {
            if controls[k / 8] >> (k % 8) & 1 == 1 {
                order.swap(a, b)
            }
        }
        let mut permutation = [0; SLOTS];
        for (i, &k) in order.iter().enumerate() {
            permutation[k] = i
        }
        let mut sources = vec![usize::MAX; LEAVES];
        let mut live = [false; SLOTS];
        for (i, v) in sources[..units].iter_mut().enumerate() {
            *v = i;
            live[i] = true;
        }
        for (i, e) in edges().enumerate() {
            if e.end <= units {
                let key = units + 3 * (e.layer * (units + 1) + e.start) + e.digit;
                sources[key] = UNITS + i;
                live[UNITS + i] = true;
            }
        }
        let mut spare = (0..LEAVES).filter(|&i| i >= SLOTS || !live[i]);
        let mut private_salts = vec![[0u8; 16]; SLOTS];
        let mut names = vec![[0u8; 16]; (LAYERS * WIDTH).next_multiple_of(32)];
        for (i, salt) in private_salts.iter_mut().enumerate() {
            let value = draw(i);
            salt.copy_from_slice(&value[..16]);
            salt[0] |= 128;
            if let Some(name) = names.get_mut(i) {
                name.copy_from_slice(&value[16..]);
            }
        }
        for items in [&names, &private_salts] {
            let mut prefixes: Vec<_> = items.iter().map(|x| &x[..4]).collect();
            prefixes.sort_unstable();
            if prefixes.windows(2).any(|p| p[0] == p[1]) {
                return Err(Error::Commitment);
            }
        }
        let nodes = names
            .as_chunks::<WIDTH>()
            .0
            .iter()
            .take(LAYERS)
            .flat_map(|row| row[..=units].iter().copied())
            .collect();
        let mut salts = Vec::with_capacity(LEAVES);
        let mut fillers = Vec::with_capacity(LEAVES);
        for slot in &mut sources {
            let vacant = *slot == usize::MAX;
            if vacant {
                *slot = spare.next().ok_or(Error::Commitment)?;
            }
            let i = *slot;
            if i < SLOTS {
                *slot = permutation[i];
                salts.push(private_salts[i]);
                if vacant {
                    fillers.push(draw(SLOTS + i))
                }
            } else {
                let mut nonce = [0; 32];
                nonce[28..].copy_from_slice(&(i as u32).to_be_bytes());
                salts.push((i as u128).to_be_bytes());
                fillers.push(nonce);
            }
        }
        Self::assemble(sources, nodes, salts, fillers)
    }
}

impl Grid {
    fn unique_prefixes(&mut self, values: &[Bits]) {
        let blocks: Vec<Bits> = values
            .as_chunks::<32>()
            .0
            .iter()
            .map(|group| group.iter().flat_map(|v| v[..32].iter().copied()).collect())
            .collect();
        for (i, a) in blocks.iter().enumerate() {
            for (j, b) in blocks[..=i].iter().enumerate() {
                let across = if i == j { O } else { I };
                let valid = self.apply(Kind::Distinct, &[&[across][..], a, b].concat());
                self.equal(&valid, &[I]);
            }
        }
    }

    fn shuffled_root(&mut self, mut leaves: Vec<Bits>, controls: &[Bit]) -> Result<Bits> {
        for ((a, b), &flag) in switches().zip(controls) {
            let mut pair = self.apply(
                Kind::Switch,
                &[&[flag][..], &leaves[a], &leaves[b]].concat(),
            );
            leaves[b] = pair.split_off(256);
            leaves[a] = pair;
        }
        while leaves.len() > 1 {
            leaves = leaves
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| self.sha(&[&[O; 8][..], &pair[0], &pair[1]].concat(), false))
                .collect();
        }
        let mut root = leaves.pop().ok_or(Error::Commitment)?;
        for hex in include_str!("fillers.txt").lines() {
            let sibling = Digest32::from_hex(hex).map_err(|_| Error::Parameters)?;
            root = self.sha(
                &[literal(&[0]), root, literal(sibling.as_bytes())].concat(),
                false,
            );
        }
        Ok(root)
    }

    pub(super) fn page_inventory(
        &mut self,
        s: &Statement<'_>,
        form: Form,
        f: &mut Fuel,
    ) -> Result<()> {
        f.step(SLOTS * 1024)?;
        let mut prefix = literal(DOMAIN);
        prefix.extend(&form.seed);
        let draw = |g: &mut Grid, i: usize| {
            let mut m = prefix.clone();
            m.extend(literal(&(i as u16).to_be_bytes()));
            g.sha(&m, false)
        };
        let mut nodes = Vec::new();
        let mut salts = Vec::new();
        let mut leaves = Vec::new();
        for i in 0..SLOTS {
            let random = draw(self, i);
            if i < (LAYERS * WIDTH).next_multiple_of(32) {
                nodes.push(random[128..].to_vec())
            }
            let mut salt = random[..128].to_vec();
            salt[7] = I;
            let nonce = draw(self, SLOTS + i);
            leaves.push(self.sha(&[literal(&[3, 0]), nonce, salt.clone()].concat(), false));
            salts.push(salt);
        }
        self.unique_prefixes(&nodes);
        self.unique_prefixes(&salts);
        self.equal(&nodes[0], &literal(&s.path.commitment().start));
        let mut end = nodes[0].clone();
        for i in 0..UNITS {
            end = self.choose(form.active[i], &nodes[i + 1], &end);
            let mut data = literal(&[1, 1]);
            data.extend(&nodes[i]);
            data.extend(&nodes[i + 1]);
            data.extend(&salts[i]);
            let mut word = data.clone();
            word.extend(&form.digests[i]);
            let word = self.sha(&word, false);
            data[8] = O;
            data[9] = I;
            let br = self.sha(&data, false);
            let value = self.choose(form.breaks[i], &br, &word);
            leaves[i] = self.choose(form.active[i], &value, &leaves[i]);
        }
        self.equal(&end, &literal(&s.path.commitment().end));
        for (i, e) in edges().enumerate() {
            let k = UNITS + i;
            let mut data = literal(&[2, e.layer as u8]);
            data.extend(&nodes[e.layer * WIDTH + e.start]);
            data.extend(&nodes[((e.layer + 1) % LAYERS) * WIDTH + e.end]);
            data.extend(&salts[k]);
            let digest = self.sha(&data, false);
            let valid = if e.end == 0 {
                I
            } else {
                form.active[e.end - 1]
            };
            leaves[k] = self.choose(valid, &digest, &leaves[k]);
        }
        let controls: Bits = (0..8).flat_map(|i| draw(self, 2 * SLOTS + i)).collect();
        let root = self.shuffled_root(leaves, &controls)?;
        self.equal(&root, &literal(s.path.root().as_bytes()));
        Ok(())
    }
}
