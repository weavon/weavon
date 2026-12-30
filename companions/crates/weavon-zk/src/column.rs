use super::{
    circuit::WIDTH,
    field::{ONE, ZERO},
    reduce::*,
    sum::{Challenges, G, PublicPoint},
    *,
};
pub const LOG: usize = WIDTH.next_power_of_two().ilog2() as usize;
pub const SIZE: usize = (LOG * 7 + 4) * D * LIMB;
type Gate = [F; 4];
fn cubic(a: &[Gate]) -> [F; 4] {
    let mut g = [ZERO; 4];
    for &[u, v] in a.as_chunks::<2>().0 {
        let [x, y, z, w] = u;
        let [dx, dy, dz, dw] = core::array::from_fn(|i| u[i] ^ v[i]);
        let p = (x * y) ^ z;
        let q = (x * dy) ^ (y * dx) ^ dz;
        let s = dx * dy;
        g[0] ^= w * p;
        g[1] ^= (w * q) ^ (dw * p);
        g[2] ^= (w * s) ^ (dw * q);
        g[3] ^= dw * s;
    }
    g
}
fn mix(x: F) -> [F; 3] {
    [ONE, x, x * x]
}
pub fn prove(
    out: &mut Vec<u8>,
    state: &mut Hash,
    p: &PublicPoint,
    ch: &Challenges,
    mut z: Vec<F>,
    _mode: Mode,
) -> Vec<F> {
    let mut a = ch.gates(p, &z);
    a.resize(1 << LOG, [ZERO; 4]);
    let mut xs = vec![];
    while a.len() > 1 {
        let x = send(out, state, &cubic(&a));
        xs.push(x);
        for i in 0..a.len() / 2 {
            let (u, v) = (a[2 * i], a[2 * i + 1]);
            a[i] = core::array::from_fn(|j| u[j] ^ ((u[j] ^ v[j]) * x));
        }
        a.truncate(a.len() / 2);
    }
    #[cfg(test)]
    if _mode == Mode::BadColumn {
        a[0][2] ^= ONE;
    }
    let r = mix(send(out, state, &a[0][..3]));
    let (mut b, _) = adjoint::linear(p, &ch.lin, &weights(&xs), r);
    xs.clear();
    z.resize(1 << LOG, ZERO);
    while z.len() > 1 {
        let x = send(out, state, &product(&z, &b));
        xs.push(x);
        fold(&mut b, x);
        fold(&mut z, x);
    }
    send(out, state, &z);
    xs
}
pub fn verify(
    input: &mut &[u8],
    state: &mut Hash,
    p: &PublicPoint,
    ch: &Challenges,
    mut claim: F,
) -> Result<(Vec<F>, F)> {
    let mut xs = vec![];
    for _ in 0..LOG {
        let (g, x) = read(input, state, 4)?;
        check(&g, &mut claim, x)?;
        xs.push(x);
    }
    let w = weights(&xs);
    let (v, x) = read(input, state, 3)?;
    let factor = (dot(&w, &ch.gamma) * p.beta) ^ w[G];
    if (((v[0] * v[1]) ^ v[2]) * factor) != claim {
        return Err("column claim");
    }
    let r = mix(x);
    let (b, fixed) = adjoint::linear(p, &ch.lin, &w, r);
    claim = dot(&v, &r) ^ fixed;
    xs.clear();
    for _ in 0..LOG {
        let (g, x) = read(input, state, 3)?;
        check(&g, &mut claim, x)?;
        xs.push(x);
    }
    let (z, _) = read(input, state, 1)?;
    if dot(&b, &weights(&xs)) * z[0] != claim {
        return Err("wire claim");
    }
    Ok((xs, z[0]))
}
