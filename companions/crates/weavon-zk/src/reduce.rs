use super::{
    field::{ONE, ZERO},
    *,
};
pub fn challenge(state: &mut Hash, msg: &[u8]) -> F {
    *state = tagged(12, &[state, msg]);
    Coins::new(*state).field()
}
pub fn send(out: &mut Vec<u8>, state: &mut Hash, msg: &[F]) -> F {
    let start = out.len();
    put_fields(out, msg);
    challenge(state, &out[start..])
}
pub fn read(input: &mut &[u8], state: &mut Hash, n: usize) -> Result<(Vec<F>, F)> {
    let start = *input;
    let a = fields(input, n)?;
    let x = challenge(state, &start[..start.len() - input.len()]);
    Ok((a, x))
}
pub fn weights(xs: &[F]) -> Vec<F> {
    let mut v = vec![ONE];
    for &x in xs {
        sum::expand(&mut v, x)
    }
    v
}
pub fn dot(a: &[F], b: &[F]) -> F {
    a.iter().zip(b).fold(ZERO, |s, (&x, &y)| s ^ (x * y))
}
pub fn fold(a: &mut Vec<F>, x: F) {
    for i in 0..a.len() / 2 {
        a[i] = a[2 * i] ^ ((a[2 * i] ^ a[2 * i + 1]) * x)
    }
    a.truncate(a.len() / 2);
}
pub fn product(a: &[F], b: &[F]) -> [F; 3] {
    let mut g = [ZERO; 3];
    for ([u, v], [s, t]) in a.as_chunks::<2>().0.iter().zip(b.as_chunks::<2>().0) {
        let (x, y) = (*u ^ *v, *s ^ *t);
        g[0] ^= *u * *s;
        g[1] ^= (x * *s) ^ (y * *u);
        g[2] ^= x * y;
    }
    g
}
pub fn check(poly: &[F], claim: &mut F, x: F) -> Result<()> {
    if poly[1..].iter().copied().fold(ZERO, |s, v| s ^ v) != *claim {
        return Err("product sum");
    }
    let next = F::eval(poly, x);
    #[cfg(test)]
    super::reference::round(poly, *claim, x, next);
    *claim = next;
    Ok(())
}
