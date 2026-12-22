//! A font for tests. It is Arimo Regular with a `MATH` table of round values.
//! The larger forms of a symbol are other glyphs of Arimo, so a test can name
//! them.

use weavon_data::fonts::arimo_regular;
use weavon_font::{Face, FontLimits};

/// The two script percentages, the two minimum heights, and the values that
/// follow them in the order of the table.
const FIRST: [u16; 4] = [70, 50, 0, 3000];
const VALUES: [i16; 51] = [
    200, 512, 1000, 1400, // leading, axis, accent bases
    400, 800, 300, // subscript: down, top maximum, drop
    800, 600, 200, 500, 400, 900, 100, // superscript, gap, bottom maximum, space
    200, 300, 250, 1200, // upper and lower limits
    900, 1400, 700, 1300, 300, 600, // stack
    0, 0, 150, 160, // stretch stack
    800, 1400, 700, 1300, 100, 300, 80, 110, 310, // fraction
    0, 0, // skewed fraction
    180, 90, 70, 190, 95, 75, // overbar and underbar
    120, 240, 100, 60, 128, -256, // radical
];
const DEGREE_PERCENT: u16 = 60;

fn u16s(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn len(bytes: &[u8]) -> u16 {
    u16::try_from(bytes.len()).unwrap()
}

fn record(value: i16) -> [u8; 4] {
    let [a, b] = value.to_be_bytes();
    [a, b, 0, 0]
}

fn parted(head: &[u8], parts: &[Vec<u8>], middle: &[u8]) -> Vec<u8> {
    let mut at = len(head) + 2 * u16::try_from(parts.len()).unwrap() + len(middle);
    let mut out = head.to_vec();
    for part in parts {
        out.extend(at.to_be_bytes());
        at += len(part);
    }
    out.extend(middle);
    out.extend(parts.concat());
    out
}

type Variant = (char, u16);

struct Part {
    glyph: char,
    connectors: [u16; 2],
    length: u16,
    extender: bool,
}

struct Growing {
    symbol: char,
    variants: &'static [Variant],
    parts: &'static [Part],
}

const VERTICAL: &[Growing] = &[
    Growing {
        symbol: '(',
        variants: &[('(', 1900), ('[', 3000), ('{', 4500)],
        parts: &[
            Part {
                glyph: 'L',
                connectors: [0, 400],
                length: 1409,
                extender: false,
            },
            Part {
                glyph: 'I',
                connectors: [400, 400],
                length: 1409,
                extender: true,
            },
            Part {
                glyph: 'F',
                connectors: [400, 0],
                length: 1409,
                extender: false,
            },
        ],
    },
    // An extender with no length cannot make a taller fence.
    Growing {
        symbol: '|',
        variants: &[('|', 1900)],
        parts: &[Part {
            glyph: '|',
            connectors: [0, 0],
            length: 0,
            extender: true,
        }],
    },
    Growing {
        symbol: '\u{221A}',
        variants: &[('\u{221A}', 1700), ('V', 2600), ('W', 6000)],
        parts: &[],
    },
    Growing {
        symbol: '\u{2211}',
        variants: &[('\u{2211}', 2300), ('E', 3100)],
        parts: &[],
    },
    Growing {
        symbol: '\u{222B}',
        variants: &[('\u{222B}', 2300), ('J', 3100)],
        parts: &[],
    },
];

const HORIZONTAL: &[Growing] = &[
    Growing {
        symbol: '\u{2192}',
        variants: &[('\u{2192}', 2048)],
        parts: &[
            Part {
                glyph: '\u{2014}',
                connectors: [500, 500],
                length: 2048,
                extender: true,
            },
            Part {
                glyph: '\u{2192}',
                connectors: [500, 0],
                length: 2048,
                extender: false,
            },
        ],
    },
    Growing {
        symbol: '\u{302}',
        variants: &[('\u{302}', 600), ('T', 1300), ('M', 4000)],
        parts: &[],
    },
    Growing {
        symbol: '\u{23B4}',
        variants: &[],
        parts: &[],
    },
];

struct Glyphs<'a>(&'a Face<'a>);

impl Glyphs<'_> {
    fn id(&self, c: char) -> u16 {
        self.0.glyph(c).unwrap_or_else(|| panic!("{c}")).0
    }

    fn covered<T>(&self, entries: Vec<(char, T)>) -> (Vec<u8>, Vec<T>) {
        let mut entries: Vec<_> = entries
            .into_iter()
            .filter_map(|(c, data)| Some((self.0.glyph(c)?.0, data)))
            .collect();
        entries.sort_by_key(|(glyph, _)| *glyph);
        let mut coverage = u16s(&[1, u16::try_from(entries.len()).unwrap()]);
        let (glyphs, data): (Vec<u16>, Vec<T>) = entries.into_iter().unzip();
        coverage.extend(u16s(&glyphs));
        (coverage, data)
    }

    fn values(&self, entries: &[(char, i16)]) -> Vec<u8> {
        let (coverage, values) = self.covered(entries.to_vec());
        let mut middle = u16s(&[u16::try_from(values.len()).unwrap()]);
        middle.extend(values.into_iter().flat_map(record));
        parted(&[], &[coverage], &middle)
    }

    /// The kerning of the corner of a base for a superscript: 0 below
    /// the height 1000 and `above` from there.
    fn kerns(&self, entries: &[(char, i16)]) -> Vec<u8> {
        let (coverage, values) = self.covered(entries.to_vec());
        let count = u16::try_from(values.len()).unwrap();
        let start = 4 + 8 * count;
        let mut out = u16s(&[start, count]);
        let size = 14;
        for k in 0..count {
            out.extend(u16s(&[start + len(&coverage) + k * size, 0, 0, 0]));
        }
        out.extend(coverage);
        for above in values {
            out.extend(u16s(&[1]));
            out.extend([1000, 0, above].into_iter().flat_map(record));
        }
        out
    }

    fn construction(&self, growing: &Growing) -> Vec<u8> {
        let mut out = Vec::new();
        let count = u16::try_from(growing.variants.len()).unwrap();
        let parts_at = if growing.parts.is_empty() {
            0
        } else {
            4 + 4 * count
        };
        out.extend(u16s(&[parts_at, count]));
        for &(c, length) in growing.variants {
            out.extend(u16s(&[self.id(c), length]));
        }
        if !growing.parts.is_empty() {
            out.extend(record(0));
            out.extend(u16s(&[u16::try_from(growing.parts.len()).unwrap()]));
            for part in growing.parts {
                let [start, end] = part.connectors;
                let extender = u16::from(part.extender);
                out.extend(u16s(&[
                    self.id(part.glyph),
                    start,
                    end,
                    part.length,
                    extender,
                ]));
            }
        }
        out
    }

    fn variants(&self) -> Vec<u8> {
        let side = |list: &'static [Growing]| {
            self.covered(
                list.iter()
                    .map(|growing| (growing.symbol, growing))
                    .collect(),
            )
        };
        let (vertical, tall) = side(VERTICAL);
        let (horizontal, wide) = side(HORIZONTAL);
        let count = |list: &[&Growing]| u16::try_from(list.len()).unwrap();
        let fixed = 10 + 2 * (count(&tall) + count(&wide));
        let mut out = u16s(&[
            100,
            fixed,
            fixed + len(&vertical),
            count(&tall),
            count(&wide),
        ]);
        let mut at = fixed + len(&vertical) + len(&horizontal);
        let tables: Vec<_> = tall
            .iter()
            .chain(&wide)
            .map(|growing| self.construction(growing))
            .collect();
        for table in &tables {
            out.extend(at.to_be_bytes());
            at += len(table);
        }
        out.extend(vertical);
        out.extend(horizontal);
        out.extend(tables.concat());
        out
    }
}

pub(crate) fn math_font() -> Vec<u8> {
    let font = arimo_regular();
    let face = Face::parse(font, &FontLimits::default()).unwrap();
    let glyphs = Glyphs(&face);
    let mut constants = u16s(&FIRST);
    constants.extend(VALUES.into_iter().flat_map(record));
    constants.extend(DEGREE_PERCENT.to_be_bytes());
    let info = parted(
        &[],
        &[
            glyphs.values(&[('f', 200), ('J', 400)]),
            glyphs.values(&[('v', 900), ('\u{302}', -300)]),
            u16s(&[1, 0]),
            glyphs.kerns(&[('V', -300)]),
        ],
        &[],
    );
    let math = parted(
        &0x0001_0000u32.to_be_bytes(),
        &[constants, info, glyphs.variants()],
        &[],
    );
    with_table(font, *b"MATH", &math)
}

pub(crate) fn tables(font: &[u8]) -> Vec<([u8; 4], std::ops::Range<usize>)> {
    let u32_at = |at: usize| {
        let bytes: [u8; 4] = font[at..at + 4].try_into().unwrap();
        usize::try_from(u32::from_be_bytes(bytes)).unwrap()
    };
    let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
    (0..count)
        .map(|k| {
            let entry = 12 + 16 * k;
            let (at, size) = (u32_at(entry + 8), u32_at(entry + 12));
            (font[entry..entry + 4].try_into().unwrap(), at..at + size)
        })
        .collect()
}

pub(crate) fn with_table(font: &[u8], tag: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut parts: Vec<([u8; 4], &[u8])> = tables(font)
        .into_iter()
        .filter(|(known, _)| *known != tag)
        .map(|(known, range)| (known, &font[range]))
        .collect();
    parts.push((tag, data));
    parts.sort_by_key(|(tag, _)| *tag);
    let mut out = font[..4].to_vec();
    out.extend(u16s(&[u16::try_from(parts.len()).unwrap(), 0, 0, 0]));
    let mut at = u32::try_from(12 + 16 * parts.len()).unwrap();
    for (tag, data) in &parts {
        let size = u32::try_from(data.len()).unwrap();
        out.extend(tag);
        for value in [0, at, size] {
            out.extend(value.to_be_bytes());
        }
        at += size.next_multiple_of(4);
    }
    for (_, data) in &parts {
        out.extend(*data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}
