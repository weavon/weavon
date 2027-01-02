use std::collections::BTreeMap;
use weavon_font_subset::*;
use weavon_script_shaper::{Font, Options};

fn words(v: &[u16]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_be_bytes()).collect()
}
fn set(b: &mut [u8], p: usize, n: u16) {
    b[p..p + 2].copy_from_slice(&n.to_be_bytes())
}
fn append(b: &mut Vec<u8>, p: usize, data: &[u8]) {
    let offset = b.len() as u16;
    set(b, p, offset);
    b.extend(data)
}
fn get(b: &[u8], p: usize) -> usize {
    u16::from_be_bytes([b[p], b[p + 1]]) as usize
}
fn sfnt(extras: Vec<(Tag, Vec<u8>)>) -> Vec<u8> {
    let mut head = vec![0; 54];
    set(&mut head, 0, 1);
    set(&mut head, 12, 0x5f0f);
    set(&mut head, 14, 0x3cf5);
    set(&mut head, 18, 1000);
    let mut hhea = vec![0; 36];
    set(&mut hhea, 0, 1);
    set(&mut hhea, 4, 800);
    set(&mut hhea, 6, (-200i16) as u16);
    set(&mut hhea, 34, 1);
    let mut maxp = vec![0; 32];
    set(&mut maxp, 0, 1);
    set(&mut maxp, 4, 16);
    let mut metrics = vec![0; 34];
    set(&mut metrics, 0, 500);
    let mut t = BTreeMap::from([
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"maxp", maxp),
        (*b"hmtx", metrics),
        (*b"loca", vec![0; 34]),
        (*b"glyf", vec![]),
        (
            *b"cmap",
            words(&[
                0, 1, 3, 10, 0, 12, 12, 0, 0, 40, 0, 0, 0, 2, 0, 65, 0, 65, 0, 3, 0, 66, 0, 66, 0,
                7,
            ]),
        ),
    ]);
    t.extend(extras);
    let mut b = vec![0; 12 + 16 * t.len()];
    b[0..4].copy_from_slice(if t.contains_key(b"CFF ") {
        b"OTTO"
    } else {
        b"true"
    });
    set(&mut b, 4, t.len() as u16);
    for (i, (tag, data)) in t.iter().enumerate() {
        let p = 12 + i * 16;
        let off = b.len() as u32;
        b[p..p + 4].copy_from_slice(tag);
        b[p + 8..p + 12].copy_from_slice(&off.to_be_bytes());
        b[p + 12..p + 16].copy_from_slice(&(data.len() as u32).to_be_bytes());
        b.extend(data);
        b.resize(b.len().next_multiple_of(4), 0)
    }
    b
}
fn budget() -> Fuel {
    Fuel::new(16 << 20, 10_000_000, 32)
}
fn table<'a>(font: &'a [u8], tag: &Tag) -> &'a [u8] {
    for i in 0..get(font, 4) {
        let p = 12 + 16 * i;
        if font[p..p + 4] == *tag {
            let a = get(font, p + 10);
            return &font[a..a + get(font, p + 14)];
        }
    }
    &[]
}
fn layout(lookups: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let mut b = words(&[
        1, 0, 10, 30, 44, 1, 0x4446, 0x4c54, 8, 4, 0, 0, 65535, 1, 0, 1, 0x6c69, 0x6761, 8, 0, 1, 0,
    ]);
    let mut list = words(&[lookups.len() as u16]);
    list.resize(2 + lookups.len() * 2, 0);
    for (i, (ty, s)) in lookups.iter().enumerate() {
        let mut lookup = words(&[*ty, 0, 1, 8]);
        lookup.extend(s);
        append(&mut list, 2 + 2 * i, &lookup)
    }
    b.extend(list);
    b
}
fn cov(g: u16) -> Vec<u8> {
    words(&[1, 1, g])
}
fn single() -> Vec<u8> {
    words(&[2, 8, 1, 12, 1, 1, 3])
}
fn chain(fmt: u16, chained: bool, target: u16) -> Vec<u8> {
    let mut sub = match fmt {
        1 => words(&[1, 0, 1, 0]),
        2 if chained => words(&[2, 0, 0, 0, 0, 1, 0]),
        2 => words(&[2, 0, 0, 1, 0]),
        _ if chained => words(&[3, 0, 1, 0, 0, 1, 0, target]),
        _ => words(&[3, 1, 1, 0, 0, target]),
    };
    if fmt == 3 {
        append(&mut sub, 6, &cov(3));
        return sub;
    }
    let p = sub.len() - 2;
    append(&mut sub, 2, &cov(3));
    if fmt == 2 {
        for j in (4..p - 2).step_by(2) {
            append(&mut sub, j, &words(&[2, 0]))
        }
    }
    let mut set = words(&[1, 4]);
    if chained {
        set.extend(words(&[0, 1, 0, 1, 0, target]))
    } else {
        set.extend(words(&[1, 1, 0, target]))
    }
    append(&mut sub, p, &set);
    sub
}
fn shape(data: &[u8], text: &str) -> std::result::Result<Vec<(u16, i32)>, String> {
    let mut f = budget();
    Font::parse(data, &mut f)
        .and_then(|font| font.shape(text, &Options::default(), &mut f))
        .map(|shaped| shaped.glyphs.iter().map(|g| (g.id, g.advance)).collect())
        .map_err(|e| format!("{e:?}"))
}
#[test]
fn context_formats_and_bounded_self_calls() -> std::result::Result<(), String> {
    for chained in [false, true] {
        for fmt in 1..=3 {
            let ty = if chained { 6 } else { 5 };
            let input = sfnt(vec![(
                *b"GSUB",
                layout(&[(ty, chain(fmt, chained, 1)), (1, single())]),
            )]);
            let output = subset(&input, &SubsetRequest::text("A"), &mut budget())
                .map_err(|e| format!("{e:?}"))?;
            assert_eq!(output.old_to_new.get(&12), Some(&2));
            assert_eq!(shape(&output.font, "A")?, [(2, 500)]);
            let bad = sfnt(vec![(*b"GSUB", layout(&[(ty, chain(fmt, chained, 0))]))]);
            let inert = subset(&bad, &SubsetRequest::text("A"), &mut budget())
                .map_err(|e| format!("{e:?}"))?;
            assert_eq!(shape(&inert.font, "A")?, [(inert.old_to_new[&3], 500)]);
            let mut gpos = layout(&[
                (ty + 2, chain(fmt, chained, 1)),
                (1, words(&[1, 8, 4, 11, 1, 1, 3])),
            ]);
            gpos[32..36].copy_from_slice(b"kern");
            let pos = sfnt(vec![(*b"GPOS", gpos)]);
            assert_eq!(
                shape(&pos, "A").map_err(|e| format!("original {chained} {fmt} {e}"))?,
                [(3, 511)],
                "source {chained} {fmt}"
            );
            let out = subset(&pos, &SubsetRequest::text("A"), &mut budget())
                .map_err(|e| format!("{e:?}"))?;
            assert_eq!(
                shape(&out.font, "A").map_err(|e| format!("rebuilt {chained} {fmt} {e}"))?,
                [(1, 511)]
            );
        }
    }
    Ok(())
}
#[test]
fn substitution_kinds_and_feature_filtering() -> std::result::Result<(), String> {
    for (kind, sub, expected) in [
        (1, words(&[1, 6, 9, 1, 1, 3]), vec![(3, 500), (2, 500)]),
        (
            2,
            words(&[1, 14, 1, 8, 2, 12, 13, 1, 1, 3]),
            vec![(3, 500), (4, 500), (2, 500)],
        ),
        (
            3,
            words(&[1, 14, 1, 8, 2, 12, 13, 1, 1, 3]),
            vec![(3, 500), (2, 500)],
        ),
        (
            4,
            words(&[1, 18, 1, 8, 1, 4, 12, 2, 7, 1, 1, 3]),
            vec![(3, 500)],
        ),
        (
            7,
            words(&[1, 1, 0, 8, 2, 8, 1, 12, 1, 1, 3]),
            vec![(3, 500), (2, 500)],
        ),
        (
            8,
            words(&[1, 12, 0, 0, 1, 12, 1, 1, 3]),
            vec![(3, 500), (2, 500)],
        ),
    ] {
        let input = sfnt(vec![(*b"GSUB", layout(&[(kind, sub)]))]);
        let mut req = SubsetRequest::text("AB");
        let output = subset(&input, &req, &mut budget()).map_err(|e| format!("{kind} {e:?}"))?;
        assert_eq!(shape(&output.font, "AB")?, expected, "lookup {kind}");
        if kind == 4 {
            assert_eq!(output.new_to_unicode.get(&3), Some(&vec!['A', 'B']));
            assert!(output.to_unicode.contains("<0003> <00410042>"))
        }
        req.features = Some(Default::default());
        let out = subset(&input, &req, &mut budget()).map_err(|e| format!("{e:?}"))?;
        assert_eq!(out.report.retained_glyphs, 3);
        assert!(table(&out.font, b"GSUB").is_empty());
    }
    Ok(())
}
#[test]
fn compact_metrics_and_pdf_literals() -> Result<()> {
    let data = sfnt(vec![]);
    let mut r = SubsetRequest::text("AB");
    r.unicode.insert(15, vec!['f', 'i']);
    let result = subset(&data, &r, &mut budget())?;
    assert_eq!(get(table(&result.font, b"hhea"), 34), 1);
    assert_eq!(table(&result.font, b"hmtx").len(), 10);
    assert_eq!(result.widths, "/W [0 3 500 ]");
    assert!(result.to_unicode.contains("<0003> <00660069>"));
    assert_eq!(
        result.descriptor,
        "/FontBBox [0 0 0 0] /Ascent 800 /Descent -200 /CapHeight 800 /ItalicAngle 0 /StemV 87"
    );
    Ok(())
}
#[test]
fn cmap_variations_and_astral() -> Result<()> {
    let mut cmap = words(&[0, 3, 0, 5, 0, 28, 3, 1, 0, 66, 3, 10, 0, 328]);
    cmap.extend(words(&[14, 0, 38, 0, 1]));
    cmap.extend([0, 254, 15]);
    cmap.extend(words(&[0, 21, 0, 29, 0, 1]));
    cmap.extend([0, 0, 65, 0]);
    cmap.extend(words(&[0, 1]));
    cmap.extend([0, 0, 66, 0, 9]);
    cmap.extend(words(&[0, 262, 0]));
    cmap.resize(328, 0);
    cmap[72 + 65] = 3;
    cmap[72 + 66] = 7;
    cmap.extend(words(&[
        12, 0, 0, 28, 0, 0, 0, 1, 1, 0xf600, 1, 0xf600, 0, 15,
    ]));
    let data = sfnt(vec![(*b"cmap", cmap)]);
    let r = SubsetRequest::text("AB\u{fe0f}😀");
    let result = subset(&data, &r, &mut budget())?;
    assert_eq!(result.old_to_new.get(&9), Some(&3));
    assert_eq!(result.new_to_unicode[&3], ['B', '\u{fe0f}']);
    assert_eq!(result.new_to_unicode[&4], ['😀']);
    let second = subset(&result.font, &r, &mut budget())?;
    assert_eq!(result.to_unicode, second.to_unicode);
    Ok(())
}
fn cff_index(items: &[&[u8]]) -> Vec<u8> {
    let mut b = words(&[items.len() as u16]);
    if items.is_empty() {
        return b;
    }
    b.extend([1, 1]);
    let mut pos = 1;
    for item in items {
        pos += item.len() as u8;
        b.push(pos)
    }
    for item in items {
        b.extend(*item)
    }
    b
}
fn cff(main: &[u8], globals: &[&[u8]]) -> Vec<u8> {
    cff_with(&[main], globals)
}
fn cff_with(programs: &[&[u8]], globals: &[&[u8]]) -> Vec<u8> {
    let mut b = vec![1, 0, 4, 1];
    b.extend(cff_index(&[b"Demo"]));
    let gl = cff_index(globals);
    let offset = b.len() + 7 + 2 + gl.len();
    b.extend(cff_index(&[&[139 + offset as u8, 17]]));
    b.extend([0, 0]);
    b.extend(gl);
    let mut chars = vec![&[14][..]; 16];
    chars[..programs.len()].copy_from_slice(programs);
    b.extend(cff_index(&chars));
    sfnt(vec![(*b"CFF ", b), (*b"maxp", words(&[0, 0x5000, 16]))])
}
#[test]
fn charstring_stack_and_calls() -> Result<()> {
    let req = SubsetRequest::default();
    for bad in [
        &[29, 14][..],
        &[10, 14],
        &[12, 10, 14],
        &[139; 49],
        &[139, 5, 14],
        &[32, 29, 14],
    ] {
        assert_eq!(
            subset(&cff(bad, &[]), &req, &mut budget()),
            Err(Error::Invalid)
        )
    }
    let main = [32, 29, 14];
    assert_eq!(
        subset(&cff(&main, &[&[32, 29, 11]]), &req, &mut budget()),
        Err(Error::Cycle)
    );
    let clean = subset(
        &cff(&main, &[&[33, 29, 11], &[139, 139, 21, 11], &[14]]),
        &req,
        &mut budget(),
    )?;
    assert_eq!(clean.report.pruned_global_subrs, 3);
    assert!(
        table(&clean.font, b"CFF ")
            .windows(4)
            .any(|x| x == [139, 139, 21, 14])
    );
    Ok(())
}
#[test]
fn repeated_subroutine_is_renumbered() -> Result<()> {
    let shape = [
        139, 139, 21, 140, 141, 142, 143, 144, 145, 146, 147, 148, 149, 150, 151, 5, 11,
    ];
    let old = [33, 29, 33, 29, 33, 29, 14];
    let out = subset(
        &cff(&old, &[&[11], &shape]),
        &SubsetRequest::default(),
        &mut budget(),
    )?;
    assert_eq!(out.report.pruned_global_subrs, 1);
    assert!(
        table(&out.font, b"CFF ")
            .windows(7)
            .any(|w| w == [32, 29, 32, 29, 32, 29, 14])
    );
    let again = subset(&out.font, &SubsetRequest::default(), &mut budget())?;
    assert_eq!(again.font, out.font);
    Ok(())
}
fn variable_font() -> Vec<u8> {
    let mut fvar = words(&[1, 0, 16, 2, 1, 20, 0, 8]);
    fvar.extend(b"wght");
    fvar.extend(words(&[0, 0, 0, 0, 1000, 0, 0, 256]));
    let avar = words(&[
        1, 0, 0, 1, 4, 0xc000, 0xc000, 0, 0, 8192, 12288, 16384, 16384,
    ]);
    let mut glyf = words(&[1, 0, 0, 100, 100, 2, 0]);
    glyf.extend([49, 55, 23, 50, 50, 100, 100, 0]);
    let mut loca = vec![0; 34];
    for i in 4..17 {
        set(&mut loca, i * 2, 11)
    }
    let mut gvar = words(&[1, 0, 1, 0, 0, 88, 16, 1, 0, 88]);
    let mut block = words(&[1, 10, 22, 0xa000, 16384]);
    block.extend([
        6, 5, 0, 2, 1, 1, 1, 1, 5, 10, 30, 251, 25, 0, 0, 5, 20, 40, 0, 0, 50, 236,
    ]);
    for i in 0..17 {
        gvar.extend((if i < 4 { 0 } else { block.len() as u32 }).to_be_bytes())
    }
    gvar.extend(block);
    let mut vhea = vec![0; 36];
    set(&mut vhea, 0, 1);
    set(&mut vhea, 34, 1);
    let mut vmtx = vec![0; 34];
    set(&mut vmtx, 0, 700);
    set(&mut vmtx, 8, 30);
    let mut os = vec![0; 96];
    set(&mut os, 68, 800);
    let mut store = words(&[1, 0, 12, 1, 0, 22, 1, 1, 0, 16384, 16384, 16, 0, 1, 0]);
    store.extend([25, 0, 0, 20]);
    store.resize(46, 0);
    let mut hvar = words(&[1, 0, 0, 20, 0, 0, 0, 0, 0, 0]);
    hvar.extend(&store);
    let mut mvar = words(&[1, 0, 0, 8, 1, 20]);
    mvar.extend(b"hasc");
    mvar.extend([0; 4]);
    mvar.extend(&store);
    sfnt(vec![
        (*b"fvar", fvar),
        (*b"avar", avar),
        (*b"gvar", gvar),
        (*b"glyf", glyf),
        (*b"loca", loca),
        (*b"vhea", vhea),
        (*b"vmtx", vmtx),
        (*b"OS/2", os),
        (*b"HVAR", hvar),
        (*b"MVAR", mvar),
    ])
}
#[test]
fn iup_phantoms_and_metric_stores() -> Result<()> {
    let data = variable_font();
    let mut req = SubsetRequest::text("A");
    req.variations.insert(*b"wght", 1000 << 16);
    let s = subset(&data, &req, &mut budget())?;
    assert_eq!(&table(&s.font, b"head")[36..44], words(&[10, 20, 130, 100]));
    assert_eq!(&table(&s.font, b"glyf")[17..23], [10, 60, 60, 20, 80, 60]);
    assert_eq!(table(&s.font, b"hmtx"), words(&[525, 0, 520, 15]));
    assert_eq!(table(&s.font, b"vmtx"), words(&[700, 0, 770, 80]));
    assert_eq!(get(table(&s.font, b"OS/2"), 68), 825);
    assert_eq!(get(table(&s.font, b"hhea"), 4), 825);
    req.variations.insert(*b"wght", 500 << 16);
    let s = subset(&data, &req, &mut budget())?;
    assert_eq!(get(table(&s.font, b"hmtx"), 4), 515);
    assert_eq!(get(table(&s.font, b"OS/2"), 68), 819);
    assert_eq!(&table(&s.font, b"head")[36..44], words(&[8, 15, 123, 100]));
    Ok(())
}
#[test]
fn fuzz_small_tables_and_tight_budgets() {
    let mut rng = 0x582ef123u32;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        rng as usize
    };
    for mut data in [
        variable_font(),
        cff(&[32, 29, 14], &[&[139, 139, 21, 11]]),
        sfnt(vec![(
            *b"GSUB",
            layout(&[(6, chain(3, true, 1)), (1, single())]),
        )]),
    ] {
        for _ in 0..1024 {
            let i = next() % data.len();
            let old = data[i];
            data[i] ^= (next() & 255) as u8;
            let mut f = Fuel::new(1 << 20, 100_000, 12);
            let _ = subset(&data, &SubsetRequest::text("AB"), &mut f);
            assert_eq!(f.depth(), 0);
            data[i] = old;
        }
    }
}
#[test]
fn explicit_ids_recover_cmap_text() -> Result<()> {
    let r = SubsetRequest {
        glyph_ids: [3, 7].into(),
        ..SubsetRequest::default()
    };
    for data in [
        sfnt(vec![]),
        sfnt(vec![(
            *b"cmap",
            words(&[0, 1, 3, 1, 0, 12, 6, 14, 0, 65, 2, 3, 7]),
        )]),
    ] {
        let s = subset(&data, &r, &mut budget())?;
        assert_eq!(s.new_to_unicode.get(&1), Some(&vec!['A']));
        assert_eq!(s.new_to_unicode.get(&2), Some(&vec!['B']));
        assert!(s.to_unicode.contains("<0001> <0002> <0041>"));
    }
    Ok(())
}
#[test]
fn sequential_context_operations_see_the_prior_substitution() -> Result<()> {
    let rule = words(&[3, 1, 2, 16, 0, 1, 0, 2, 1, 1, 3]);
    let follow = words(&[2, 8, 1, 15, 1, 1, 12]);
    let input = sfnt(vec![(
        *b"GSUB",
        layout(&[(5, rule), (1, single()), (1, follow)]),
    )]);
    let output = subset(&input, &SubsetRequest::text("A"), &mut budget())?;
    assert_eq!(output.old_to_new.get(&15), Some(&3));
    assert_eq!(shape(&input, "A").ok(), Some(vec![(15, 500)]));
    assert_eq!(shape(&output.font, "A").ok(), Some(vec![(3, 500)]));
    Ok(())
}
#[test]
fn endchar_component_closure() -> Result<()> {
    let source = cff(&[139, 139, 171, 172, 14], &[]);
    let s = subset(&source, &SubsetRequest::default(), &mut budget())?;
    assert_eq!(s.old_to_new.keys().copied().collect::<Vec<_>>(), [0, 1, 2]);
    Ok(())
}
fn positioned(kind: u16, sub: Vec<u8>) -> Vec<u8> {
    let mut t = layout(&[(kind, sub)]);
    t[32..36].copy_from_slice(b"kern");
    t
}
#[test]
fn mark_sets_classes_attachments_and_carets() -> weavon_script_shaper::Result<()> {
    let mut gd = words(&[1, 2, 0, 0, 0, 0, 0]);
    append(&mut gd, 4, &words(&[2, 2, 3, 3, 1, 7, 7, 3]));
    append(&mut gd, 6, &words(&[12, 1, 6, 2, 4, 9, 1, 1, 3]));
    append(&mut gd, 8, &words(&[14, 1, 6, 1, 4, 1, 200, 1, 1, 3]));
    append(&mut gd, 10, &words(&[2, 1, 7, 7, 9]));
    append(
        &mut gd,
        12,
        &words(&[1, 2, 0, 12, 0, 18, 1, 1, 12, 1, 1, 7]),
    );
    let data = sfnt(vec![(*b"GDEF", gd)]);
    let mut f = budget();
    let out = subset(&data, &SubsetRequest::text("AB"), &mut f)
        .map_err(|_| weavon_script_shaper::Error::Invalid)?;
    let a = Font::parse(&data, &mut f)?;
    let b = Font::parse(&out.font, &mut f)?;
    assert_eq!(b.glyph_class(2)?, 3);
    assert_eq!(b.mark_class(2)?, 1);
    assert!(b.mark_set(0, 2)?);
    assert_eq!(b.attachments(1, &mut f)?, [4, 9]);
    assert_eq!(b.carets(1, &mut f)?, a.carets(3, &mut f)?);
    Ok(())
}
#[test]
fn gpos_pair_cursive_and_mark_anchors() -> Result<()> {
    let mut class = words(&[2, 0, 4, 0, 0, 0, 4, 3]);
    class.extend(words(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 17]));
    append(&mut class, 2, &cov(3));
    append(&mut class, 8, &words(&[2, 1, 3, 3, 3]));
    append(&mut class, 10, &words(&[2, 1, 7, 7, 2]));
    let pair = words(&[1, 18, 4, 0, 1, 12, 1, 7, 17, 1, 1, 3]);
    for source in [pair, class] {
        let data = sfnt(vec![(*b"GPOS", positioned(2, source))]);
        let out = subset(&data, &SubsetRequest::text("AB"), &mut budget())?;
        assert_eq!(shape(&out.font, "AB").ok(), Some(vec![(1, 517), (2, 500)]));
    }
    for kind in 3..=6 {
        let mut s = if kind == 3 {
            words(&[1, 0, 2, 0, 14, 20, 0, 1, 23, 42, 1, 10, 30])
        } else {
            words(&[1, 0, 0, 1, 0, 0])
        };
        if kind == 3 {
            append(&mut s, 2, &words(&[1, 2, 3, 7]))
        } else {
            append(&mut s, 2, &cov(7));
            append(&mut s, 4, &cov(3));
            append(&mut s, 8, &words(&[1, 0, 6, 1, 10, 30]));
            if kind == 5 {
                append(&mut s, 10, &words(&[1, 4, 1, 4, 1, 23, 42]))
            } else {
                append(&mut s, 10, &words(&[1, 4, 1, 23, 42]))
            }
        }
        let data = sfnt(vec![(*b"GPOS", positioned(kind, s))]);
        let out = subset(&data, &SubsetRequest::text("AB"), &mut budget())?;
        let b = table(&out.font, b"GPOS");
        let list = &b[get(b, 8)..];
        let lookup = &list[get(list, 2)..];
        assert_eq!(get(lookup, 0), 9);
        let ext = &lookup[get(lookup, 6)..];
        assert_eq!(get(ext, 2), kind as usize);
        let sub = &ext[get(ext, 6)..];
        let coverage = &sub[get(sub, 2)..];
        if kind == 3 {
            assert_eq!(&coverage[..8], words(&[1, 2, 1, 2]))
        } else {
            assert_eq!(&coverage[..6], cov(2));
            let bases = &sub[get(sub, 10)..];
            let row = if kind == 5 {
                &bases[get(bases, 2)..]
            } else {
                bases
            };
            let offset = get(row, 2);
            assert_eq!(&row[offset..offset + 6], words(&[1, 23, 42]))
        }
    }
    Ok(())
}

#[test]
fn indirect_endchar_cycle_is_rejected() {
    let data = cff_with(
        &[
            &[139, 139, 171, 172, 14],
            &[139, 139, 172, 173, 14],
            &[139, 139, 171, 173, 14],
        ],
        &[],
    );
    let mut fuel = budget();
    assert!(matches!(
        subset(&data, &SubsetRequest::default(), &mut fuel),
        Err(Error::Cycle)
    ));
    assert_eq!(fuel.depth(), 0);
}

#[test]
fn mvar_rejects_unrepresentable_metrics() {
    let mut data = variable_font();
    let os = table(&data, b"OS/2");
    let offset = os.as_ptr() as usize - data.as_ptr() as usize;
    set(&mut data, offset + 68, 32760);
    let mut request = SubsetRequest::text("A");
    request.variations.insert(*b"wght", 1000 << 16);
    assert!(matches!(
        subset(&data, &request, &mut budget()),
        Err(Error::Limit)
    ));
}

#[test]
fn nested_context_records_follow_prior_outputs() -> Result<()> {
    let rule = words(&[3, 1, 2, 16, 0, 1, 0, 2, 1, 1, 3]);
    let follow = words(&[2, 8, 1, 15, 1, 1, 12]);
    let input = sfnt(vec![(
        *b"GSUB",
        layout(&[
            (5, rule),
            (6, chain(3, true, 3)),
            (1, follow),
            (1, single()),
        ]),
    )]);
    let output = subset(&input, &SubsetRequest::text("A"), &mut budget())?;
    assert_eq!(output.old_to_new.get(&15), Some(&3));
    assert_eq!(shape(&input, "A").ok(), Some(vec![(15, 500)]));
    assert_eq!(shape(&output.font, "A").ok(), Some(vec![(3, 500)]));
    Ok(())
}

#[test]
fn explicit_delta_maps_select_widths_and_bearings() -> Result<()> {
    let data = variable_font();
    let mut hvar = table(&data, b"HVAR").to_vec();
    let start = hvar.len() as u16;
    set(&mut hvar, 10, start);
    hvar.extend([0, 3, 0, 2, 3, 0]);
    set(&mut hvar, 14, start + 6);
    hvar.extend([1, 3, 0, 0, 0, 2, 1, 3]);
    let input = sfnt(vec![
        (*b"fvar", table(&data, b"fvar").to_vec()),
        (*b"HVAR", hvar),
    ]);
    let mut req = SubsetRequest::text("A");
    req.variations.insert(*b"wght", 1000 << 16);
    let out = subset(&input, &req, &mut budget())?;
    assert_eq!(table(&out.font, b"hmtx"), words(&[520, 0, 525, 20]));
    Ok(())
}

#[test]
fn composite_rotation_shared_points_and_intermediate_region() -> Result<()> {
    let data = variable_font();
    let mut glyphs = table(&data, b"glyf").to_vec();
    let mut loca = table(&data, b"loca").to_vec();
    glyphs.extend(words(&[
        65535,
        (-80i16) as u16,
        30,
        20,
        130,
        0x182,
        3,
        0x141e,
        0,
        16384,
        0xc000,
        0,
        2,
        0x1234,
    ]));
    for i in 8..17 {
        set(&mut loca, i * 2, (glyphs.len() / 2) as u16);
    }
    let mut gvar = words(&[1, 0, 1, 1, 0, 88, 16, 1, 0, 90]);
    let mut tuple = words(&[0x8001, 12, 4, 0x4000, 0, 16384]);
    tuple.extend([1, 0, 0, 0, 10, 0, 251]);
    for i in 0..17 {
        gvar.extend((if i < 8 { 0 } else { tuple.len() as u32 }).to_be_bytes())
    }
    gvar.extend(words(&[8192]));
    gvar.extend(tuple);
    let input = sfnt(vec![
        (*b"fvar", table(&data, b"fvar").to_vec()),
        (*b"gvar", gvar),
        (*b"glyf", glyphs),
        (*b"loca", loca),
    ]);
    for (weight, dx, dy) in [(500, 30u16, 25u16), (750, 25, 28)] {
        let mut req = SubsetRequest::text("B");
        req.variations.insert(*b"wght", weight << 16);
        let out = subset(&input, &req, &mut budget())?;
        let loc = table(&out.font, b"loca");
        let composite = &table(&out.font, b"glyf")[2 * get(loc, 4)..];
        assert_eq!(
            composite,
            words(&[
                65535,
                dx.wrapping_sub(100),
                dy,
                dx,
                dy + 100,
                0x82,
                1,
                dx * 256 + dy,
                0,
                16384,
                0xc000,
                0
            ])
        );
        assert_eq!(
            &table(&out.font, b"head")[36..44],
            words(&[dx.wrapping_sub(100), 0, 100, dy + 100])
        );
        assert_eq!(
            &table(&out.font, b"maxp")[4..],
            words(&[3, 3, 1, 3, 1, 1, 0, 0, 0, 0, 0, 0, 1, 1])
        );
        req.keep_hints = true;
        let retained = subset(&input, &req, &mut budget())?;
        let b = table(&retained.font, b"glyf");
        assert_eq!(&b[b.len() - 4..], words(&[2, 0x1234]));
        assert_eq!(get(table(&retained.font, b"maxp"), 26), 2);
    }
    Ok(())
}

#[test]
fn macintosh_roman_format_zero_maps_unicode() -> Result<()> {
    let mut cmap = words(&[0, 1, 1, 0, 0, 12, 0, 262, 0]);
    cmap.resize(274, 0);
    cmap[18 + 65] = 3;
    cmap[18 + 142] = 7;
    let input = sfnt(vec![(*b"cmap", cmap)]);
    let out = subset(&input, &SubsetRequest::text("Aé"), &mut budget())?;
    assert_eq!(out.new_to_unicode.get(&2), Some(&vec!['é']));
    let request = SubsetRequest {
        glyph_ids: [7].into(),
        ..Default::default()
    };
    let out = subset(&input, &request, &mut budget())?;
    assert_eq!(out.new_to_unicode.get(&1), Some(&vec!['é']));
    Ok(())
}

#[test]
fn global_calls_local_with_computed_operand() -> Result<()> {
    let mut cff = vec![1, 0, 4, 1];
    cff.extend(cff_index(&[b"Mixed"]));
    let globals = cff_index(&[&[32, 140, 12, 10, 10, 11]]);
    let body = [
        139, 139, 21, 140, 141, 142, 143, 144, 145, 146, 147, 148, 149, 150, 151, 5, 11,
    ];
    let local = cff_index(&[&[11], &body]);
    let main = [32, 29, 32, 29, 32, 29, 14];
    let mut chars = vec![&[14][..]; 16];
    chars[0] = &main;
    let p = cff.len() + 10 + 2 + globals.len();
    cff.extend(cff_index(&[&[
        139 + (p + 2 + local.len()) as u8,
        17,
        141,
        139 + p as u8,
        18,
    ]]));
    cff.extend([0, 0]);
    cff.extend(globals);
    cff.extend([141, 19]);
    cff.extend(local);
    cff.extend(cff_index(&chars));
    let source = sfnt(vec![(*b"CFF ", cff), (*b"maxp", words(&[0, 0x5000, 16]))]);
    let out = subset(&source, &SubsetRequest::default(), &mut budget())?;
    assert_eq!(out.report.pruned_global_subrs, 1);
    assert_eq!(out.report.pruned_local_subrs, 1);
    assert!(
        table(&out.font, b"CFF ")
            .windows(7)
            .any(|w| w == [32, 10, 32, 10, 32, 10, 14])
    );
    let again = subset(&out.font, &SubsetRequest::default(), &mut budget())?;
    assert_eq!(again.font, out.font);
    Ok(())
}
