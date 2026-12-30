use super::{
    code::{ARITY, K, LAST, N, STEPS},
    field::ZERO,
    reduce::*,
    tree::{self, Top, Tree},
    *,
};
pub const SIZE: usize = FOLDS * (32 + STEPS * 3 * LIMB * D) + LAST * LIMB * D;
pub const WIDTHS: [usize; FOLDS] = widths();
const fn widths() -> [usize; FOLDS] {
    let mut v = [0; FOLDS];
    let mut i = 0;
    while i < FOLDS {
        v[i] = N >> (3 * (i + 1));
        i += 1;
    }
    v
}
pub fn path_size() -> usize {
    WIDTHS
        .iter()
        .map(|&n| tree::LEAF + 32 * tree::depth(n))
        .sum()
}
struct Layer {
    word: Vec<F>,
    tree: Tree,
}
pub struct Opening {
    layers: Vec<Layer>,
    pub seed: Hash,
}
pub fn prove(
    out: &mut Vec<u8>,
    mut seed: Hash,
    mut a: Vec<F>,
    mut w: Vec<F>,
    code: &Code,
    _mode: Mode,
) -> Opening {
    w.truncate(K);
    let mut layers = Vec::new();
    for j in 0..FOLDS {
        let word = code.extend(&a, j * STEPS);
        #[cfg(test)]
        let word = if _mode == Mode::BadFold && j == 1 {
            word.into_iter().map(|v| v ^ field::ONE).collect()
        } else {
            word
        };
        let tree = Tree::fields(&word, 17 + j as u8);
        out.extend_from_slice(&tree.root());
        seed = tagged(16, &[&seed, &tree.root()]);
        layers.push(Layer { word, tree });
        for _ in 0..STEPS {
            let x = send(out, &mut seed, &product(&a, &w));
            fold(&mut a, x);
            fold(&mut w, x);
        }
    }
    #[cfg(test)]
    if _mode == Mode::BadDegree {
        a.push(field::ONE);
    }
    send(out, &mut seed, &code.extend(&a, FOLDS * STEPS));
    Opening { layers, seed }
}
impl Opening {
    pub fn caps(&self, out: &mut Vec<u8>) {
        for l in &self.layers {
            l.tree.cap(out);
        }
    }
    pub fn open(&self, out: &mut Vec<u8>, mut j: usize) {
        for l in &self.layers {
            j /= ARITY;
            put_fields(out, &l.word[j * ARITY..][..ARITY]);
            l.tree.path(out, j);
        }
    }
}
pub struct Check {
    points: [Vec<F>; FOLDS],
    roots: [Hash; FOLDS],
    end: Vec<F>,
    pub seed: Hash,
}
pub fn verify(
    input: &mut &[u8],
    mut seed: Hash,
    mut claim: F,
    mut w: Vec<F>,
    code: &Code,
) -> Result<Check> {
    let mut points = core::array::from_fn(|_| Vec::new());
    let mut roots = [[0; 32]; FOLDS];
    w.truncate(K);
    for (xs, root) in points.iter_mut().zip(&mut roots) {
        root.copy_from_slice(take(input, 32)?);
        seed = tagged(16, &[&seed, root]);
        for _ in 0..STEPS {
            let (g, x) = read(input, &mut seed, 3)?;
            check(&g, &mut claim, x)?;
            xs.push(x);
            fold(&mut w, x);
        }
    }
    let (end, _) = read(input, &mut seed, LAST)?;
    let mut coefficients = end.clone();
    code.decode_final(&mut coefficients);
    if coefficients[w.len()..].iter().any(|&v| v != ZERO) {
        return Err("final degree");
    }
    if dot(&w, &coefficients) != claim {
        return Err("final dot");
    }
    Ok(Check {
        points,
        roots,
        end,
        seed,
    })
}
impl Check {
    pub fn caps(&self, input: &mut &[u8]) -> Result<Vec<Top>> {
        self.roots
            .iter()
            .map(|&root| Top::read(input, root))
            .collect()
    }
    pub fn query(
        &self,
        input: &mut &[u8],
        caps: &[Top],
        code: &Code,
        mut j: usize,
        mut value: F,
    ) -> Result<()> {
        for (i, top) in caps.iter().enumerate() {
            let index = j % ARITY;
            j /= ARITY;
            let data = take(input, tree::LEAF)?;
            top.check(input, WIDTHS[i], j, tree::hash_leaf(17 + i as u8, j, data))?;
            let coset: [F; ARITY] = fields(&mut &data[..], ARITY)?
                .try_into()
                .map_err(|_| "octet")?;
            if coset[index] != value {
                return Err("fold consistency");
            }
            value = code.fold(coset, j, i * STEPS, &self.points[i]);
        }
        if value != self.end[j] {
            return Err("final fold");
        }
        Ok(())
    }
}
