use super::Barcode;
use crate::VectorError;

const MAX_CODE128_BYTES: usize = 1024;

#[rustfmt::skip]
pub(crate) const CODE128_WIDTHS: [u32; 106] = [
    212222, 222122, 222221, 121223, 121322, 131222, 122213, 122312, 132212, 221213,
    221312, 231212, 112232, 122132, 122231, 113222, 123122, 123221, 223211, 221132,
    221231, 213212, 223112, 312131, 311222, 321122, 321221, 312212, 322112, 322211,
    212123, 212321, 232121, 111323, 131123, 131321, 112313, 132113, 132311, 211313,
    231113, 231311, 112133, 112331, 132131, 113123, 113321, 133121, 313121, 211331,
    231131, 213113, 213311, 213131, 311123, 311321, 331121, 312113, 312311, 332111,
    314111, 221411, 431111, 111224, 111422, 121124, 121421, 141122, 141221, 112214,
    112412, 122114, 122411, 142112, 142211, 241211, 221114, 413111, 241112, 134111,
    111242, 121142, 121241, 114212, 124112, 124211, 411212, 421112, 421211, 212141,
    214121, 412121, 111143, 111341, 131141, 114113, 114311, 411113, 411311, 113141,
    114131, 311141, 411131, 211412, 211214, 211232,
];
const CODE128_STOP: [u32; 2] = [233_111, 2];

const CODE128_HEIGHT: u32 = 50;
const CODE128_QUIET: u32 = 10;

const EAN_DIGIT_HEIGHT: u32 = 69;
const EAN_GUARD_HEIGHT: u32 = 74;
const EAN_QUIET: [u32; 2] = [11, 7];

/// The widths of the space, bar, space and bar of each digit in set A. Set B
/// has them in reverse order, and set C has the colors exchanged.
const EAN_WIDTHS: [u32; 10] = [3211, 2221, 2122, 1411, 1132, 1231, 1114, 1312, 1213, 3112];

/// For each first digit, the left digits that use set B. The highest of the
/// six bits is for the leftmost digit.
const EAN_PARITY: [u8; 10] = [
    0b00_0000, 0b00_1011, 0b00_1101, 0b00_1110, 0b01_0011, 0b01_1001, 0b01_1100, 0b01_0101,
    0b01_0110, 0b01_1010,
];

struct Bars {
    x: u32,
    dark: Vec<[u32; 4]>,
}

impl Bars {
    fn push(&mut self, widths: u32, mut is_dark: bool, height: u32) {
        for place in (0..=widths.ilog10()).rev() {
            let width = widths / 10_u32.pow(place) % 10;
            if is_dark {
                self.dark.push([self.x, 0, width, height]);
            }
            self.x += width;
            is_dark = !is_dark;
        }
    }

    fn finish(self, height: u32, quiet: u32) -> Barcode {
        Barcode {
            width: self.x + quiet,
            height,
            dark: self.dark,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Set {
    A,
    B,
    C,
}

impl Set {
    const ALL: [Self; 3] = [Self::A, Self::B, Self::C];

    const fn start(self) -> u32 {
        103 + self as u32
    }

    const fn select(self) -> u32 {
        101 - self as u32
    }

    fn value(self, text: &[u8]) -> Option<(u32, usize)> {
        let first = u32::from(*text.first()?);
        match (self, text) {
            (Self::A, _) if first < 96 => Some(((first + 64) % 96, 1)),
            (Self::B, _) if (32..128).contains(&first) => Some((first - 32, 1)),
            (Self::C, [tens @ b'0'..=b'9', ones @ b'0'..=b'9', ..]) => {
                Some((u32::from(tens - b'0') * 10 + u32::from(ones - b'0'), 2))
            }
            _ => None,
        }
    }
}

/// Changes to the other one of the sets A and B for one character.
const SHIFT: u32 = 98;

#[derive(Clone, Copy)]
struct Route {
    cost: usize,
    set: Set,
    is_shift: bool,
}

fn code128_values(text: &[u8]) -> Option<Vec<u32>> {
    let end = Set::ALL.map(|set| Route {
        cost: 0,
        set,
        is_shift: false,
    });
    let mut routes = vec![end; text.len() + 1];
    let cost_at = |routes: &[[Route; 3]], index: usize, set: Set| {
        Some(routes.get(index)?.get(set as usize)?.cost)
    };
    for index in (0..text.len()).rev() {
        let rest = text.get(index..)?;
        let mut next = end;
        for (from, slot) in Set::ALL.into_iter().zip(&mut next) {
            let mut candidates = Vec::with_capacity(5);
            for set in Set::ALL {
                let Some((_, len)) = set.value(rest) else {
                    continue;
                };
                candidates.push(Route {
                    cost: 1 + usize::from(set != from) + cost_at(&routes, index + len, set)?,
                    set,
                    is_shift: false,
                });
                if set != from && set != Set::C && from != Set::C {
                    candidates.push(Route {
                        cost: 2 + cost_at(&routes, index + len, from)?,
                        set,
                        is_shift: true,
                    });
                }
            }
            // A character that is not ASCII has no route.
            *slot = candidates.into_iter().min_by_key(|route| route.cost)?;
        }
        *routes.get_mut(index)? = next;
    }

    let start = routes.first()?.iter().min_by_key(|route| route.cost)?.set;
    let (mut set, mut index) = (start, 0);
    let mut values = vec![start.start()];
    while let Some(rest) = text.get(index..).filter(|rest| !rest.is_empty()) {
        let route = routes.get(index)?.get(set as usize)?;
        let (value, len) = route.set.value(rest)?;
        if route.is_shift {
            values.push(SHIFT);
        } else if route.set != set {
            values.push(route.set.select());
            set = route.set;
        }
        values.push(value);
        index += len;
    }
    Some(values)
}

/// Encodes ASCII text as a Code 128 symbol, with the fewest symbol characters
/// of the sets A, B and C.
///
/// # Errors
///
/// [`VectorError::InvalidParameter`] for empty text and for text that is not
/// ASCII, and [`VectorError::LimitExceeded`] for text that is longer than this encoder permits.
pub fn code128(text: &str) -> Result<Barcode, VectorError> {
    if text.len() > MAX_CODE128_BYTES {
        return Err(VectorError::LimitExceeded("code128_length"));
    }
    let values = Some(text)
        .filter(|text| !text.is_empty())
        .and_then(|text| code128_values(text.as_bytes()))
        .ok_or(VectorError::InvalidParameter(
            "Code 128 text must be ASCII and not empty",
        ))?;
    let weights = std::iter::once(1).chain(1..);
    let sum: u32 = values
        .iter()
        .zip(weights)
        .map(|(v, weight)| v * weight)
        .sum();
    let mut bars = Bars {
        x: CODE128_QUIET,
        dark: Vec::new(),
    };
    for value in values.iter().chain(&[sum % 103]) {
        if let Some(widths) = CODE128_WIDTHS.get(*value as usize) {
            bars.push(*widths, true, CODE128_HEIGHT);
        }
    }
    for widths in CODE128_STOP {
        bars.push(widths, true, CODE128_HEIGHT);
    }
    Ok(bars.finish(CODE128_HEIGHT, CODE128_QUIET))
}

/// Encodes an EAN-13 number. The input is all 13 digits, or the first 12
/// digits without the check digit. The symbol has no text below its bars.
///
/// # Errors
///
/// [`VectorError::InvalidParameter`] when the input is not 12 or 13 digits, or
/// when the check digit is wrong.
pub fn ean13(digits: &str) -> Result<Barcode, VectorError> {
    let mut number: Vec<u32> = digits.chars().filter_map(|c| c.to_digit(10)).collect();
    if number.len() != digits.len() || !matches!(number.len(), 12 | 13) {
        return Err(VectorError::InvalidParameter(
            "an EAN-13 number has 12 digits and a check digit",
        ));
    }
    let weights = [1, 3].into_iter().cycle();
    let sum: u32 = number
        .iter()
        .take(12)
        .zip(weights)
        .map(|(d, w)| d * w)
        .sum();
    let check = (10 - sum % 10) % 10;
    if number.get(12).is_some_and(|digit| *digit != check) {
        return Err(VectorError::InvalidParameter(
            "the check digit of the EAN-13 or UPC-A number is wrong",
        ));
    }
    number.truncate(12);
    number.push(check);

    let [quiet, quiet_right] = EAN_QUIET;
    let mut bars = Bars {
        x: quiet,
        dark: Vec::new(),
    };
    let parity = number
        .first()
        .and_then(|digit| EAN_PARITY.get(*digit as usize));
    let parity = parity.copied().unwrap_or(0);
    bars.push(111, true, EAN_GUARD_HEIGHT);
    for (index, digit) in number.iter().skip(1).enumerate() {
        if index == 6 {
            bars.push(11_111, false, EAN_GUARD_HEIGHT);
        }
        let widths = EAN_WIDTHS.get(*digit as usize).copied().unwrap_or(0);
        if index < 6 && parity >> (5 - index) & 1 == 1 {
            let reverse = (0..4).fold(0, |sum, place| sum * 10 + widths / 10_u32.pow(place) % 10);
            bars.push(reverse, false, EAN_DIGIT_HEIGHT);
        } else {
            bars.push(widths, index >= 6, EAN_DIGIT_HEIGHT);
        }
    }
    bars.push(111, true, EAN_GUARD_HEIGHT);
    Ok(bars.finish(EAN_GUARD_HEIGHT, quiet_right))
}

/// Encodes a UPC-A number. The input is all 12 digits, or the first 11 digits
/// without the check digit. The bars are those of the EAN-13 number with a
/// zero in front.
///
/// # Errors
///
/// The cases of [`ean13`], with one digit less.
pub fn upc_a(digits: &str) -> Result<Barcode, VectorError> {
    ean13(&weavon_ast::join_text!("0", digits))
}
