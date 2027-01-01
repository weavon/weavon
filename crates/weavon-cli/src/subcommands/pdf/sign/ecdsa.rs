//! ECDSA signatures (FIPS 186-5, 6.4.1) on P-256 and P-384, with the nonce of
//! RFC 6979.
//!
//! No memory index depends on the key or on the nonce, and only `has_scalar`
//! branches on them. `black_box` hides each mask from the optimizer, but Rust
//! does not guarantee the result.

use std::hint::black_box;
use std::ops::Deref;

use weavon_trust::HashAlgorithm;

use crate::subcommands::check::x509::Secret;

const WORDS: usize = 6;
const BITS: usize = 64 * WORDS;

/// The 64-bit words of a number, the lowest word first.
type Words = [u64; WORDS];

struct SecretWords(Words);

impl Deref for SecretWords {
    type Target = Words;

    fn deref(&self) -> &Words {
        &self.0
    }
}

impl Drop for SecretWords {
    fn drop(&mut self) {
        self.0 = ZERO;
        black_box(&self.0);
    }
}

const ZERO: Words = [0; WORDS];
const ONE: Words = [1, 0, 0, 0, 0, 0];

/// The parameters of SP 800-186 (3.2.1) of a curve with `a = -3`.
pub(super) struct Curve {
    prime: Words,
    b: Words,
    base_x: Words,
    base_y: Words,
    order: Words,
    byte_len: usize,
    pub(super) algorithm: HashAlgorithm,
    hash: fn(&[u8]) -> Words,
    hash_block_len: usize,
}

const fn lowest_first(words: Words) -> Words {
    let mut out = ZERO;
    let mut at = 0;
    while at < WORDS {
        out[at] = words[WORDS - 1 - at];
        at += 1;
    }
    out
}

pub(super) static P256: Curve = Curve {
    prime: lowest_first([
        0,
        0,
        0xFFFF_FFFF_0000_0001,
        0x0000_0000_0000_0000,
        0x0000_0000_FFFF_FFFF,
        0xFFFF_FFFF_FFFF_FFFF,
    ]),
    b: lowest_first([
        0,
        0,
        0x5AC6_35D8_AA3A_93E7,
        0xB3EB_BD55_7698_86BC,
        0x651D_06B0_CC53_B0F6,
        0x3BCE_3C3E_27D2_604B,
    ]),
    base_x: lowest_first([
        0,
        0,
        0x6B17_D1F2_E12C_4247,
        0xF8BC_E6E5_63A4_40F2,
        0x7703_7D81_2DEB_33A0,
        0xF4A1_3945_D898_C296,
    ]),
    base_y: lowest_first([
        0,
        0,
        0x4FE3_42E2_FE1A_7F9B,
        0x8EE7_EB4A_7C0F_9E16,
        0x2BCE_3357_6B31_5ECE,
        0xCBB6_4068_37BF_51F5,
    ]),
    order: lowest_first([
        0,
        0,
        0xFFFF_FFFF_0000_0000,
        0xFFFF_FFFF_FFFF_FFFF,
        0xBCE6_FAAD_A717_9E84,
        0xF3B9_CAC2_FC63_2551,
    ]),
    byte_len: 32,
    algorithm: HashAlgorithm::Sha256,
    hash: |data| from_bytes(&weavon::shared::sha256(data)),
    hash_block_len: 64,
};

pub(super) static P384: Curve = Curve {
    prime: lowest_first([
        0xFFFF_FFFF_FFFF_FFFF,
        0xFFFF_FFFF_FFFF_FFFF,
        0xFFFF_FFFF_FFFF_FFFF,
        0xFFFF_FFFF_FFFF_FFFE,
        0xFFFF_FFFF_0000_0000,
        0x0000_0000_FFFF_FFFF,
    ]),
    b: lowest_first([
        0xB331_2FA7_E23E_E7E4,
        0x988E_056B_E3F8_2D19,
        0x181D_9C6E_FE81_4112,
        0x0314_088F_5013_875A,
        0xC656_398D_8A2E_D19D,
        0x2A85_C8ED_D3EC_2AEF,
    ]),
    base_x: lowest_first([
        0xAA87_CA22_BE8B_0537,
        0x8EB1_C71E_F320_AD74,
        0x6E1D_3B62_8BA7_9B98,
        0x59F7_41E0_8254_2A38,
        0x5502_F25D_BF55_296C,
        0x3A54_5E38_7276_0AB7,
    ]),
    base_y: lowest_first([
        0x3617_DE4A_9626_2C6F,
        0x5D9E_98BF_9292_DC29,
        0xF8F4_1DBD_289A_147C,
        0xE9DA_3113_B5F0_B8C0,
        0x0A60_B1CE_1D7E_819D,
        0x7A43_1D7C_90EA_0E5F,
    ]),
    order: lowest_first([
        0xFFFF_FFFF_FFFF_FFFF,
        0xFFFF_FFFF_FFFF_FFFF,
        0xFFFF_FFFF_FFFF_FFFF,
        0xC763_4D81_F437_2DDF,
        0x581A_0DB2_48B0_A77A,
        0xECEC_196A_CCC5_2973,
    ]),
    byte_len: 48,
    algorithm: HashAlgorithm::Sha384,
    hash: |data| from_bytes(&weavon::pack::sha384(data)),
    hash_block_len: 128,
};

/// Returns a word with all bits set for `bit` 1, and 0 for `bit` 0.
fn mask(bit: u64) -> u64 {
    black_box(bit).wrapping_neg()
}

/// Returns `a` for a mask with all bits set, and `b` for the mask 0.
fn select(mask: u64, a: &Words, b: &Words) -> Words {
    std::array::from_fn(|at| (a[at] & mask) | (b[at] & !mask))
}

fn add_words(a: &Words, b: &Words) -> (Words, u64) {
    let mut carry = 0;
    let sum = std::array::from_fn(|at| {
        let sum = u128::from(a[at]) + u128::from(b[at]) + u128::from(carry);
        carry = (sum >> 64) as u64;
        sum as u64
    });
    (sum, carry)
}

fn subtract_words(a: &Words, b: &Words) -> (Words, u64) {
    let mut borrow = 0;
    let difference = std::array::from_fn(|at| {
        let difference = u128::from(a[at])
            .wrapping_sub(u128::from(b[at]))
            .wrapping_sub(u128::from(borrow));
        borrow = (difference >> 127) as u64;
        difference as u64
    });
    (difference, borrow)
}

/// Returns the low and the high word of `sum + a * b + carry`.
fn multiply_add(sum: u64, a: u64, b: u64, carry: u64) -> (u64, u64) {
    let value = u128::from(a) * u128::from(b) + u128::from(sum) + u128::from(carry);
    (value as u64, (value >> 64) as u64)
}

fn is_zero(a: &Words) -> bool {
    a.iter().fold(0, |all, word| all | word) == 0
}

fn from_bytes(bytes: &[u8]) -> Words {
    let mut words = ZERO;
    let (chunks, _) = bytes.as_chunks::<8>();
    for (word, chunk) in words.iter_mut().zip(chunks.iter().rev()) {
        *word = u64::from_be_bytes(*chunk);
    }
    words
}

fn to_bytes(a: &Words, len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    for word in a[..len / 8].iter().rev() {
        out.extend_from_slice(&word.to_be_bytes());
    }
    out
}

struct Montgomery {
    m: Words,
    /// `-1 / m` modulo `2^64`.
    negative_inverse: u64,
    one: Words,
    r_squared: Words,
}

impl Montgomery {
    #[cold]
    #[inline(never)]
    fn new(m: Words) -> Self {
        let inverse = (0..6).fold(1u64, |inverse, _| {
            inverse.wrapping_mul(2u64.wrapping_sub(m[0].wrapping_mul(inverse)))
        });
        let mut field = Montgomery {
            m,
            negative_inverse: inverse.wrapping_neg(),
            one: ZERO,
            r_squared: ZERO,
        };
        let shift = |value| (0..BITS).fold(value, |value, _| field.add(&value, &value));
        let one = shift(ONE);
        (field.one, field.r_squared) = (one, shift(one));
        field
    }

    fn reduce_once(&self, value: &Words, high: u64) -> Words {
        let (less, borrow) = subtract_words(value, &self.m);
        select(mask(borrow & !high), value, &less)
    }

    fn add(&self, a: &Words, b: &Words) -> Words {
        let (sum, carry) = add_words(a, b);
        self.reduce_once(&sum, carry)
    }

    fn subtract(&self, a: &Words, b: &Words) -> Words {
        let (difference, borrow) = subtract_words(a, b);
        let back = select(mask(borrow), &self.m, &ZERO);
        add_words(&difference, &back).0
    }

    #[cold]
    #[inline(never)]
    fn multiply(&self, a: &Words, b: &Words) -> Words {
        let mut sum = ZERO;
        let mut high = 0;
        for &word in b {
            let mut carry = 0;
            for (sum, &a) in sum.iter_mut().zip(a) {
                (*sum, carry) = multiply_add(*sum, a, word, carry);
            }
            let top = u128::from(high) + u128::from(carry);
            let factor = sum[0].wrapping_mul(self.negative_inverse);
            (_, carry) = multiply_add(sum[0], factor, self.m[0], 0);
            for at in 1..WORDS {
                (sum[at - 1], carry) = multiply_add(sum[at], factor, self.m[at], carry);
            }
            let top = top + u128::from(carry);
            sum[WORDS - 1] = top as u64;
            high = (top >> 64) as u64;
        }
        self.reduce_once(&sum, high)
    }

    fn enter_montgomery(&self, a: &Words) -> Words {
        self.multiply(a, &self.r_squared)
    }

    fn leave_montgomery(&self, a: &Words) -> Words {
        self.multiply(a, &ONE)
    }

    /// Returns `1 / a` in the Montgomery form, as `a` to the power `m - 2`.
    /// The branch depends on the prime only.
    fn invert(&self, a: &Words) -> Words {
        let exponent = subtract_words(&self.m, &[2, 0, 0, 0, 0, 0]).0;
        let mut power = self.one;
        for bit in (0..BITS).rev() {
            power = self.multiply(&power, &power);
            if exponent[bit / 64] >> (bit % 64) & 1 == 1 {
                power = self.multiply(&power, a);
            }
        }
        power
    }
}

/// A point with the projective coordinates `(x / z, y / z)`.
#[derive(Clone, Copy)]
struct Point {
    x: Words,
    y: Words,
    z: Words,
}

struct Group {
    order_bits: usize,
    field: Montgomery,
    b: Words,
    base: Point,
}

impl Group {
    fn new(curve: &Curve) -> Self {
        let field = Montgomery::new(curve.prime);
        let [b, x, y] =
            [&curve.b, &curve.base_x, &curve.base_y].map(|value| field.enter_montgomery(value));
        let z = field.one;
        Group {
            order_bits: 8 * curve.byte_len,
            field,
            b,
            base: Point { x, y, z },
        }
    }

    /// Adds two points with the complete formulas for `a = -3` of Renes,
    /// Costello and Batina (2015, algorithm 4). They are correct for equal
    /// points and for the point at infinity.
    #[cold]
    #[inline(never)]
    fn add(&self, p: &Point, q: &Point) -> Point {
        let f = &self.field;
        let three_times = |value: &Words| f.add(&f.add(value, value), value);
        let xx = f.multiply(&p.x, &q.x);
        let yy = f.multiply(&p.y, &q.y);
        let zz = f.multiply(&p.z, &q.z);
        let cross = |p1, p2, q1, q2, first, second| {
            let product = f.multiply(&f.add(p1, p2), &f.add(q1, q2));
            f.subtract(&product, &f.add(first, second))
        };
        let xy = cross(&p.x, &p.y, &q.x, &q.y, &xx, &yy);
        let yz = cross(&p.y, &p.z, &q.y, &q.z, &yy, &zz);
        let xz = cross(&p.x, &p.z, &q.x, &q.z, &xx, &zz);
        let u = three_times(&f.subtract(&xz, &f.multiply(&self.b, &zz)));
        let (minus, plus) = (f.subtract(&yy, &u), f.add(&yy, &u));
        let three_zz = three_times(&zz);
        let v = f.subtract(&f.multiply(&self.b, &xz), &f.add(&three_zz, &xx));
        let v = three_times(&v);
        let w = f.subtract(&three_times(&xx), &three_zz);
        Point {
            x: f.subtract(&f.multiply(&xy, &plus), &f.multiply(&yz, &v)),
            y: f.add(&f.multiply(&plus, &minus), &f.multiply(&w, &v)),
            z: f.add(&f.multiply(&yz, &minus), &f.multiply(&xy, &w)),
        }
    }

    /// Returns `x` and `y` of `scalar` times the base point. `scalar` is not
    /// 0 and below the order.
    #[cold]
    #[inline(never)]
    fn multiply_base(&self, scalar: &Words) -> (Words, Words) {
        let f = &self.field;
        let mut sum = Point {
            x: ZERO,
            y: f.one,
            z: ZERO,
        };
        for bit in (0..self.order_bits).rev() {
            sum = self.add(&sum, &sum);
            let more = self.add(&sum, &self.base);
            let is_set = mask(scalar[bit / 64] >> (bit % 64) & 1);
            sum = Point {
                x: select(is_set, &more.x, &sum.x),
                y: select(is_set, &more.y, &sum.y),
                z: select(is_set, &more.z, &sum.z),
            };
        }
        let inverse = f.invert(&sum.z);
        let affine = |value| f.leave_montgomery(&f.multiply(value, &inverse));
        (affine(&sum.x), affine(&sum.y))
    }
}

pub(super) struct PrivateKey {
    pub(super) curve: &'static Curve,
    secret: SecretWords,
}

impl PrivateKey {
    /// Reads the bytes of `privateKey` of RFC 5915. Returns `None` for a
    /// number that is not a key of `curve`.
    pub(super) fn new(curve: &'static Curve, bytes: &[u8]) -> Option<Self> {
        let secret = SecretWords(from_bytes(bytes));
        (bytes.len() == curve.byte_len && curve.has_scalar(&secret))
            .then_some(PrivateKey { curve, secret })
    }

    /// Returns the public key in the form of SEC 1 (2.3.3), not compressed.
    pub(super) fn public_key(&self) -> Vec<u8> {
        let (x, y) = Group::new(self.curve).multiply_base(&self.secret);
        let [x, y] = [x, y].map(|value| to_bytes(&value, self.curve.byte_len));
        [vec![4], x, y].concat()
    }

    /// Returns the DER form `Ecdsa-Sig-Value` (RFC 3279, 2.2.3).
    #[cold]
    #[inline(never)]
    pub(super) fn sign(&self, message: &[u8]) -> Vec<u8> {
        let curve = self.curve;
        let order = Montgomery::new(curve.order);
        let group = Group::new(curve);
        let digest = order.reduce_once(&(curve.hash)(message), 0);
        let mut nonces = Nonces::new(curve, &self.secret, &digest);
        loop {
            let nonce = nonces.next_scalar();
            let (x, _) = group.multiply_base(&nonce);
            let r = order.reduce_once(&x, 0);
            let product = order.multiply(&order.enter_montgomery(&r), &self.secret);
            let product = SecretWords(product);
            let sum = SecretWords(order.add(&digest, &product));
            let nonce = SecretWords(order.enter_montgomery(&nonce));
            let inverse = SecretWords(order.invert(&nonce));
            let s = order.multiply(&inverse, &sum);
            if !is_zero(&r) && !is_zero(&s) {
                return signature(&to_bytes(&r, curve.byte_len), &to_bytes(&s, curve.byte_len));
            }
        }
    }
}

fn signature(r: &[u8], s: &[u8]) -> Vec<u8> {
    let mut numbers = Vec::new();
    for number in [r, s] {
        let zeros = number.iter().take_while(|&&byte| byte == 0).count();
        let digits = &number[zeros..];
        let sign = digits.first().is_some_and(|byte| byte & 0x80 != 0);
        numbers.extend([2, (digits.len() + usize::from(sign)) as u8]);
        numbers.extend(sign.then_some(0));
        numbers.extend_from_slice(digits);
    }
    [vec![0x30, numbers.len() as u8], numbers].concat()
}

impl Curve {
    fn has_scalar(&self, number: &Words) -> bool {
        !is_zero(number) && subtract_words(number, &self.order).1 == 1
    }

    /// HMAC (RFC 2104) of `parts`.
    #[cold]
    #[inline(never)]
    fn hmac(&self, key: &Words, parts: &[&[u8]]) -> SecretWords {
        let padded = |pad: u8, parts: &[&[u8]]| {
            let len = parts.iter().map(|part| part.len()).sum::<usize>();
            let mut data = Secret(Vec::with_capacity(self.hash_block_len + len));
            data.0
                .extend_from_slice(&Secret(to_bytes(key, self.byte_len)).0);
            data.0.resize(self.hash_block_len, 0);
            data.0.iter_mut().for_each(|byte| *byte ^= pad);
            for part in parts {
                data.0.extend_from_slice(part);
            }
            SecretWords((self.hash)(&data.0))
        };
        let inner = Secret(to_bytes(&padded(0x36, parts), self.byte_len));
        padded(0x5c, &[&inner.0])
    }
}

/// The nonces of RFC 6979 (3.2) for one key and one digest.
struct Nonces {
    curve: &'static Curve,
    key: SecretWords,
    value: SecretWords,
}

impl Nonces {
    fn new(curve: &'static Curve, secret: &Words, digest: &Words) -> Self {
        let mut nonces = Nonces {
            curve,
            key: SecretWords(ZERO),
            value: SecretWords([u64::from_be_bytes([1; 8]); WORDS]),
        };
        let secret = Secret(to_bytes(secret, curve.byte_len));
        let digest = to_bytes(digest, curve.byte_len);
        nonces.update(&[&[0], &secret.0, &digest]);
        nonces.update(&[&[1], &secret.0, &digest]);
        nonces
    }

    fn update(&mut self, parts: &[&[u8]]) {
        let value = Secret(to_bytes(&self.value, self.curve.byte_len));
        self.key = self
            .curve
            .hmac(&self.key, &[&[&value.0[..]], parts].concat());
        self.next_value();
    }

    fn next_value(&mut self) {
        let value = Secret(to_bytes(&self.value, self.curve.byte_len));
        self.value = self.curve.hmac(&self.key, &[&value.0]);
    }

    fn next_scalar(&mut self) -> SecretWords {
        loop {
            self.next_value();
            let number = SecretWords(*self.value);
            self.update(&[&[0]]);
            if self.curve.has_scalar(&number) {
                return number;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(hex: &str) -> Vec<u8> {
        let digits = hex.as_bytes().as_chunks::<2>().0.iter();
        let byte = |pair: &[u8; 2]| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok();
        digits.map(byte).collect::<Option<_>>().unwrap_or_default()
    }

    /// Checks the signatures of RFC 6979 (A.2) for a key on `curve`.
    fn check(
        curve: &'static Curve,
        key: &str,
        point: [&str; 2],
        signatures: [(&str, &str, &str); 2],
    ) {
        let key = PrivateKey::new(curve, &bytes(key)).unwrap();
        assert_eq!(
            key.public_key(),
            bytes(&["04", point[0], point[1]].concat())
        );
        for (message, r, s) in signatures {
            assert_eq!(
                key.sign(message.as_bytes()),
                signature(&bytes(r), &bytes(s)),
                "{message}"
            );
        }
    }

    #[test]
    fn p256_signatures_are_those_of_rfc_6979() {
        check(
            &P256,
            "C9AFA9D845BA75166B5C215767B1D6934E50C3DB36E89B127B8A622B120F6721",
            [
                "60FED4BA255A9D31C961EB74C6356D68C049B8923B61FA6CE669622E60F29FB6",
                "7903FE1008B8BC99A41AE9E95628BC64F2F1B20C2D7E9F5177A3C294D4462299",
            ],
            [
                (
                    "sample",
                    "EFD48B2AACB6A8FD1140DD9CD45E81D69D2C877B56AAF991C34D0EA84EAF3716",
                    "F7CB1C942D657C41D436C7A1B6E29F65F3E900DBB9AFF4064DC4AB2F843ACDA8",
                ),
                (
                    "test",
                    "F1ABB023518351CD71D881567B1EA663ED3EFCF6C5132B354F28D3B0B7D38367",
                    "019F4113742A2B14BD25926B49C649155F267E60D3814B4C0CC84250E46F0083",
                ),
            ],
        );
    }

    #[test]
    fn p384_signatures_are_those_of_rfc_6979() {
        check(
            &P384,
            "6B9D3DAD2E1B8C1C05B19875B6659F4DE23C3B667BF297BA9AA47740787137D896D5724E4C70A825F872C9EA60D2EDF5",
            [
                "EC3A4E415B4E19A4568618029F427FA5DA9A8BC4AE92E02E06AAE5286B300C64DEF8F0EA9055866064A254515480BC13",
                "8015D9B72D7D57244EA8EF9AC0C621896708A59367F9DFB9F54CA84B3F1C9DB1288B231C3AE0D4FE7344FD2533264720",
            ],
            [
                (
                    "sample",
                    "94EDBB92A5ECB8AAD4736E56C691916B3F88140666CE9FA73D64C4EA95AD133C81A648152E44ACF96E36DD1E80FABE46",
                    "99EF4AEB15F178CEA1FE40DB2603138F130E740A19624526203B6351D0A3A94FA329C145786E679E7B82C71A38628AC8",
                ),
                (
                    "test",
                    "8203B63D3C853E8D77227FB377BCF7B7B772E97892A80F36AB775D509D7A5FEB0542A7F0812998DA8F1DD3CA3CF023DB",
                    "DDD0760448D42D8A43AF45AF836FCE4DE8BE06B485E9B61B827C2F13173923E06A739F040649A667BF3B828246BAA5A5",
                ),
            ],
        );
    }

    #[test]
    fn a_key_is_a_number_from_1_to_the_order_minus_1() {
        for (last, is_key) in [(0x00, false), (0x01, true)] {
            let mut key = [0; 48];
            key[47] = last;
            assert_eq!(PrivateKey::new(&P384, &key).is_some(), is_key, "{last}");
        }
        let mut order = to_bytes(&P384.order, 48);
        assert!(PrivateKey::new(&P384, &order).is_none());
        order[47] -= 1;
        let largest = PrivateKey::new(&P384, &order).unwrap();
        // The largest key is the negative of 1, so its point has the `x` of
        // the base point.
        assert_eq!(largest.public_key()[1..49], to_bytes(&P384.base_x, 48));
        assert!(PrivateKey::new(&P384, &order[1..]).is_none());
    }
}
