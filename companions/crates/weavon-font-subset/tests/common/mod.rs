#![allow(dead_code, reason = "each test uses a part of the font builder")]
use std::{collections::BTreeMap, io::Write, process::*};
use weavon_font_subset::*;
pub fn fuel() -> Fuel {
    Fuel::new(1 << 30, 500_000_000, 32)
}
pub fn w16(v: &[u16]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_be_bytes()).collect()
}
pub fn u(d: &[u8], p: usize) -> usize {
    u16::from_be_bytes([d[p], d[p + 1]]) as usize
}
pub fn long(d: &[u8], p: usize) -> usize {
    u(d, p) << 16 | u(d, p + 2)
}
/// Join a header with 16-bit offsets to blocks. Each `None` is a null offset.
pub fn tie(mut head: Vec<u8>, at: &[usize], blocks: &[Option<Vec<u8>>]) -> Vec<u8> {
    for (&p, b) in at.iter().zip(blocks) {
        if let Some(b) = b {
            let off = head.len() as u16;
            head[p..p + 2].copy_from_slice(&off.to_be_bytes());
            head.extend(b);
        }
    }
    head
}
pub fn list(prefix: &[u16], blocks: Vec<Vec<u8>>) -> Vec<u8> {
    let mut h = w16(prefix);
    h.extend((blocks.len() as u16).to_be_bytes());
    let at: Vec<_> = (0..blocks.len()).map(|i| h.len() + 2 * i).collect();
    h.resize(h.len() + 2 * blocks.len(), 0);
    tie(h, &at, &blocks.into_iter().map(Some).collect::<Vec<_>>())
}
pub fn cov(g: &[u16]) -> Vec<u8> {
    w16(&[&[1, g.len() as u16], g].concat())
}
pub type Lookup = (u16, u16, Vec<Vec<u8>>);
pub fn single(pairs: &[(u16, u16)]) -> Vec<u8> {
    let mut h = vec![2, 0, pairs.len() as u16];
    h.extend(pairs.iter().map(|p| p.1));
    tie(
        w16(&h),
        &[2],
        &[Some(cov(&pairs.iter().map(|p| p.0).collect::<Vec<_>>()))],
    )
}
pub fn multiple(g: u16, out: &[u16]) -> Vec<u8> {
    tie(
        w16(&[1, 0, 1, 0]),
        &[2, 6],
        &[
            Some(cov(&[g])),
            Some(w16(&[&[out.len() as u16], out].concat())),
        ],
    )
}
pub fn ligature(seq: &[u16], out: u16) -> Vec<u8> {
    let lig = w16(&[&[out, seq.len() as u16], &seq[1..]].concat());
    tie(
        w16(&[1, 0, 1, 0]),
        &[2, 6],
        &[Some(cov(&seq[..1])), Some(list(&[], vec![lig]))],
    )
}
/// Chained context format 3 without backtrack or lookahead.
pub fn chain(input: &[&[u16]], calls: &[(u16, u16)]) -> Vec<u8> {
    let mut h = vec![3, 0, input.len() as u16];
    let start = 2 * h.len();
    h.extend(vec![0; input.len()]);
    h.extend([0, calls.len() as u16]);
    for c in calls {
        h.extend([c.0, c.1])
    }
    let at: Vec<_> = (0..input.len()).map(|i| start + 2 * i).collect();
    tie(
        w16(&h),
        &at,
        &input.iter().map(|g| Some(cov(g))).collect::<Vec<_>>(),
    )
}
pub type Lang = (Tag, Vec<u16>);
/// features: tag and lookups. scripts: tag, default feature list, languages.
pub fn layout(
    lookups: Vec<Lookup>,
    features: &[(Tag, Vec<u16>)],
    scripts: &[(Tag, Vec<u16>, Vec<Lang>)],
) -> Vec<u8> {
    let sys = |f: &[u16]| w16(&[&[0, 65535, f.len() as u16], f].concat());
    let tagged = |rows: Vec<(Tag, Vec<u8>)>, prefix: Vec<u8>| {
        let mut h = prefix;
        h.extend((rows.len() as u16).to_be_bytes());
        let base = h.len();
        for r in &rows {
            h.extend(r.0);
            h.extend([0, 0])
        }
        let at: Vec<_> = (0..rows.len()).map(|i| base + 6 * i + 4).collect();
        tie(
            h,
            &at,
            &rows.into_iter().map(|r| Some(r.1)).collect::<Vec<_>>(),
        )
    };
    let s = tagged(
        scripts
            .iter()
            .map(|(t, d, l)| {
                let mut b = tagged(l.iter().map(|(t, f)| (*t, sys(f))).collect(), vec![0, 0]);
                let off = b.len() as u16;
                b[..2].copy_from_slice(&off.to_be_bytes());
                b.extend(sys(d));
                (*t, b)
            })
            .collect(),
        vec![],
    );
    let f = tagged(
        features
            .iter()
            .map(|(t, l)| (*t, w16(&[&[0, l.len() as u16], &l[..]].concat())))
            .collect(),
        vec![],
    );
    let l = list(
        &[],
        lookups
            .into_iter()
            .map(|(ty, flag, subs)| list(&[ty, flag], subs))
            .collect(),
    );
    tie(
        w16(&[1, 0, 0, 0, 0]),
        &[4, 6, 8],
        &[Some(s), Some(f), Some(l)],
    )
}
pub fn simple(lookups: Vec<Lookup>, active: &[u16]) -> Vec<u8> {
    layout(
        lookups,
        &[(*b"ccmp", active.to_vec())],
        &[(*b"DFLT", vec![0], vec![]), (*b"latn", vec![0], vec![])],
    )
}
pub fn cmap(platform: u16, encoding: u16, map: &[(u32, u16)]) -> Vec<u8> {
    if map.iter().any(|m| m.0 > 65535) || platform == 3 && encoding == 10 {
        let mut b = w16(&[0, 1, platform, encoding, 0, 12, 12, 0]);
        b.extend((16 + 12 * map.len() as u32).to_be_bytes());
        b.extend([0; 4]);
        b.extend((map.len() as u32).to_be_bytes());
        for m in map {
            for x in [m.0, m.0, m.1 as u32] {
                b.extend(x.to_be_bytes())
            }
        }
        return b;
    }
    let n = map.len() as u16 + 1;
    let mut t = vec![4, 16 + 8 * n, 0, 2 * n, 0, 0, 0];
    t.extend(map.iter().map(|m| m.0 as u16).chain([65535, 0]));
    t.extend(map.iter().map(|m| m.0 as u16).chain([65535]));
    t.extend(map.iter().map(|m| m.1.wrapping_sub(m.0 as u16)).chain([1]));
    t.extend(vec![0; n as usize]);
    [w16(&[0, 1, platform, encoding, 0, 12]), w16(&t)].concat()
}
/// Each glyph is a square. Its advance is 500 plus ten times its index.
pub fn font(n: u16, chars: &[(u32, u16)], extra: Vec<(Tag, Vec<u8>)>) -> Vec<u8> {
    let mut t = BTreeMap::new();
    let mut head = vec![0; 54];
    head[..4].copy_from_slice(&65536u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5f0f3cf5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    t.insert(*b"head", head);
    let mut hhea = vec![0; 36];
    hhea[..4].copy_from_slice(&65536u32.to_be_bytes());
    hhea[4..8].copy_from_slice(&w16(&[800, 65336]));
    hhea[34..].copy_from_slice(&n.to_be_bytes());
    t.insert(*b"hhea", hhea);
    let mut maxp = vec![0; 32];
    maxp[..6].copy_from_slice(&w16(&[1, 0, n]));
    t.insert(*b"maxp", maxp);
    t.insert(
        *b"hmtx",
        (0..n).flat_map(|g| w16(&[500 + 10 * g, 0])).collect(),
    );
    let mut square = w16(&[1, 0, 0, 100, 100, 3, 0]);
    square.extend([1, 1, 1, 1]);
    square.extend(w16(&[0, 100, 0, 65436, 0, 0, 100, 0]));
    t.insert(
        *b"loca",
        (0..=n)
            .flat_map(|g| w16(&[(g as usize * square.len() / 2) as u16]))
            .collect(),
    );
    t.insert(*b"glyf", square.repeat(n as usize));
    t.insert(*b"cmap", cmap(3, 1, chars));
    t.extend(extra);
    sfnt(&t)
}
pub fn sfnt(t: &BTreeMap<Tag, Vec<u8>>) -> Vec<u8> {
    let mut b = w16(&[1, 0, t.len() as u16, 0, 0, 0]);
    let mut p = 12 + 16 * t.len();
    for (k, v) in t {
        b.extend(k);
        for x in [0, p, v.len()] {
            b.extend((x as u32).to_be_bytes())
        }
        p += v.len().next_multiple_of(4);
    }
    for v in t.values() {
        b.extend(v);
        b.resize(b.len().next_multiple_of(4), 0)
    }
    b
}
pub fn table<'a>(d: &'a [u8], k: &Tag) -> Option<&'a [u8]> {
    (0..u(d, 4))
        .map(|i| 12 + 16 * i)
        .find(|&p| d[p..p + 4] == *k)
        .map(|p| &d[long(d, p + 8)..][..long(d, p + 12)])
}
/// Glyph, x advance, y advance, x offset and y offset from HarfBuzz.
pub type Glyph = (u16, [i32; 4]);
pub fn hb(font: &[u8], text: &str, args: &[&str]) -> Vec<Glyph> {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "weavon-font-subset-{}-{}",
        id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::File::create(&path)
        .and_then(|mut f| f.write_all(font))
        .expect("temporary font");
    let out = Command::new("hb-shape")
        .arg(&path)
        .args(["--no-glyph-names", "--no-clusters", "--text", text])
        .args(args)
        .output()
        .expect("this test needs hb-shape");
    let _ = std::fs::remove_file(&path);
    assert!(
        out.status.success(),
        "hb-shape failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let s = String::from_utf8(out.stdout).unwrap();
    s.trim()
        .trim_matches(['[', ']'])
        .split('|')
        .map(|g| {
            let (head, adv) = g.split_once('+').unwrap();
            let (gid, off) = head.split_once('@').unwrap_or((head, "0,0"));
            let pair = |s: &str| {
                let (a, b) = s.split_once(',').unwrap_or((s, "0"));
                (a.parse().unwrap(), b.parse().unwrap())
            };
            let ((ax, ay), (x, y)) = (pair(adv), pair(off));
            (gid.parse().unwrap(), [ax, ay, x, y])
        })
        .collect()
}
/// Set KEEP73 to a folder to save each source font, for example as input for hb-subset.
pub fn keep(name: &str, font: Vec<u8>) -> Vec<u8> {
    if let Ok(dir) = std::env::var("KEEP73") {
        std::fs::write(format!("{dir}/{name}.ttf"), &font).unwrap()
    }
    font
}
/// Shape with the source and with the subset, and translate the source glyph IDs.
pub fn compare(
    font: &[u8],
    req: &SubsetRequest,
    text: &str,
    args: &[&str],
) -> (Vec<Option<Glyph>>, Vec<Option<Glyph>>, Vec<u16>) {
    let s = subset(font, req, &mut fuel()).unwrap_or_else(|e| panic!("subset failed: {e:?}"));
    let src = hb(
        font,
        text,
        &[args, &[&format!("--face-index={}", req.face_index)]].concat(),
    );
    let old = src.iter().map(|g| g.0).collect();
    let want = src
        .into_iter()
        .map(|g| s.old_to_new.get(&g.0).map(|&n| (n, g.1)))
        .collect();
    (
        want,
        hb(&s.font, text, args).into_iter().map(Some).collect(),
        old,
    )
}
