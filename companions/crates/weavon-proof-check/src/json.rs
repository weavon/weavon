//! Closed JSON objects in, canonical JSON out.
//!
//! Canonical bytes are compact UTF-8 with keys in byte order. Integers have no
//! fraction or exponent.

use crate::{Buf, D, Error, R, arithmetic::Fraction};
use weavon_base::{
    Fuel,
    hash::Sha256,
    json::{JsonKind, JsonRef, JsonValue},
};

const NUMBER_CHARS: usize = 4300;

pub(crate) fn parse(bytes: &[u8], f: &mut Fuel) -> R<JsonValue> {
    Ok(JsonValue::parse_bytes(bytes, f)?)
}

/// An object whose complete key set was checked.
#[derive(Clone, Copy)]
pub(crate) struct Fields<'a>(JsonRef<'a>);

pub(crate) fn closed<'a>(
    node: JsonRef<'a>,
    required: &[&str],
    optional: &[&str],
    f: &mut Fuel,
) -> R<Fields<'a>> {
    let JsonKind::Object(len) = node.kind() else {
        return Err(Error::Type);
    };
    f.step(required.len() + optional.len())?;
    let known = optional
        .iter()
        .filter(|key| node.get(key).is_some())
        .count();
    if required.iter().any(|key| node.get(key).is_none()) || required.len() + known != len {
        return Err(Error::Syntax);
    }
    Ok(Fields(node))
}

/// An object whose keys the caller compares after replay.
pub(crate) fn open(node: JsonRef<'_>) -> R<Fields<'_>> {
    match node.kind() {
        JsonKind::Object(_) => Ok(Fields(node)),
        _ => Err(Error::Type),
    }
}

impl<'a> Fields<'a> {
    pub(crate) fn at(self, key: &str) -> R<JsonRef<'a>> {
        self.0.get(key).ok_or(Error::Syntax)
    }
    pub(crate) fn find(self, key: &str) -> Option<JsonRef<'a>> {
        self.0.get(key)
    }
    pub(crate) fn text(self, key: &str) -> R<&'a str> {
        text(self.at(key)?)
    }
    pub(crate) fn digest(self, key: &str) -> R<D> {
        digest(self.at(key)?)
    }
    pub(crate) fn flag(self, key: &str) -> R<bool> {
        flag(self.at(key)?)
    }
    pub(crate) fn count(self, key: &str, f: &mut Fuel) -> R<u64> {
        count(self.at(key)?, f)
    }
    pub(crate) fn items(self, key: &str) -> R<Items<'a>> {
        items(self.at(key)?)
    }
    /// Require one constant string.
    pub(crate) fn tag(self, key: &str, value: &str) -> R<()> {
        if self.text(key)? == value {
            Ok(())
        } else {
            Err(Error::Syntax)
        }
    }
}

pub(crate) fn text(node: JsonRef<'_>) -> R<&str> {
    match node.kind() {
        JsonKind::String(s) => Ok(s),
        _ => Err(Error::Type),
    }
}
pub(crate) fn flag(node: JsonRef<'_>) -> R<bool> {
    match node.kind() {
        JsonKind::Bool(b) => Ok(b),
        _ => Err(Error::Type),
    }
}
pub(crate) fn digest(node: JsonRef<'_>) -> R<D> {
    D::from_hex(text(node)?).map_err(|_| Error::Syntax)
}
pub(crate) fn is_null(node: JsonRef<'_>) -> bool {
    node.kind() == JsonKind::Null
}
pub(crate) fn count(node: JsonRef<'_>, f: &mut Fuel) -> R<u64> {
    integer(node, f)?.try_into().map_err(|_| Error::Range)
}

#[derive(Clone)]
pub(crate) struct Items<'a> {
    node: JsonRef<'a>,
    next: usize,
    len: usize,
}

pub(crate) fn items(node: JsonRef<'_>) -> R<Items<'_>> {
    match node.kind() {
        JsonKind::Array(len) => Ok(Items { node, next: 0, len }),
        _ => Err(Error::Type),
    }
}

impl<'a> Iterator for Items<'a> {
    type Item = JsonRef<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        let item = self.node.element(self.next)?;
        self.next += 1;
        Some(item)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.len - self.next, Some(self.len - self.next))
    }
}
impl ExactSizeIterator for Items<'_> {}

/// A decimal number as significant digits and a power of ten.
struct Decimal<'a> {
    negative: bool,
    whole: &'a [u8],
    part: &'a [u8],
    /// Digits from `whole` followed by `part`, without outer zeros.
    start: usize,
    end: usize,
    /// The power of ten of the last kept digit.
    scale: i64,
}

impl<'a> Decimal<'a> {
    fn new(token: &'a str, f: &mut Fuel) -> R<Self> {
        if token.len() > NUMBER_CHARS {
            return Err(Error::Range);
        }
        f.step(token.len())?;
        let (token, exponent) = match token.split_once(['e', 'E']) {
            Some((token, e)) => (token, e.parse::<i64>().map_err(|_| Error::Range)?),
            None => (token, 0),
        };
        let (negative, token) = match token.strip_prefix('-') {
            Some(token) => (true, token),
            None => (false, token),
        };
        let (whole, part) = token.split_once('.').unwrap_or((token, ""));
        let (whole, part) = (whole.as_bytes(), part.as_bytes());
        let len = whole.len() + part.len();
        let digits = || whole.iter().chain(part);
        let start = digits().position(|&b| b != b'0').unwrap_or(len);
        let zeros = part.iter().rev().chain(whole.iter().rev());
        let end = len - zeros.take_while(|&&b| b == b'0').count().min(len - start);
        let scale = if start == end {
            0
        } else {
            exponent
                .checked_add(whole.len() as i64 - end as i64)
                .filter(|scale| scale.unsigned_abs() <= NUMBER_CHARS as u64)
                .ok_or(Error::Range)?
        };
        Ok(Self {
            negative,
            whole,
            part,
            start,
            end,
            scale,
        })
    }
    fn digits(&self) -> impl Iterator<Item = u8> {
        let all = self.whole.iter().chain(self.part).copied();
        all.skip(self.start).take(self.end - self.start)
    }
    fn len(&self) -> usize {
        self.end - self.start
    }
}

/// Read an exact integer. `5.0` is an integer and `5.1` is not.
pub(crate) fn integer(node: JsonRef<'_>, f: &mut Fuel) -> R<i128> {
    scaled(node, 0, f)
}

/// Read a number with at most `places` decimals, in units of the last one.
pub(crate) fn scaled(node: JsonRef<'_>, places: i64, f: &mut Fuel) -> R<i128> {
    let JsonKind::Number(token) = node.kind() else {
        return Err(Error::Type);
    };
    let mut number = Decimal::new(token, f)?;
    number.scale += places;
    if number.scale < 0 {
        return Err(Error::Type);
    }
    if number.len() as i64 + number.scale > 39 {
        return Err(Error::Range);
    }
    let zeros = core::iter::repeat_n(b'0', number.scale as usize);
    let size = magnitude(number.digits().chain(zeros)).ok_or(Error::Range)?;
    with_sign(number.negative, size).ok_or(Error::Range)
}

/// Whether a plain decimal equals `amount` times a power of ten.
///
/// The decimal keeps its shown precision. A leading zero, a sign without a
/// value and an exponent are not plain.
pub(crate) fn shows(raw: &str, amount: &str, power: i64, f: &mut Fuel) -> R<bool> {
    let size = raw.strip_prefix('-').unwrap_or(raw);
    let (whole, part) = size.split_once('.').unwrap_or((size, "0"));
    let digits =
        |s: &str, max: usize| (1..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole, 39) || !digits(part, 30) || whole.len() > 1 && whole.starts_with('0') {
        return Err(Error::Syntax);
    }
    let (raw, amount) = (Decimal::new(raw, f)?, Decimal::new(amount, f)?);
    if raw.len() == 0 {
        return Ok(amount.len() == 0 && !raw.negative);
    }
    Ok(raw.negative == amount.negative
        && raw.scale == amount.scale + power
        && raw.digits().eq(amount.digits()))
}

fn magnitude(digits: impl Iterator<Item = u8>) -> Option<u128> {
    digits.into_iter().try_fold(0u128, |n, b| {
        n.checked_mul(10)?.checked_add(u128::from(b - b'0'))
    })
}
fn with_sign(negative: bool, size: u128) -> Option<i128> {
    if negative {
        0i128.checked_sub_unsigned(size)
    } else {
        size.try_into().ok()
    }
}

/// Read a canonical decimal string in the `i128` range.
pub(crate) fn decimal(s: &str, f: &mut Fuel) -> R<i128> {
    f.step(s.len().min(41))?;
    let digits = s.strip_prefix('-').unwrap_or(s).as_bytes();
    let canonical = match digits {
        [b'0'] => s.len() == 1,
        [b'1'..=b'9', rest @ ..] => rest.len() < 39 && rest.iter().all(u8::is_ascii_digit),
        _ => false,
    };
    if !canonical {
        return Err(Error::Syntax);
    }
    let size = magnitude(digits.iter().copied()).ok_or(Error::Range)?;
    with_sign(digits.len() != s.len(), size).ok_or(Error::Range)
}

/// Read `{"num", "den"}`. The arithmetic layer checks that it is reduced.
pub(crate) fn fraction(node: JsonRef<'_>, f: &mut Fuel) -> R<Fraction> {
    let o = closed(node, &["num", "den"], &[], f)?;
    let (num, den) = (decimal(o.text("num")?, f)?, decimal(o.text("den")?, f)?);
    if den < 1 {
        return Err(Error::ZeroDenominator);
    }
    Ok(Fraction { num, den })
}

pub(crate) struct Writer<'f> {
    out: Buf,
    pub(crate) fuel: &'f mut Fuel,
}

/// A value with one canonical JSON form. Objects emit their keys in byte order.
pub(crate) trait Emit {
    fn emit(&self, w: &mut Writer<'_>) -> R<()>;
}

pub(crate) fn canonical<T: Emit + ?Sized>(x: &T, f: &mut Fuel) -> R<Buf> {
    let mut w = Writer {
        out: Buf::new(),
        fuel: f,
    };
    x.emit(&mut w)?;
    Ok(w.out)
}
pub(crate) fn sha256(bytes: &[u8], f: &mut Fuel) -> R<D> {
    f.step(bytes.len())?;
    Ok(Sha256::digest(bytes))
}
/// Hash the canonical form.
pub(crate) fn hash<T: Emit + ?Sized>(x: &T, f: &mut Fuel) -> R<D> {
    let bytes = canonical(x, f)?;
    sha256(&bytes, f)
}

impl Writer<'_> {
    fn raw(&mut self, bytes: &[u8]) -> R<()> {
        self.fuel.step(bytes.len())?;
        Ok(self.out.extend_from_slice(bytes, self.fuel)?)
    }
    fn separate(&mut self) -> R<()> {
        match self.out.last() {
            None | Some(b'[' | b'{' | b':') => Ok(()),
            Some(_) => self.raw(b","),
        }
    }
    fn quote(&mut self, s: &str) -> R<()> {
        self.raw(b"\"")?;
        let mut rest = s.as_bytes();
        while let Some(at) = rest
            .iter()
            .position(|&b| b < 0x20 || b == b'"' || b == b'\\')
        {
            self.raw(&rest[..at])?;
            let hex = |n: u8| b"0123456789abcdef"[usize::from(n)];
            match rest[at] {
                b'\n' => self.raw(b"\\n")?,
                b'\r' => self.raw(b"\\r")?,
                b'\t' => self.raw(b"\\t")?,
                0x08 => self.raw(b"\\b")?,
                0x0c => self.raw(b"\\f")?,
                b @ (b'"' | b'\\') => self.raw(&[b'\\', b])?,
                b => self.raw(&[b'\\', b'u', b'0', b'0', hex(b >> 4), hex(b & 15)])?,
            }
            rest = &rest[at + 1..];
        }
        self.raw(rest)?;
        self.raw(b"\"")
    }
    fn number(&mut self, n: i128) -> R<()> {
        let mut digits = [b'-'; 40];
        let mut at = digits.len();
        let mut rest = n.unsigned_abs();
        loop {
            at -= 1;
            digits[at] = b'0' + (rest % 10) as u8;
            rest /= 10;
            if rest == 0 {
                break;
            }
        }
        if n < 0 {
            at -= 1;
        }
        self.raw(&digits[at..])
    }
    /// Write an array with one fallible call for its elements.
    pub(crate) fn array(&mut self, each: impl FnOnce(&mut Self) -> R<()>) -> R<()> {
        self.separate()?;
        self.raw(b"[")?;
        each(self)?;
        self.raw(b"]")
    }
    pub(crate) fn object(&mut self, each: impl FnOnce(&mut Self) -> R<()>) -> R<()> {
        self.separate()?;
        self.raw(b"{")?;
        each(self)?;
        self.raw(b"}")
    }
    pub(crate) fn key(&mut self, key: &str) -> R<()> {
        self.separate()?;
        self.quote(key)?;
        self.raw(b":")
    }
    pub(crate) fn field<T: Emit + ?Sized>(&mut self, key: &str, x: &T) -> R<()> {
        self.key(key)?;
        x.emit(self)
    }
    pub(crate) fn null(&mut self) -> R<()> {
        self.separate()?;
        self.raw(b"null")
    }
    /// Write one element of an array.
    pub(crate) fn item<T: Emit + ?Sized>(&mut self, x: &T) -> R<()> {
        x.emit(self)
    }
    pub(crate) fn optional<T: Emit>(&mut self, key: &str, x: &Option<T>) -> R<()> {
        match x {
            Some(x) => self.field(key, x),
            None => Ok(()),
        }
    }
}

/// An integer that the wire carries as a decimal string.
pub(crate) struct Decimals(pub(crate) i128);
/// A fraction as `p`, or as `p/q` when it is not an integer.
pub(crate) struct Quotient(pub(crate) Fraction);
/// A number from 0 to 1 in ten-millionths, without trailing zeros.
pub(crate) struct Share(pub(crate) u64);
/// A parsed object without one of its fields.
pub(crate) struct Without<'a>(pub(crate) JsonRef<'a>, pub(crate) Option<&'a str>);

/// An array whose elements have different types.
pub(crate) struct Each<F>(F);

pub(crate) fn each<F: Fn(&mut Writer<'_>) -> R<()>>(write: F) -> Each<F> {
    Each(write)
}

impl<F: Fn(&mut Writer<'_>) -> R<()>> Emit for Each<F> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.array(|w| (self.0)(w))
    }
}
impl<T: Emit + ?Sized> Emit for &T {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        (*self).emit(w)
    }
}
impl Emit for str {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.separate()?;
        w.quote(self)
    }
}
impl Emit for bool {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.separate()?;
        w.raw(if *self { b"true" } else { b"false" })
    }
}
impl Emit for i128 {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.separate()?;
        w.number(*self)
    }
}
impl Emit for u64 {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        i128::from(*self).emit(w)
    }
}
impl Emit for Decimals {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.separate()?;
        w.raw(b"\"")?;
        w.number(self.0)?;
        w.raw(b"\"")
    }
}
impl Emit for Share {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.separate()?;
        let (whole, mut rest) = (self.0 / 10_000_000, self.0 % 10_000_000);
        w.number(whole.into())?;
        if rest > 0 {
            w.raw(b".")?;
        }
        let mut place = 1_000_000;
        while rest > 0 {
            w.number((rest / place).into())?;
            rest %= place;
            place /= 10;
        }
        Ok(())
    }
}
impl Emit for Quotient {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.separate()?;
        w.raw(b"\"")?;
        w.number(self.0.num)?;
        if self.0.den != 1 {
            w.raw(b"/")?;
            w.number(self.0.den)?;
        }
        w.raw(b"\"")
    }
}
impl Emit for D {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        let mut hex = [0; 64];
        for (pair, byte) in hex.as_chunks_mut().0.iter_mut().zip(self.as_bytes()) {
            let digit = |n: u8| b"0123456789abcdef"[usize::from(n)];
            *pair = [digit(byte >> 4), digit(byte & 15)];
        }
        w.separate()?;
        w.raw(b"\"")?;
        w.raw(&hex)?;
        w.raw(b"\"")
    }
}
impl Emit for Fraction {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            w.field("den", &Decimals(self.den))?;
            w.field("num", &Decimals(self.num))
        })
    }
}
impl<T: Emit> Emit for [T] {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.array(|w| self.iter().try_for_each(|x| x.emit(w)))
    }
}
impl<A: Emit, B: Emit> Emit for (A, B) {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.array(|w| {
            self.0.emit(w)?;
            self.1.emit(w)
        })
    }
}
impl<A: Emit, B: Emit, C: Emit> Emit for (A, B, C) {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.array(|w| {
            self.0.emit(w)?;
            self.1.emit(w)?;
            self.2.emit(w)
        })
    }
}
impl Emit for JsonRef<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.fuel.enter()?;
        let written = match self.kind() {
            JsonKind::Null => w.null(),
            JsonKind::Bool(b) => b.emit(w),
            JsonKind::String(s) => s.emit(w),
            JsonKind::Number(token) => w.separate().and_then(|()| plain_number(token, w)),
            JsonKind::Array(_) => {
                items(*self).and_then(|mut all| w.array(|w| all.try_for_each(|x| x.emit(w))))
            }
            JsonKind::Object(_) => Without(*self, None).emit(w),
        };
        // A failed write must not leave the caller one level deeper.
        let left = w.fuel.leave();
        written?;
        Ok(left?)
    }
}
impl Emit for Without<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            let mut fields = (0..).map_while(|i| self.0.field(i));
            fields.try_for_each(|(key, x)| {
                if Some(key) == self.1 {
                    return Ok(());
                }
                w.field(key, &x)
            })
        })
    }
}

fn plain_number(token: &str, w: &mut Writer<'_>) -> R<()> {
    let number = Decimal::new(token, w.fuel)?;
    if number.len() == 0 {
        return w.raw(b"0");
    }
    if number.negative {
        w.raw(b"-")?;
    }
    let point = number.len() as i64 + number.scale;
    if point <= 0 {
        w.raw(b"0.")?;
        (point..0).try_for_each(|_| w.raw(b"0"))?;
    }
    for (i, digit) in number.digits().enumerate() {
        if i > 0 && i as i64 == point {
            w.raw(b".")?;
        }
        w.raw(&[digit])?;
    }
    (0..number.scale).try_for_each(|_| w.raw(b"0"))
}
