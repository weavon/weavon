#![cfg(target_os = "macos")]
use std::{fs, path::Path};
use weavon_font_subset::*;
use weavon_script_shaper::{Corner, Font, Options};
fn budget() -> Fuel {
    Fuel::new(256 << 20, 100_000_000, 32)
}
fn read(name: &str) -> Vec<u8> {
    fs::read(Path::new("/System/Library/Fonts").join(name)).unwrap_or_default()
}
fn u(d: &[u8], p: usize) -> usize {
    u16::from_be_bytes([d[p], d[p + 1]]) as usize
}
fn w(d: &[u8], p: usize) -> usize {
    u(d, p) * 65536 + u(d, p + 2)
}
fn table<'a>(d: &'a [u8], k: &Tag) -> &'a [u8] {
    for j in 0..u(d, 4) {
        let p = 12 + 16 * j;
        if &d[p..p + 4] == k {
            let a = w(d, p + 8);
            return &d[a..a + w(d, p + 12)];
        }
    }
    &[]
}
#[test]
fn default_instances_shape_identically() -> std::result::Result<(), String> {
    for (name, text) in [
        ("Supplemental/Arial.ttf", "AV office Åé العربية שלום"),
        ("Supplemental/Georgia.ttf", "WA fi fl Å"),
        ("Supplemental/STIXTwoMath.otf", "AV fi √(𝑥) = ∑"),
        ("NewYork.ttf", "AV To office é"),
        ("SFNS.ttf", "AV To office é"),
        ("SFHebrew.ttf", "שָׁלוֹם"),
    ] {
        let bytes = read(name);
        assert!(!bytes.is_empty(), "{name}");
        let mut fuel = budget();
        let output = subset(&bytes, &SubsetRequest::text(text), &mut fuel)
            .map_err(|e| format!("{name} {e:?}"))?;
        let run = |d: &[u8], fuel: &mut Fuel| {
            Font::parse(d, fuel)
                .and_then(|f| f.shape(text, &Options::default(), fuel))
                .map_err(|e| format!("{name} {e:?}"))
        };
        let mut expected = run(&bytes, &mut fuel)?;
        let got = run(&output.font, &mut fuel)?;
        for g in &mut expected.glyphs {
            g.id = output.old_to_new[&g.id]
        }
        assert_eq!(expected.clusters, got.clusters, "{name}");
        assert_eq!(expected.glyphs.len(), got.glyphs.len(), "{name}");
        for (a, b) in expected.glyphs.iter().zip(got.glyphs) {
            assert_eq!(a, &b, "{name}")
        }
    }
    Ok(())
}
#[test]
fn math_closure_preserves_variants_assembly_and_kerns() -> std::result::Result<(), String> {
    let bytes = read("Supplemental/STIXTwoMath.otf");
    let mut f = budget();
    let s =
        subset(&bytes, &SubsetRequest::text("√∫()𝑥⟨⟩→"), &mut f).map_err(|e| format!("{e:?}"))?;
    let check = || -> weavon_script_shaper::Result<()> {
        let mut fuel = budget();
        let original = Font::parse(&bytes, &mut fuel)?;
        let rebuilt = Font::parse(&s.font, &mut fuel)?;
        let a = original.math(&mut fuel)?;
        let b = rebuilt.math(&mut fuel)?;
        assert_eq!(a.constants(), b.constants());
        let mut assemblies = 0;
        for (&old, &new) in &s.old_to_new {
            assert_eq!(a.info(old)?, b.info(new)?);
            for corner in [
                Corner::TopLeft,
                Corner::TopRight,
                Corner::BottomRight,
                Corner::BottomLeft,
            ] {
                for height in [0, 200, 750] {
                    assert_eq!(a.kern(old, corner, height)?, b.kern(new, corner, height)?)
                }
            }
            for vert in [false, true] {
                let mut want = a.construction(old, vert, &mut fuel)?;
                for item in &mut want.variants {
                    item.glyph = s.old_to_new[&item.glyph]
                }
                for part in &mut want.parts {
                    part.glyph = s.old_to_new[&part.glyph];
                    assemblies += 1
                }
                assert_eq!(want, b.construction(new, vert, &mut fuel)?)
            }
        }
        assert!(assemblies > 0);
        Ok(())
    };
    check().map_err(|e| format!("{e:?}"))
}
#[test]
fn deterministic_profiles_and_checksum() -> Result<()> {
    let bytes = read("Supplemental/Arial.ttf");
    let mut req = SubsetRequest::text("AV é ñ السلام");
    req.keep_names = true;
    req.keep_hints = true;
    let full = subset(&bytes, &req, &mut budget())?;
    let again = subset(&bytes, &req, &mut budget())?;
    assert_eq!(full, again);
    assert_eq!(full.old_to_new[&0], 0);
    assert_eq!(w(table(&full.font, b"post"), 0), 0x20000);
    assert_eq!(u(table(&full.font, b"head"), 50), 0);
    for tag in [b"cvt ", b"fpgm", b"prep", b"GSUB", b"GPOS"] {
        assert!(!table(&full.font, tag).is_empty(), "{tag:?}")
    }
    req.profile = SubsetProfile::PdfCompact;
    let pdf = subset(&bytes, &req, &mut budget())?;
    assert!(pdf.font.len() < full.font.len());
    assert_eq!(w(table(&pdf.font, b"post"), 0), 0x30000);
    for tag in [b"cvt ", b"fpgm", b"prep", b"GSUB", b"GPOS", b"GDEF"] {
        assert!(table(&pdf.font, tag).is_empty())
    }
    assert!(pdf.descriptor.contains("/FontBBox"));
    assert!(pdf.widths.starts_with("/W ["));
    let sum = pdf
        .font
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_be_bytes(*c))
        .fold(0, u32::wrapping_add);
    assert_eq!(sum, 0xb1b0afba);
    Ok(())
}
#[test]
fn full_glyph_set_uses_long_loca() -> Result<()> {
    let bytes = read("Supplemental/Georgia.ttf");
    let n = u(table(&bytes, b"maxp"), 4) as u16;
    let request = SubsetRequest {
        glyph_ids: (0..n).collect(),
        ..SubsetRequest::default()
    };
    let s = subset(&bytes, &request, &mut budget())?;
    assert_eq!(u(table(&s.font, b"head"), 50), 1);
    assert_eq!(table(&s.font, b"loca").len(), 4 * (usize::from(n) + 1));
    Ok(())
}
#[test]
fn variation_bounds_and_negative_controls() -> Result<()> {
    let bytes = read("SFNS.ttf");
    let mut req = SubsetRequest::text("WéA");
    req.variations.insert(*b"wght", 700 << 16);
    req.variations.insert(*b"opsz", 14 << 16);
    req.variations.insert(*b"wdth", 125 << 16);
    let out = subset(&bytes, &req, &mut budget())?;
    assert_eq!(out.report.coordinates[b"opsz"], 17 << 16);
    assert_eq!(u(table(&out.font, b"OS/2"), 4), 700);
    assert_eq!(u(table(&out.font, b"OS/2"), 6), 7);
    for tag in [b"fvar", b"gvar", b"avar", b"HVAR", b"MVAR"] {
        assert!(table(&out.font, tag).is_empty())
    }
    let mut bad = bytes.clone();
    let v = table(&bytes, b"gvar");
    let index = v.as_ptr() as usize - bytes.as_ptr() as usize + w(v, 16);
    bad[index..index + 2].copy_from_slice(&[255, 255]);
    assert!(subset(&bad, &req, &mut budget()).is_err());
    assert_eq!(
        subset(&bytes, &req, &mut Fuel::new(1, 1_000_000, 8)),
        Err(Error::Budget(BudgetError::BytesExhausted))
    );
    assert_eq!(
        subset(&bytes, &req, &mut Fuel::new(1 << 24, 1, 8)),
        Err(Error::Budget(BudgetError::StepsExhausted))
    );
    assert_eq!(
        subset(&bytes, &req, &mut Fuel::new(1 << 26, 10_000_000, 0)),
        Err(Error::Budget(BudgetError::DepthExceeded))
    );
    Ok(())
}
#[test]
fn invalid_tables_truncations_and_cycles() -> weavon_script_shaper::Result<()> {
    let mut bytes = read("Supplemental/Arial.ttf");
    let req = SubsetRequest::text("é");
    let mut state = 7u32;
    for _ in 0..1024 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let n = state as usize % bytes.len();
        assert!(subset(&bytes[..n], &req, &mut budget()).is_err())
    }
    let g = Font::parse(&bytes, &mut budget())?.glyph('é')?;
    let loca = table(&bytes, b"loca");
    let offset = w(loca, 4 * g as usize);
    let glyf = table(&bytes, b"glyf");
    assert_eq!(u(glyf, offset), 65535);
    let p = glyf.as_ptr() as usize - bytes.as_ptr() as usize + offset + 12;
    bytes[p..p + 2].copy_from_slice(&g.to_be_bytes());
    let mut fuel = budget();
    assert_eq!(subset(&bytes, &req, &mut fuel), Err(Error::Cycle));
    assert_eq!(fuel.depth(), 0);
    bytes[20..24].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(subset(&bytes, &req, &mut budget()), Err(Error::Invalid));
    Ok(())
}
#[test]
fn ttc_offsets_use_the_collection_origin() -> Result<()> {
    let input = read("Supplemental/ITFDevanagari.ttc");
    let mut req = SubsetRequest::text("क्षि हिन्दी नमस्ते कर्म");
    for face in 0..w(&input, 8) {
        req.face_index = face as u32;
        let s = subset(&input, &req, &mut budget())?;
        assert!(s.report.retained_glyphs > 10);
        assert!(s.report.tables.contains_key(b"CFF "));
    }
    req.face_index = w(&input, 8) as u32;
    assert_eq!(subset(&input, &req, &mut budget()), Err(Error::Invalid));
    Ok(())
}
