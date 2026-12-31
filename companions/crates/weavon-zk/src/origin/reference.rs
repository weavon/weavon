use super::{
    Base, D, F, PACK,
    field::{ONE, ZERO},
};

fn small(x: u64, y: u64) -> u64 {
    let mut p = 0;
    for bit in 0..16 {
        if (y >> bit) & 1 != 0 {
            p ^= (x & 65535) << bit;
        }
    }
    for bit in (16..=30).rev() {
        if (p >> bit) & 1 != 0 {
            p ^= 0x1100b << (bit - 16);
        }
    }
    p
}

fn base(x: Base, y: Base) -> Base {
    let (a, c) = (u64::from(x), u64::from(y));
    let (b, d) = (a >> 16, c >> 16);
    let bd = small(b, d);
    let low = small(a, c) ^ small(bd, 0x2000);
    let high = small(a, d) ^ small(c, b) ^ bd;
    (low | (high << 16)) as Base
}

fn product(x: F, y: F) -> F {
    let mut p = [0; 2 * D - 1];
    for (i, a) in x.0.into_iter().enumerate() {
        for (j, b) in y.0.into_iter().enumerate() {
            p[i + j] ^= base(a, b);
        }
    }
    for i in (D..p.len()).rev() {
        let hi = p[i];
        p[i - D] ^= hi;
        p[i - D + 1] ^= hi;
        p[i - D + 3] ^= hi;
        p[i - D + 4] ^= hi;
    }
    F(core::array::from_fn(|i| p[i]))
}

fn evaluate(p: &[F], x: F) -> F {
    let mut power = ONE;
    let mut y = ZERO;
    for &a in p {
        y ^= product(a, power);
        power = product(power, x);
    }
    y
}

pub(super) fn round(p: &[F], claim: F, x: F, next: F) {
    assert_eq!(evaluate(p, ZERO) ^ evaluate(p, ONE), claim);
    assert_eq!(evaluate(p, x), next);
}

fn factor(level: usize, pair: usize) -> Base {
    let h = 1 << level;
    let vanish = |p: usize| (0..h).fold(1, |a, i| base(a, (p ^ i) as Base));
    let denom = vanish(h);
    let mut inv = 1;
    for _ in 1..PACK {
        inv = base(base(inv, denom), base(inv, denom));
    }
    assert_eq!(base(denom, inv), 1);
    base(vanish(2 * pair * h), inv)
}

pub(super) fn fold(mut data: [F; 8], group: usize, start: usize, xs: &[F]) -> F {
    for (i, &x) in xs.iter().enumerate() {
        let half = 4 >> i;
        for j in 0..half {
            let u = data[2 * j];
            let v = u ^ data[2 * j + 1];
            let m = factor(start + i, group * half + j);
            let a = u ^ F(v.0.map(|b| base(b, m)));
            data[j] = product(ONE ^ x, a) ^ product(x, v);
        }
    }
    data[0]
}
