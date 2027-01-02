use weavon_script_shaper::*;

pub fn fuel() -> Fuel {
    Fuel::new(16 << 20, 10_000_000, 32)
}
pub type Bytes = Vec<u8>;
pub fn words(items: &[u16]) -> Bytes {
    items.iter().flat_map(|v| v.to_be_bytes()).collect()
}
pub fn set(t: &mut [u8], p: usize, n: u16) {
    t[p..p + 2].copy_from_slice(&n.to_be_bytes())
}
pub fn wide(t: &mut [u8], p: usize, n: u32) {
    t[p..p + 4].copy_from_slice(&n.to_be_bytes())
}
pub fn append(t: &mut Bytes, p: usize, data: Bytes) {
    let n = t.len();
    set(t, p, n.try_into().unwrap());
    t.extend(data)
}
pub fn table(items: &[u16], subs: Vec<(usize, Bytes)>) -> Bytes {
    let mut t = words(items);
    for (p, s) in subs {
        append(&mut t, p, s)
    }
    t
}
pub fn cov(ids: &[u16]) -> Bytes {
    [words(&[1, ids.len() as u16]), words(ids)].concat()
}
pub fn single(a: u16, b: u16) -> Bytes {
    table(&[2, 0, 1, b], vec![(2, cov(&[a]))])
}
pub fn seq(a: u16, items: &[u16]) -> Bytes {
    table(
        &[1, 0, 1, 0],
        vec![
            (2, cov(&[a])),
            (6, [words(&[items.len() as u16]), words(items)].concat()),
        ],
    )
}
pub fn lig(ids: &[u16], out: u16) -> Bytes {
    let rule = [words(&[out, ids.len() as u16]), words(&ids[1..])].concat();
    table(
        &[1, 0, 1, 0],
        vec![(2, cov(&ids[..1])), (6, table(&[1, 0], vec![(2, rule)]))],
    )
}
pub fn lookup(kind: u16, flags: u16, sub: Bytes) -> Bytes {
    let mut header = vec![kind, flags, 1, 0];
    if flags & 16 != 0 {
        header.push(0)
    }
    table(&header, vec![(6, sub)])
}
pub fn layout(features: &[(Tag, Vec<u16>)], lookups: Vec<Bytes>) -> Bytes {
    layout_for(b"DFLT", features, lookups)
}
pub fn layout_for(script: &Tag, features: &[(Tag, Vec<u16>)], lookups: Vec<Bytes>) -> Bytes {
    let mut names = features.to_vec();
    names.sort_by_key(|x| x.0);
    let n = names.len() as u16;
    let mut scripts = [&[0, 1], script.as_slice(), &words(&[8, 4, 0, 0, 65535, n])].concat();
    for j in 0..n {
        scripts.extend(words(&[j]))
    }
    let mut list = words(&[n]);
    list.resize(2 + 6 * names.len(), 0);
    for (i, (name, ids)) in names.into_iter().enumerate() {
        list[2 + 6 * i..6 + 6 * i].copy_from_slice(&name);
        append(
            &mut list,
            6 + 6 * i,
            [words(&[0, ids.len() as u16]), words(&ids)].concat(),
        )
    }
    let mut l = words(&[lookups.len() as u16]);
    l.resize(2 + 2 * lookups.len(), 0);
    for (j, s) in lookups.into_iter().enumerate() {
        append(&mut l, 2 + 2 * j, s)
    }
    table(&[1, 0, 0, 0, 0], vec![(4, scripts), (6, list), (8, l)])
}
pub fn tagged(tags: Vec<(Tag, Bytes)>) -> Bytes {
    let mut names: Vec<(Tag, Vec<u16>)> = Vec::new();
    for (j, (name, _)) in tags.iter().enumerate() {
        if let Some(a) = names.iter_mut().find(|x| x.0 == *name) {
            a.1.push(j as u16)
        } else {
            names.push((*name, vec![j as u16]))
        }
    }
    layout(&names, tags.into_iter().map(|x| x.1).collect())
}
pub fn mark_to(kind: u16, base: u16, mark: u16, x: u16, y: u16) -> Bytes {
    let marks = table(&[1, 0, 0], vec![(4, words(&[1, 10, 20]))]);
    let anchors = if kind == 5 {
        let a = table(
            &[2, 0, 0],
            vec![(2, words(&[1, x, y])), (4, words(&[1, x + 200, y + 80]))],
        );
        table(&[1, 0], vec![(2, a)])
    } else {
        table(&[1, 0], vec![(2, words(&[1, x, y]))])
    };
    table(
        &[1, 0, 0, 1, 0, 0],
        vec![
            (2, cov(&[mark])),
            (4, cov(&[base])),
            (8, marks),
            (10, anchors),
        ],
    )
}
pub fn cursive(a: u16, b: u16) -> Bytes {
    table(
        &[1, 0, 2, 0, 0, 0, 0],
        vec![
            (2, cov(&[a, b])),
            (8, words(&[1, 400, 100])),
            (10, words(&[1, 50, 30])),
        ],
    )
}
pub fn classes() -> Bytes {
    let class = words(&[
        2, 8, 1, 7, 1, 8, 8, 2, 9, 10, 3, 17, 18, 3, 22, 22, 2, 31, 32, 3, 33, 33, 3, 34, 34, 2,
    ]);
    let points = table(&[0, 1, 0], vec![(0, cov(&[1])), (4, words(&[2, 4, 7]))]);
    let carets = table(
        &[0, 1, 0],
        vec![
            (0, cov(&[8])),
            (
                4,
                table(
                    &[3, 0, 0, 0],
                    vec![
                        (2, words(&[1, 230])),
                        (4, words(&[2, 17])),
                        (6, words(&[3, 290, 0])),
                    ],
                ),
            ),
        ],
    );
    let filter = [words(&[1, 1, 0, 8]), cov(&[9])].concat();
    table(
        &[1, 2, 0, 0, 0, 0, 0],
        vec![
            (4, class),
            (6, points),
            (8, carets),
            (10, words(&[1, 9, 2, 1, 2])),
            (12, filter),
        ],
    )
}
pub fn cmap12() -> Bytes {
    cmap(&[
        ('A', 1),
        ('Ä', 84),
        ('̈', 85),
        ('B', 2),
        ('C', 3),
        ('D', 4),
        ('V', 5),
        ('f', 6),
        ('i', 7),
        ('́', 9),
        ('̂', 10),
        ('a', 11),
        ('1', 12),
        ('x', 13),
        ('y', 14),
        ('ل', 15),
        ('ا', 16),
        ('َ', 17),
        ('ّ', 18),
        ('ب', 19),
        ('र', 26),
        ('्', 27),
        ('क', 28),
        ('ष', 29),
        ('ि', 30),
        ('ं', 31),
        ('ु', 32),
        ('。', 35),
        ('「', 36),
        ('」', 37),
        ('日', 38),
        ('本', 39),
        ('√', 40),
        ('(', 41),
        (')', 42),
        ('∫', 43),
        ('^', 44),
        ('𝑥', 13),
        (' ', 45),
        ('א', 46),
        ('ב', 47),
        ('Ω', 48),
        ('я', 49),
        ('ܒ', 50),
        ('ܐ', 51),
        ('ܕ', 52),
        ('م', 53),
        ('،', 54),
        ('؟', 55),
        ('्', 27),
        ('ँ', 31),
        ('ः', 31),
        ('2', 56),
        ('3', 57),
        ('4', 58),
        ('5', 59),
        ('6', 60),
    ])
}
pub fn cmap(pairs: &[(char, u16)]) -> Bytes {
    let mut pairs = pairs.to_vec();
    pairs.sort();
    pairs.dedup();
    let n = pairs.len() as u16;
    let mut t = words(&[0, 1, 3, 10, 0, 12, 12, 0, 0, 16 + 12 * n, 0, 0, 0, n]);
    for (c, g) in pairs {
        t.extend((c as u32).to_be_bytes().repeat(2));
        t.extend(words(&[0, g]))
    }
    t
}
pub fn cmap4() -> Bytes {
    words(&[
        0,
        1,
        3,
        1,
        0,
        12,
        4,
        44,
        0,
        6,
        4,
        1,
        2,
        65,
        66,
        65535,
        0,
        65,
        66,
        65535,
        (-64i16) as u16,
        1,
        1,
        0,
        4,
        0,
        1,
        0,
    ])
}
fn checksum(data: &[u8]) -> u32 {
    data.chunks(4)
        .map(|chunk| {
            let mut b = [0; 4];
            b[..chunk.len()].copy_from_slice(chunk);
            u32::from_be_bytes(b)
        })
        .fold(0, u32::wrapping_add)
}
pub fn sfnt(extra: Vec<(Tag, Bytes)>) -> Bytes {
    let mut head = vec![0; 54];
    wide(&mut head, 0, 65536);
    wide(&mut head, 12, 0x5f0f3cf5);
    set(&mut head, 18, 1000);
    let mut hh = vec![0; 36];
    wide(&mut hh, 0, 65536);
    set(&mut hh, 4, 700);
    set(&mut hh, 6, (-200i16) as u16);
    set(&mut hh, 34, 1);
    let mut hmtx = vec![0; 2 * 129];
    set(&mut hmtx, 0, 500);
    let mut os = vec![0; 96];
    set(&mut os, 0, 4);
    set(&mut os, 4, 400);
    set(&mut os, 68, 740);
    let mut maxp = vec![0; 32];
    wide(&mut maxp, 0, 65536);
    set(&mut maxp, 4, 128);
    let mut tables = vec![
        (*b"head", head),
        (*b"hhea", hh),
        (*b"hmtx", hmtx),
        (*b"maxp", maxp),
        (*b"OS/2", os),
        (*b"cmap", cmap12()),
        (*b"GDEF", classes()),
    ];
    for (tag, b) in extra {
        tables.retain(|a| a.0 != tag);
        tables.push((tag, b))
    }
    tables.sort_by_key(|x| x.0);
    let n = tables.len() as u16;
    let k = n.ilog2() as u16;
    let power = 16 << k;
    let mut data = words(&[1, 0, n, power, k, 16 * n - power]);
    data.resize(12 + 16 * tables.len(), 0);
    let mut adjustment = 0;
    for (j, (tag, t)) in tables.into_iter().enumerate() {
        let p = 12 + j * 16;
        data[p..p + 4].copy_from_slice(&tag);
        let pos = data.len();
        if &tag == b"head" {
            adjustment = pos + 8
        }
        wide(&mut data, p + 4, checksum(&t));
        wide(&mut data, p + 8, pos as u32);
        wide(&mut data, p + 12, t.len() as u32);
        data.extend(t);
        data.resize(data.len().next_multiple_of(4), 0)
    }
    let sum = checksum(&data);
    wide(&mut data, adjustment, 0xb1b0afbau32.wrapping_sub(sum));
    data
}
pub fn math() -> Bytes {
    let mut constants = words(&[80, 60, 1000, 1400]);
    for i in 4..55 {
        let v = match i {
            5 => 250,
            6 => 450,
            8 => 300,
            9 => 350,
            10 => 50,
            11 => 400,
            12 => 350,
            13 => 120,
            14 => 280,
            15 => 100,
            16 => 300,
            17 => 40,
            18 | 20 => 100,
            19 | 21 => 250,
            32..=35 => 550,
            38 | 51 => 40,
            49 | 50 => 100,
            52 => 60,
            _ => 80,
        };
        constants.extend(words(&[v, 0]))
    }
    constants.extend(words(&[60]));
    let italic = table(&[0, 1, 35, 0], vec![(0, cov(&[13]))]);
    let top = table(&[0, 2, 310, 0, 200, 0], vec![(0, cov(&[13, 44]))]);
    let stair = words(&[1, 400, 0, (-60i16) as u16, 0, 20, 0]);
    let other = words(&[0, 10, 0]);
    let kern = table(
        &[0, 2, 0, 0, 0, 0, 0, 0, 0, 0],
        vec![
            (0, cov(&[13, 14])),
            (4, stair.clone()),
            (8, stair),
            (14, other.clone()),
            (18, other),
        ],
    );
    let info = table(
        &[0, 0, 0, 0],
        vec![(0, italic), (2, top), (4, cov(&[43])), (6, kern)],
    );
    let assembly = words(&[
        20, 0, 3, 70, 0, 100, 400, 0, 71, 100, 100, 300, 1, 72, 100, 0, 400, 0,
    ]);
    let construction = table(&[0, 2, 61, 900, 62, 1400], vec![(0, assembly)]);
    let horizontal = table(
        &[0, 1, 44, 500],
        vec![(
            0,
            words(&[
                0, 0, 3, 75, 0, 60, 300, 0, 76, 60, 60, 200, 1, 77, 60, 0, 300, 0,
            ]),
        )],
    );
    let variants = table(
        &[40, 0, 0, 4, 1, 0, 0, 0, 0, 0],
        vec![
            (2, cov(&[40, 41, 42, 43])),
            (4, cov(&[44])),
            (10, construction.clone()),
            (12, construction.clone()),
            (14, construction.clone()),
            (16, construction),
            (18, horizontal),
        ],
    );
    table(
        &[1, 0, 0, 0, 0],
        vec![(4, constants), (6, info), (8, variants)],
    )
}
pub fn demo() -> Bytes {
    let sub = tagged(vec![
        (*b"liga", lookup(4, 8, lig(&[6, 7], 8))),
        (*b"smcp", lookup(1, 0, single(11, 80))),
        (*b"tnum", lookup(1, 0, single(12, 81))),
        (*b"init", lookup(1, 0, single(15, 20))),
        (*b"fina", lookup(1, 0, single(16, 21))),
        (*b"rlig", lookup(4, 8, lig(&[20, 21], 22))),
        (*b"init", lookup(1, 0, single(19, 23))),
        (*b"medi", lookup(1, 0, single(19, 24))),
        (*b"fina", lookup(1, 0, single(19, 25))),
        (*b"rphf", lookup(4, 0, lig(&[26, 27], 33))),
        (*b"cjct", lookup(4, 0, lig(&[28, 27, 29], 34))),
    ]);
    let pair = table(
        &[1, 0, 4, 0, 1, 0],
        vec![(2, cov(&[1])), (10, words(&[1, 5, (-60i16) as u16]))],
    );
    let pos = tagged(vec![
        (*b"kern", lookup(2, 0, pair)),
        (*b"mark", lookup(5, 0, mark_to(5, 8, 9, 100, 200))),
        (*b"mark", lookup(4, 0, mark_to(4, 1, 9, 130, 250))),
        (*b"mkmk", lookup(6, 0, mark_to(6, 9, 10, 40, 170))),
        (*b"mark", lookup(5, 0, mark_to(5, 22, 18, 100, 200))),
        (*b"mkmk", lookup(6, 0, mark_to(6, 18, 17, 60, 110))),
        (*b"curs", lookup(3, 9, cursive(23, 25))),
        (*b"abvm", lookup(4, 0, mark_to(4, 34, 31, 190, 550))),
        (
            *b"blwm",
            lookup(4, 0, mark_to(4, 34, 32, 150, (-200i16) as u16)),
        ),
    ]);
    sfnt(vec![(*b"GSUB", sub), (*b"GPOS", pos), (*b"MATH", math())])
}
pub fn formula(m: &Math<'_>, f: &mut Fuel) -> Result<MathBox> {
    use MathNode::*;
    let x = Atom(13);
    let y = Atom(14);
    let scripts = SubSup(&x, &y, &y);
    let frac = Frac(&scripts, &x);
    let nested = Frac(&frac, &y);
    let surd = Radical(&nested);
    let op = LargeOp {
        glyph: 43,
        lower: Some(&x),
        upper: Some(&y),
    };
    let accent = Accent(&x, 44);
    let rows: &[&[MathNode]] = &[&[surd, op], &[accent, frac]];
    m.layout(&Delimited(41, &Matrix(rows), 42), f)
}
pub const CASES: [(&str, &str); 5] = [
    ("Latin", "AV fi a1 f́i"),
    ("Arabic", "بب لَّا ببب"),
    ("Devanagari", "र्क्षिं क्षु"),
    ("Bidi", "A (אב \u{2067}لَا \u{2066}AV\u{2069}\u{2069}) B"),
    ("CJK", "「日本」。日本"),
];
pub fn options() -> Options<'static> {
    const FEATURES: &[(Tag, u16)] = &[(*b"smcp", 1), (*b"tnum", 1)];
    Options {
        features: FEATURES,
        compress_cjk: true,
        ..Options::default()
    }
}

/// A generated font and its lines of text with the output of `hb-shape`.
pub struct Recorded {
    pub name: &'static str,
    pub font: Bytes,
    pub lines: Vec<(String, &'static str)>,
}
/// Read the cases that `python3 tools/fuzz.py record tests/recorded.txt` writes.
pub fn recorded() -> impl Iterator<Item = Recorded> {
    let hex = |s: &str| u32::from_str_radix(s, 16).unwrap();
    let groups = include_str!("../recorded.txt").split_terminator("\n\n");
    groups.map(move |group| {
        let mut rows = group.lines();
        let name = rows.next().unwrap();
        let font = rows.next().unwrap();
        let bytes = (0..font.len()).step_by(2);
        let lines = rows.map(|row| {
            let (text, glyphs) = row.split_once('\t').unwrap();
            let text = text.split(' ').map(|c| char::from_u32(hex(c)).unwrap());
            (text.collect(), glyphs)
        });
        Recorded {
            name,
            font: bytes.map(|i| hex(&font[i..i + 2]) as u8).collect(),
            lines: lines.collect(),
        }
    })
}
/// Write `glyph,cluster,advance,x,y` for each glyph.
pub fn row(glyphs: &[Glyph]) -> String {
    let glyphs = glyphs
        .iter()
        .map(|g| format!("{},{},{},{},{}", g.id, g.start, g.advance, g.x, g.y));
    glyphs.collect::<Vec<_>>().join(" ")
}
