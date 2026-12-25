//! ECDSA checks (FIPS 186-5, 6.4.2) on the curves with `a = -3`.

use super::modulus::{Limbs, Modulus, is_zero};
use super::{Curve, VerifyError};
use crate::asn1::{INTEGER, Reader, SEQUENCE, unsigned};

/// The parameters of SP 800-186 (3.2.1). `p` is the prime of the field, `b`
/// the constant of the curve, `x` and `y` the base point, and `n` its order.
struct Parameters {
    p: &'static [u8],
    b: &'static [u8],
    x: &'static [u8],
    y: &'static [u8],
    n: &'static [u8],
}

const P256: Parameters = Parameters {
    p: &[
        0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        0xFF, 0xFF,
    ],
    b: &[
        0x5A, 0xC6, 0x35, 0xD8, 0xAA, 0x3A, 0x93, 0xE7, 0xB3, 0xEB, 0xBD, 0x55, 0x76, 0x98, 0x86,
        0xBC, 0x65, 0x1D, 0x06, 0xB0, 0xCC, 0x53, 0xB0, 0xF6, 0x3B, 0xCE, 0x3C, 0x3E, 0x27, 0xD2,
        0x60, 0x4B,
    ],
    x: &[
        0x6B, 0x17, 0xD1, 0xF2, 0xE1, 0x2C, 0x42, 0x47, 0xF8, 0xBC, 0xE6, 0xE5, 0x63, 0xA4, 0x40,
        0xF2, 0x77, 0x03, 0x7D, 0x81, 0x2D, 0xEB, 0x33, 0xA0, 0xF4, 0xA1, 0x39, 0x45, 0xD8, 0x98,
        0xC2, 0x96,
    ],
    y: &[
        0x4F, 0xE3, 0x42, 0xE2, 0xFE, 0x1A, 0x7F, 0x9B, 0x8E, 0xE7, 0xEB, 0x4A, 0x7C, 0x0F, 0x9E,
        0x16, 0x2B, 0xCE, 0x33, 0x57, 0x6B, 0x31, 0x5E, 0xCE, 0xCB, 0xB6, 0x40, 0x68, 0x37, 0xBF,
        0x51, 0xF5,
    ],
    n: &[
        0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        0xFF, 0xBC, 0xE6, 0xFA, 0xAD, 0xA7, 0x17, 0x9E, 0x84, 0xF3, 0xB9, 0xCA, 0xC2, 0xFC, 0x63,
        0x25, 0x51,
    ],
};

const P384: Parameters = Parameters {
    p: &[
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        0xFF, 0xFE, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF,
        0xFF, 0xFF, 0xFF,
    ],
    b: &[
        0xB3, 0x31, 0x2F, 0xA7, 0xE2, 0x3E, 0xE7, 0xE4, 0x98, 0x8E, 0x05, 0x6B, 0xE3, 0xF8, 0x2D,
        0x19, 0x18, 0x1D, 0x9C, 0x6E, 0xFE, 0x81, 0x41, 0x12, 0x03, 0x14, 0x08, 0x8F, 0x50, 0x13,
        0x87, 0x5A, 0xC6, 0x56, 0x39, 0x8D, 0x8A, 0x2E, 0xD1, 0x9D, 0x2A, 0x85, 0xC8, 0xED, 0xD3,
        0xEC, 0x2A, 0xEF,
    ],
    x: &[
        0xAA, 0x87, 0xCA, 0x22, 0xBE, 0x8B, 0x05, 0x37, 0x8E, 0xB1, 0xC7, 0x1E, 0xF3, 0x20, 0xAD,
        0x74, 0x6E, 0x1D, 0x3B, 0x62, 0x8B, 0xA7, 0x9B, 0x98, 0x59, 0xF7, 0x41, 0xE0, 0x82, 0x54,
        0x2A, 0x38, 0x55, 0x02, 0xF2, 0x5D, 0xBF, 0x55, 0x29, 0x6C, 0x3A, 0x54, 0x5E, 0x38, 0x72,
        0x76, 0x0A, 0xB7,
    ],
    y: &[
        0x36, 0x17, 0xDE, 0x4A, 0x96, 0x26, 0x2C, 0x6F, 0x5D, 0x9E, 0x98, 0xBF, 0x92, 0x92, 0xDC,
        0x29, 0xF8, 0xF4, 0x1D, 0xBD, 0x28, 0x9A, 0x14, 0x7C, 0xE9, 0xDA, 0x31, 0x13, 0xB5, 0xF0,
        0xB8, 0xC0, 0x0A, 0x60, 0xB1, 0xCE, 0x1D, 0x7E, 0x81, 0x9D, 0x7A, 0x43, 0x1D, 0x7C, 0x90,
        0xEA, 0x0E, 0x5F,
    ],
    n: &[
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xC7, 0x63, 0x4D, 0x81, 0xF4, 0x37,
        0x2D, 0xDF, 0x58, 0x1A, 0x0D, 0xB2, 0x48, 0xB0, 0xA7, 0x7A, 0xEC, 0xEC, 0x19, 0x6A, 0xCC,
        0xC5, 0x29, 0x73,
    ],
};

const P521: Parameters = Parameters {
    p: &[
        0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    ],
    b: &[
        0x00, 0x51, 0x95, 0x3E, 0xB9, 0x61, 0x8E, 0x1C, 0x9A, 0x1F, 0x92, 0x9A, 0x21, 0xA0, 0xB6,
        0x85, 0x40, 0xEE, 0xA2, 0xDA, 0x72, 0x5B, 0x99, 0xB3, 0x15, 0xF3, 0xB8, 0xB4, 0x89, 0x91,
        0x8E, 0xF1, 0x09, 0xE1, 0x56, 0x19, 0x39, 0x51, 0xEC, 0x7E, 0x93, 0x7B, 0x16, 0x52, 0xC0,
        0xBD, 0x3B, 0xB1, 0xBF, 0x07, 0x35, 0x73, 0xDF, 0x88, 0x3D, 0x2C, 0x34, 0xF1, 0xEF, 0x45,
        0x1F, 0xD4, 0x6B, 0x50, 0x3F, 0x00,
    ],
    x: &[
        0x00, 0xC6, 0x85, 0x8E, 0x06, 0xB7, 0x04, 0x04, 0xE9, 0xCD, 0x9E, 0x3E, 0xCB, 0x66, 0x23,
        0x95, 0xB4, 0x42, 0x9C, 0x64, 0x81, 0x39, 0x05, 0x3F, 0xB5, 0x21, 0xF8, 0x28, 0xAF, 0x60,
        0x6B, 0x4D, 0x3D, 0xBA, 0xA1, 0x4B, 0x5E, 0x77, 0xEF, 0xE7, 0x59, 0x28, 0xFE, 0x1D, 0xC1,
        0x27, 0xA2, 0xFF, 0xA8, 0xDE, 0x33, 0x48, 0xB3, 0xC1, 0x85, 0x6A, 0x42, 0x9B, 0xF9, 0x7E,
        0x7E, 0x31, 0xC2, 0xE5, 0xBD, 0x66,
    ],
    y: &[
        0x01, 0x18, 0x39, 0x29, 0x6A, 0x78, 0x9A, 0x3B, 0xC0, 0x04, 0x5C, 0x8A, 0x5F, 0xB4, 0x2C,
        0x7D, 0x1B, 0xD9, 0x98, 0xF5, 0x44, 0x49, 0x57, 0x9B, 0x44, 0x68, 0x17, 0xAF, 0xBD, 0x17,
        0x27, 0x3E, 0x66, 0x2C, 0x97, 0xEE, 0x72, 0x99, 0x5E, 0xF4, 0x26, 0x40, 0xC5, 0x50, 0xB9,
        0x01, 0x3F, 0xAD, 0x07, 0x61, 0x35, 0x3C, 0x70, 0x86, 0xA2, 0x72, 0xC2, 0x40, 0x88, 0xBE,
        0x94, 0x76, 0x9F, 0xD1, 0x66, 0x50,
    ],
    n: &[
        0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        0xFF, 0xFF, 0xFF, 0xFA, 0x51, 0x86, 0x87, 0x83, 0xBF, 0x2F, 0x96, 0x6B, 0x7F, 0xCC, 0x01,
        0x48, 0xF7, 0x09, 0xA5, 0xD0, 0x3B, 0xB5, 0xC9, 0xB8, 0x89, 0x9C, 0x47, 0xAE, 0xBB, 0x6F,
        0xB7, 0x1E, 0x91, 0x38, 0x64, 0x09,
    ],
};

const MOST_LIMBS: usize = P521.p.len().div_ceil(8);

type Element = [u64; MOST_LIMBS];

#[derive(Clone, Copy)]
struct JacobianPoint {
    x: Element,
    y: Element,
    z: Element,
}

struct Field {
    p: Modulus,
    len: usize,
}

type Operation = fn(&Modulus, &[u64], &[u64]) -> Limbs;

impl Field {
    fn new(p: &[u8]) -> Option<Self> {
        let p = Modulus::new(p)?;
        let len = p.one().len();
        (len <= MOST_LIMBS).then_some(Field { p, len })
    }

    fn element(&self, limbs: &Limbs) -> Element {
        std::array::from_fn(|at| limbs.get(at).copied().unwrap_or(0))
    }

    fn limbs<'e>(&self, element: &'e Element) -> &'e [u64] {
        &element[..self.len]
    }

    fn calculate(&self, operation: Operation, a: &Element, b: &Element) -> Element {
        self.element(&operation(&self.p, self.limbs(a), self.limbs(b)))
    }

    fn mul(&self, a: &Element, b: &Element) -> Element {
        self.calculate(Modulus::mul, a, b)
    }

    fn sub(&self, a: &Element, b: &Element) -> Element {
        self.calculate(Modulus::sub, a, b)
    }

    fn sum(&self, a: &Element, b: &Element) -> Element {
        self.calculate(Modulus::add, a, b)
    }

    fn twice(&self, value: &Element) -> Element {
        self.sum(value, value)
    }

    fn one(&self) -> Element {
        self.element(&self.p.one())
    }

    fn infinity(&self) -> JacobianPoint {
        let one = self.one();
        JacobianPoint {
            x: one,
            y: one,
            z: [0; MOST_LIMBS],
        }
    }

    fn read(&self, bytes: &[u8]) -> Option<Element> {
        let number = self.p.number(bytes)?;
        Some(self.element(&self.p.to_montgomery(&number)))
    }

    fn rhs(&self, x: &Element, b: &Element) -> Element {
        let one = self.one();
        let three = self.sum(&self.twice(&one), &one);
        let slope = self.sub(&self.mul(x, x), &three);
        self.sum(&self.mul(&slope, x), b)
    }

    fn point(&self, x: &[u8], y: &[u8], b: &[u8]) -> Option<JacobianPoint> {
        let (x, y, b) = (self.read(x)?, self.read(y)?, self.read(b)?);
        let right = self.rhs(&x, &b);
        (self.mul(&y, &y) == right).then_some(JacobianPoint {
            x,
            y,
            z: self.one(),
        })
    }

    fn compressed_point(&self, x: &[u8], odd: bool, b: &[u8]) -> Option<(JacobianPoint, Limbs)> {
        let (x, b) = (self.read(x)?, self.read(b)?);
        let right = self.rhs(&x, &b);
        let mut y = self.element(&self.p.sqrt_modulo_prime_3_mod_4(self.limbs(&right))?);
        let mut y_std = self.p.montgomery_reduce(self.limbs(&y));
        if (y_std.first().copied().unwrap_or(0) & 1 == 1) != odd {
            let zero = [0; MOST_LIMBS];
            y = self.sub(&zero, &y);
            y_std = self.p.sub(self.limbs(&zero), &y_std);
        }
        if (y_std.first().copied().unwrap_or(0) & 1 == 1) != odd {
            return None;
        }
        Some((
            JacobianPoint {
                x,
                y,
                z: self.one(),
            },
            y_std,
        ))
    }

    fn decode_key(
        &self,
        key: &[u8],
        b: &[u8],
    ) -> Result<(JacobianPoint, Option<Limbs>), VerifyError> {
        let len = self.p.byte_len();
        match key.split_first() {
            Some((&4, rest)) if rest.len() == 2 * len => {
                let (x, y) = rest.split_at(len);
                let point = self.point(x, y, b).ok_or(VerifyError::Invalid)?;
                Ok((point, None))
            }
            Some((prefix @ (2 | 3), x)) if x.len() == len => {
                let (point, y) = self
                    .compressed_point(x, *prefix == 3, b)
                    .ok_or(VerifyError::Invalid)?;
                Ok((point, Some(y)))
            }
            _ => Err(VerifyError::Unsupported),
        }
    }

    fn double(&self, point: &JacobianPoint) -> JacobianPoint {
        let delta = self.mul(&point.z, &point.z);
        let gamma = self.mul(&point.y, &point.y);
        let beta = self.mul(&point.x, &gamma);
        let product = self.mul(&self.sub(&point.x, &delta), &self.sum(&point.x, &delta));
        let alpha = self.sum(&self.twice(&product), &product);
        let four_beta = self.twice(&self.twice(&beta));
        let x = self.sub(&self.mul(&alpha, &alpha), &self.twice(&four_beta));
        let sum = self.sum(&point.y, &point.z);
        let z = self.sub(&self.sub(&self.mul(&sum, &sum), &gamma), &delta);
        let gamma_squared = self.mul(&gamma, &gamma);
        let eight_gamma_squared = self.twice(&self.twice(&self.twice(&gamma_squared)));
        let y = self.sub(
            &self.mul(&alpha, &self.sub(&four_beta, &x)),
            &eight_gamma_squared,
        );
        JacobianPoint { x, y, z }
    }

    fn add(&self, a: &JacobianPoint, b: &JacobianPoint) -> JacobianPoint {
        if is_zero(&a.z) {
            return *b;
        }
        if is_zero(&b.z) {
            return *a;
        }
        let (a_square, b_square) = (self.mul(&a.z, &a.z), self.mul(&b.z, &b.z));
        let (u1, u2) = (self.mul(&a.x, &b_square), self.mul(&b.x, &a_square));
        let s1 = self.mul(&a.y, &self.mul(&b_square, &b.z));
        let s2 = self.mul(&b.y, &self.mul(&a_square, &a.z));
        let (h, r) = (self.sub(&u2, &u1), self.sub(&s2, &s1));
        if is_zero(&h) {
            return match is_zero(&r) {
                true => self.double(a),
                false => self.infinity(),
            };
        }
        let h_square = self.mul(&h, &h);
        let h_cube = self.mul(&h_square, &h);
        let v = self.mul(&u1, &h_square);
        let x = self.sub(&self.sub(&self.mul(&r, &r), &h_cube), &self.twice(&v));
        let y = self.sub(&self.mul(&r, &self.sub(&v, &x)), &self.mul(&s1, &h_cube));
        let z = self.mul(&h, &self.mul(&a.z, &b.z));
        JacobianPoint { x, y, z }
    }

    fn sum_of_products(
        &self,
        u: &[u8],
        a: &JacobianPoint,
        v: &[u8],
        b: &JacobianPoint,
    ) -> JacobianPoint {
        let both = self.add(a, b);
        let mut sum = self.infinity();
        for (u, v) in u.iter().zip(v) {
            for bit in (0..8).rev() {
                sum = self.double(&sum);
                sum = match (u >> bit & 1, v >> bit & 1) {
                    (1, 1) => self.add(&sum, &both),
                    (1, _) => self.add(&sum, a),
                    (_, 1) => self.add(&sum, b),
                    _ => sum,
                };
            }
        }
        sum
    }
}

fn parameters(curve: Curve) -> &'static Parameters {
    match curve {
        Curve::P256 => &P256,
        Curve::P384 => &P384,
        Curve::P521 => &P521,
    }
}

pub(super) fn uncompressed_point(curve: Curve, key: &[u8]) -> Option<Vec<u8>> {
    let parameters = parameters(curve);
    let field = Field::new(parameters.p)?;
    let (_, y) = field.decode_key(key, parameters.b).ok()?;
    match y {
        None => Some(key.to_vec()),
        Some(y) => {
            let mut out = Vec::with_capacity(1 + 2 * parameters.p.len());
            out.push(4);
            out.extend_from_slice(&key[1..]);
            out.extend_from_slice(&field.p.bytes(&y));
            Some(out)
        }
    }
}

pub(super) fn verify(
    curve: Curve,
    key: &[u8],
    digest: &[u8],
    signature: &[u8],
) -> Result<(), VerifyError> {
    let parameters = parameters(curve);
    let unsupported = VerifyError::Unsupported;
    let field = Field::new(parameters.p).ok_or(unsupported)?;
    let order = Modulus::new(parameters.n).ok_or(unsupported)?;
    let base = field
        .point(parameters.x, parameters.y, parameters.b)
        .ok_or(unsupported)?;
    let (key, _) = field.decode_key(key, parameters.b)?;

    let (r, s) = read_signature(signature).ok_or(VerifyError::Invalid)?;
    let scalar = |bytes: &[u8]| order.number(bytes).filter(|number| !is_zero(number));
    let (r, s) = scalar(r).zip(scalar(s)).ok_or(VerifyError::Invalid)?;
    let inverse = order.invert_modulo_prime(&order.to_montgomery(&s));
    let leftmost = &digest[..digest.len().min(order.byte_len())];
    let digest = order.reduce_once(&order.limbs(leftmost));
    let times_inverse = |number: &Limbs| order.bytes(&order.mul(number, &inverse));
    let sum = field.sum_of_products(&times_inverse(&digest), &base, &times_inverse(&r), &key);
    if is_zero(&sum.z) {
        return Err(VerifyError::Invalid);
    }
    let z_inverse = field.p.invert_modulo_prime(field.limbs(&sum.z));
    let square = field.p.mul(&z_inverse, &z_inverse);
    let x = field.p.mul(field.limbs(&sum.x), &square);
    match order.reduce_once(&field.p.montgomery_reduce(&x)) == r {
        true => Ok(()),
        false => Err(VerifyError::Invalid),
    }
}

fn read_signature(signature: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut outer = Reader::new(signature);
    let mut parts = outer.enter(SEQUENCE).ok()?;
    outer.finish().ok()?;
    let r = unsigned(parts.value(INTEGER).ok()?).ok()?;
    let s = unsigned(parts.value(INTEGER).ok()?).ok()?;
    parts.finish().ok()?;
    Some((r, s))
}
