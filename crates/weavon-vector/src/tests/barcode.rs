use crate::barcode::{Barcode, QrLevel, code128, ean13, qr, upc_a};
use crate::{SvgLimits, VectorError, emit_pdf, parse_svg, render};

fn matrix(symbol: &Barcode, quiet: u32) -> Vec<Vec<bool>> {
    let size = symbol.width() - 2 * quiet;
    (0..size)
        .map(|y| {
            (0..size)
                .map(|x| symbol.is_dark(x + quiet, y + quiet))
                .collect()
        })
        .collect()
}

struct Blocks {
    groups: &'static [(usize, usize)],
    ecc: usize,
    alignment: &'static [usize],
}

fn blocks(version: usize, level: QrLevel) -> Blocks {
    let (groups, ecc, alignment): (&[_], _, &[_]) = match (version, level) {
        (1, QrLevel::M) => (&[(1, 16)], 10, &[]),
        (2, QrLevel::L) => (&[(1, 34)], 10, &[6, 18]),
        (5, QrLevel::Q) => (&[(2, 15), (2, 16)], 18, &[6, 30]),
        (7, QrLevel::H) => (&[(4, 13), (1, 14)], 26, &[6, 22, 38]),
        (10, QrLevel::M) => (&[(4, 43), (1, 44)], 26, &[6, 28, 50]),
        other => panic!("no blocks for {other:?}"),
    };
    Blocks {
        groups,
        ecc,
        alignment,
    }
}

fn is_codeword_module(x: usize, y: usize, size: usize, alignment: &[usize]) -> bool {
    let is_finder = (x < 9 && (y < 9 || y + 8 >= size)) || (x + 8 >= size && y < 9);
    let is_version = size >= 45 && ((x < 6 && y + 11 >= size) || (y < 6 && x + 11 >= size));
    let last = alignment.last().copied().unwrap_or(0);
    let is_alignment = alignment.iter().any(|cy| {
        alignment.iter().any(|cx| {
            let on_finder = [(6, 6), (6, last), (last, 6)].contains(&(*cx, *cy));
            !on_finder && x.abs_diff(*cx) <= 2 && y.abs_diff(*cy) <= 2
        })
    });
    !(is_finder || is_version || is_alignment || x == 6 || y == 6)
}

fn is_masked(mask: u32, x: usize, y: usize) -> bool {
    let (i, j) = (y, x);
    match mask {
        0b000 => (i + j) % 2 == 0,
        0b001 => i % 2 == 0,
        0b010 => j % 3 == 0,
        0b011 => (i + j) % 3 == 0,
        0b100 => (i / 2 + j / 3) % 2 == 0,
        0b101 => (i * j) % 2 + (i * j) % 3 == 0,
        0b110 => ((i * j) % 2 + (i * j) % 3) % 2 == 0,
        _ => ((i + j) % 2 + (i * j) % 3) % 2 == 0,
    }
}

fn decode_qr(symbol: &Barcode) -> (usize, QrLevel, Vec<u8>) {
    let m = matrix(symbol, 4);
    let size = m.len();
    let version = (size - 17) / 4;
    let row = |from: usize, len: usize| (from..from + len).map(|x| m[8][x]);
    let copy: Vec<bool> = row(0, 6)
        .chain(row(7, 2))
        .chain([m[7][8]])
        .chain((0..6).rev().map(|y| m[y][8]))
        .collect();
    let other: Vec<bool> = (0..7)
        .map(|i| m[size - 1 - i][8])
        .chain(row(size - 8, 8))
        .collect();
    assert_eq!(copy, other, "both copies of the format are equal");
    let format = copy
        .iter()
        .fold(0_u32, |bits, dark| bits << 1 | u32::from(*dark))
        ^ 0b101_0100_0001_0010;
    let level = [QrLevel::M, QrLevel::L, QrLevel::H, QrLevel::Q][(format >> 13) as usize];
    let mask = format >> 10 & 7;
    assert!(m[size - 8][8], "the dark module");

    let Blocks {
        groups,
        ecc,
        alignment,
    } = blocks(version, level);
    let mut bits = Vec::new();
    let mut up = true;
    for right in (1..size)
        .rev()
        .filter(|x| if *x > 6 { x % 2 == 0 } else { x % 2 == 1 })
    {
        for step in 0..size {
            let y = if up { size - 1 - step } else { step };
            for x in [right, right - 1] {
                if is_codeword_module(x, y, size, alignment) {
                    bits.push(m[y][x] ^ is_masked(mask, x, y));
                }
            }
        }
        up = !up;
    }
    let mut codewords = bits
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| b.iter().fold(0_u8, |v, bit| v << 1 | u8::from(*bit)));
    let sizes: Vec<usize> = groups
        .iter()
        .flat_map(|(count, data)| vec![*data; *count])
        .collect();
    let mut blocks = vec![Vec::new(); sizes.len()];
    for index in 0..sizes.iter().max().copied().unwrap() {
        for (block, size) in blocks.iter_mut().zip(&sizes) {
            if index < *size {
                block.push(codewords.next().unwrap());
            }
        }
    }
    let data: Vec<u8> = blocks.concat();
    for _ in 0..ecc {
        for block in &mut blocks {
            block.push(codewords.next().unwrap());
        }
    }
    assert_eq!(codewords.next(), None);

    // A block is a polynomial with the roots 2^0, 2^1 and so on.
    let mut powers = vec![1_u32];
    for index in 1..255 {
        let next: u32 = powers[index - 1] << 1;
        powers.push(if next > 255 { next ^ 0x11D } else { next });
    }
    for block in &blocks {
        for root in 0..ecc {
            let sum = block
                .iter()
                .rev()
                .enumerate()
                .filter(|(_, value)| **value > 0);
            let sum = sum.fold(0, |sum, (power, value)| {
                let log = powers.iter().position(|p| *p == u32::from(*value)).unwrap();
                sum ^ powers[(log + root * power) % 255]
            });
            assert_eq!(sum, 0, "the block has no error");
        }
    }
    (version, level, data)
}

fn read_segment(version: usize, data: &[u8]) -> Vec<u8> {
    let mut bits = data
        .iter()
        .flat_map(|byte| (0..8).rev().map(move |bit| byte >> bit & 1));
    let mut take = |count: usize| {
        bits.by_ref()
            .take(count)
            .fold(0_usize, |v, bit| v << 1 | usize::from(bit))
    };
    let wide = usize::from(version >= 10);
    match take(4) {
        1 => {
            let count = take(10 + 2 * wide);
            let mut text = String::new();
            while text.len() + 3 <= count {
                text += &format!("{:03}", take(10));
            }
            match count - text.len() {
                1 => text += &take(4).to_string(),
                2 => text += &format!("{:02}", take(7)),
                _ => {}
            }
            text.into_bytes()
        }
        2 => {
            let symbols = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";
            let count = take(9 + 2 * wide);
            let mut text = Vec::new();
            while text.len() + 2 <= count {
                let pair = take(11);
                text.extend([symbols[pair / 45], symbols[pair % 45]]);
            }
            if text.len() < count {
                text.push(symbols[take(6)]);
            }
            text
        }
        4 => {
            let count = take(8 + 8 * wide);
            (0..count).map(|_| take(8) as u8).collect()
        }
        mode => panic!("mode {mode}"),
    }
}

#[test]
fn a_qr_symbol_reads_back_as_its_data() {
    let long = "The quick brown fox jumps over the lazy dog. ".repeat(5);
    for (text, level, version) in [
        ("01234567", QrLevel::M, 1),
        ("0123456789012345678901234567890", QrLevel::M, 1),
        ("HELLO WORLD 12:30", QrLevel::M, 1),
        ("https://weavon.org/docs", QrLevel::L, 2),
        ("Grüße, 世", QrLevel::M, 1),
        (
            "https://weavon.org/docs/really-long-page?query=1#part-2",
            QrLevel::Q,
            5,
        ),
        (&long[..60], QrLevel::H, 7),
        (&long[..200], QrLevel::M, 10),
    ] {
        let symbol = qr(text.as_bytes(), level).unwrap();
        let (found_version, found_level, data) = decode_qr(&symbol);
        assert_eq!((found_version, found_level), (version, level), "{text}");
        assert_eq!(read_segment(version, &data), text.as_bytes(), "{text}");
    }
}

#[test]
fn a_qr_symbol_has_a_quiet_zone_and_three_finder_patterns() {
    let symbol = qr(b"WEAVON", QrLevel::H).unwrap();
    let size = symbol.width();
    assert_eq!((size, symbol.height()), (29, 29));
    for i in 0..size {
        for quiet in [0, 3, size - 4, size - 1] {
            assert!(!symbol.is_dark(i, quiet) && !symbol.is_dark(quiet, i));
        }
    }
    for (left, top) in [(4, 4), (size - 11, 4), (4, size - 11)] {
        let line = |y: u32| {
            (0..7)
                .map(|x| symbol.is_dark(left + x, top + y))
                .collect::<Vec<_>>()
        };
        assert_eq!(line(0), [true; 7]);
        assert_eq!(line(3), [true, false, true, true, true, false, true]);
        assert_eq!(line(5), [true, false, false, false, false, false, true]);
    }
}

#[test]
fn the_largest_qr_symbol_holds_the_capacity_that_the_standard_states() {
    let capacities = [
        (QrLevel::L, 7089, 4296, 2953),
        (QrLevel::M, 5596, 3391, 2331),
        (QrLevel::Q, 3993, 2420, 1663),
        (QrLevel::H, 3057, 1852, 1273),
    ];
    for (level, digits, letters, bytes) in capacities {
        for (character, count) in [(b"7", digits), (b"W", letters), (b"w", bytes)] {
            assert_eq!(qr(&character.repeat(count), level).unwrap().width(), 185);
            assert_eq!(
                qr(&character.repeat(count + 1), level),
                Err(VectorError::LimitExceeded("qr_capacity"))
            );
        }
    }
}

fn modules(symbol: &Barcode, left: u32, right: u32) -> String {
    let row = left..symbol.width() - right;
    row.map(|x| if symbol.is_dark(x, 0) { '1' } else { '0' })
        .collect()
}

/// The set A codes of the digits. Set C has the opposite colors, and set B is
/// set C in reverse order.
const EAN_A: [&str; 10] = [
    "0001101", "0011001", "0010011", "0111101", "0100011", "0110001", "0101111", "0111011",
    "0110111", "0001011",
];

fn decode_ean13(symbol: &Barcode) -> String {
    let bars = modules(symbol, 11, 7);
    assert_eq!(bars.len(), 95);
    assert_eq!(
        (&bars[..3], &bars[45..50], &bars[92..]),
        ("101", "01010", "101")
    );
    let flip = |code: &str| code.replace('0', "x").replace('1', "0").replace('x', "1");
    let (mut digits, mut sets) = (String::new(), String::new());
    for index in 0..12 {
        let start = if index < 6 { 3 } else { 8 };
        let code = &bars[start + 7 * index..][..7];
        let reverse: String = code.chars().rev().collect();
        let (set, digit) = EAN_A
            .iter()
            .enumerate()
            .find_map(|(digit, a)| {
                if code == *a {
                    Some(('A', digit))
                } else if code == flip(a) {
                    Some(('C', digit))
                } else {
                    (reverse == flip(a)).then_some(('B', digit))
                }
            })
            .unwrap();
        digits += &digit.to_string();
        sets.push(set);
    }
    let first = [
        "AAAAAA", "AABABB", "AABBAB", "AABBBA", "ABAABB", "ABBAAB", "ABBBAA", "ABABAB", "ABABBA",
        "ABBABA",
    ]
    .iter()
    .position(|parity| *parity == &sets[..6])
    .unwrap();
    assert_eq!(&sets[6..], "CCCCCC");
    format!("{first}{digits}")
}

#[test]
fn an_ean_13_symbol_reads_back_with_its_check_digit() {
    for (input, number) in [
        ("5901234123457", "5901234123457"),
        ("978020137962", "9780201379624"),
        ("012345678901", "0123456789012"),
        ("111111111111", "1111111111116"),
        ("222222222222", "2222222222222"),
        ("333333333333", "3333333333338"),
        ("444444444444", "4444444444444"),
        ("666666666666", "6666666666666"),
        ("777777777777", "7777777777772"),
        ("888888888888", "8888888888888"),
    ] {
        let symbol = ean13(input).unwrap();
        assert_eq!(decode_ean13(&symbol), number);
        let last = symbol.height() - 1;
        let guards = (0..symbol.width())
            .filter(|x| symbol.is_dark(*x, last))
            .count();
        assert_eq!(guards, 6);
    }
    let upc = upc_a("036000291452").unwrap();
    assert_eq!(decode_ean13(&upc), "0036000291452");
    assert_eq!(upc_a("03600029145"), Ok(upc));
    for wrong in [
        "5901234123450",
        "59012341234",
        "59012341234ab",
        "",
        "٥٩٠١٢٣٤١٢٣٤٥",
    ] {
        assert!(
            matches!(ean13(wrong), Err(VectorError::InvalidParameter(_))),
            "{wrong}"
        );
    }
}

fn code128_values(symbol: &Barcode) -> Vec<u32> {
    let bars = modules(symbol, 10, 10);
    let (characters, stop) = bars.split_at(bars.len() - 13);
    assert_eq!(stop, "1100011101011");
    let widths = crate::barcode::CODE128_WIDTHS.map(|widths| {
        let widths = widths.to_string();
        let runs = widths.bytes().zip(["1", "0"].iter().cycle());
        runs.map(|(width, bar)| bar.repeat(usize::from(width - b'0')))
            .collect::<String>()
    });
    let mut values: Vec<u32> = (0..characters.len() / 11)
        .map(|index| {
            let code = &characters[11 * index..][..11];
            widths.iter().position(|known| known == code).unwrap() as u32
        })
        .collect();
    let check = values.pop().unwrap();
    let sum = values
        .iter()
        .zip(0_u32..)
        .map(|(value, place)| value * place.max(1))
        .sum::<u32>();
    assert_eq!(check, sum % 103);
    values
}

fn decode_code128(symbol: &Barcode) -> String {
    let values = code128_values(symbol);
    let mut set = values[0] - 103;
    let mut text = String::new();
    let mut shift = false;
    for value in &values[1..] {
        let current = if shift { 1 - set } else { set };
        shift = false;
        match (current, value) {
            (2, 0..=99) => text += &format!("{value:02}"),
            (0 | 1, 98) => shift = true,
            (0 | 1, 99) => set = 2,
            (1 | 2, 101) => set = 0,
            (0 | 2, 100) => set = 1,
            (0, 64..=95) => text.push(char::from(*value as u8 - 64)),
            (0 | 1, 0..=95) => text.push(char::from(*value as u8 + 32)),
            other => panic!("{other:?}"),
        }
    }
    text
}

#[test]
fn a_code_128_symbol_reads_back_as_its_text() {
    for text in [
        "Weavon",
        "0",
        "12",
        "123",
        "1234567890",
        "AB123456cd",
        "a1b22c333d4444",
        "A\tB",
        "abc\tdef",
        "\u{1}a\u{2}b",
        "~`{|}",
        " ",
    ] {
        assert_eq!(decode_code128(&code128(text).unwrap()), text);
    }
}

#[test]
fn a_code_128_symbol_uses_the_shortest_sets() {
    assert_eq!(
        code128_values(&code128("1234567890").unwrap()),
        [105, 12, 34, 56, 78, 90]
    );
    assert_eq!(
        code128_values(&code128("a123456").unwrap()),
        [104, 65, 99, 12, 34, 56]
    );
    assert_eq!(
        code128_values(&code128("ab\tcd").unwrap()),
        [104, 65, 66, 98, 73, 67, 68]
    );
    assert_eq!(code128("é"), code128(""));
    assert!(matches!(code128(""), Err(VectorError::InvalidParameter(_))));
    assert_eq!(
        code128(&"a".repeat(1025)),
        Err(VectorError::LimitExceeded("code128_length"))
    );
}

#[test]
fn the_scene_the_svg_and_the_pdf_show_the_same_modules() {
    let symbol = qr(b"https://weavon.org", QrLevel::M).unwrap();
    let limits = SvgLimits::default();
    let scene = symbol.scene(3.0);
    let image = render(&scene, 1.0, &limits, None).unwrap();
    let (parsed, notices) = parse_svg(symbol.svg(3.0).as_bytes(), &limits).unwrap();
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(render(&parsed, 1.0, &limits, None).unwrap(), image);
    assert_eq!(image.width, 3 * symbol.width());
    for y in 0..image.height {
        for x in 0..image.width {
            let level = if symbol.is_dark(x / 3, y / 3) { 0 } else { 255 };
            assert_eq!(image.pixel(x, y), Some([level, level, level, 255]));
        }
    }
    let mut ops = String::new();
    emit_pdf(&scene, &mut ops, None).unwrap();
    assert!(ops.contains("0 0 0 rg\n") && ops.contains(" m\n"), "{ops}");
}
