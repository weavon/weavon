mod support;
use support::*;
use weavon_base::{BudgetError, Fuel, hash::Sha256};
use weavon_safe_output::{GrammarId::*, *};

fn positive(g: GrammarId, bytes: &[u8]) -> Vec<NestedAsset> {
    let plain = accept(g, bytes, &mut fuel()).unwrap();
    assert_eq!(plain, accept_recursive(g, bytes, &mut fuel()).unwrap());
    match plain {
        AcceptResult::Accepted {
            consumed_bytes,
            nested_assets,
        } => {
            assert_eq!(consumed_bytes, bytes.len() as u64);
            nested_assets.into_vec()
        }
        other => panic!("{g:?} rejected {other:?}"),
    }
}

fn negative(g: GrammarId, bytes: &[u8]) {
    for f in [accept, accept_recursive] {
        let mut budget = fuel();
        let result = f(g, bytes, &mut budget).unwrap();
        assert!(
            matches!(result,AcceptResult::Rejected{consumed_bytes,rejection_offset,..} if consumed_bytes==rejection_offset && consumed_bytes<=bytes.len() as u64),
            "{g:?} {result:?}"
        );
        assert_eq!(budget.depth(), 0);
    }
}

fn stuffed_jpeg() -> Vec<u8> {
    let mut out = vec![255, 216];
    let mut table = vec![0];
    table.extend([1; 64]);
    marker(&mut out, 219, &table);
    marker(&mut out, 192, &[8, 0, 1, 0, 1, 1, 1, 17, 0]);
    let mut dc = [0; 18];
    (dc[1], dc[17]) = (1, 11);
    marker(&mut out, 196, &dc);
    let mut ac = [0; 22];
    ac[0] = 16;
    ac[1..6].fill(1);
    ac[17..].copy_from_slice(&[1, 2, 3, 4, 0]);
    marker(&mut out, 196, &ac);
    marker(&mut out, 218, &[1, 1, 0, 0, 63, 0]);
    out.extend([127, 255, 0, 127, 255, 217]);
    out
}

#[test]
fn canonical_profiles_consume_every_byte() {
    for (g, b) in fixtures() {
        let spans = positive(g, &b);
        assert_eq!(
            spans.len(),
            match g {
                SafePdfV1 => 2,
                SafeDocxV1 => 1,
                _ => 0,
            }
        );
        for a in spans {
            let data = &b[a.offset as usize..(a.offset + a.len) as usize];
            assert_eq!(
                data,
                match a.grammar {
                    SafeImageV1 => jpeg(),
                    SafeFontV1 => sfnt(false, None, false),
                    _ => unreachable!(),
                }
            );
        }
    }
}

#[test]
fn descriptor_binds_exact_artifact() {
    for (g, k, pin) in [
        (
            SafePdfV1,
            "pdf",
            include_bytes!("../grammar/pdf.txt").as_slice(),
        ),
        (
            SafeDocxV1,
            "docx",
            include_bytes!("../grammar/docx.txt").as_slice(),
        ),
        (
            SafeXlsxV1,
            "xlsx",
            include_bytes!("../grammar/xlsx.txt").as_slice(),
        ),
        (
            SafePptxV1,
            "pptx",
            include_bytes!("../grammar/pptx.txt").as_slice(),
        ),
        (
            SafeImageV1,
            "image",
            include_bytes!("../grammar/image.txt").as_slice(),
        ),
        (
            SafeFontV1,
            "font",
            include_bytes!("../grammar/font.txt").as_slice(),
        ),
    ] {
        let d = descriptor(g);
        assert_eq!(d.id, g);
        assert_eq!(d.wire_name, format!("safe.{k}.v1"));
        assert_eq!(d.policy_id, format!("disarm.{k}.strict"));
        assert_eq!(d.grammar_sha256, Sha256::digest(pin));
    }
    assert_eq!(EXECUTABLE_LOC_CEILING, 3500);
}

#[test]
fn exact_budget() {
    for (g, b) in fixtures() {
        let mut f = fuel();
        let accepted = accept_recursive(g, &b, &mut f).unwrap();
        let steps = fuel().steps_left() - f.steps_left();
        let bytes = fuel().bytes_left() - f.bytes_left();
        assert!(bytes > 0 && steps > 0);
        for (mem, work, err) in [
            (bytes, steps - 1, BudgetError::StepsExhausted),
            (bytes - 1, steps, BudgetError::BytesExhausted),
            (0, 0, BudgetError::StepsExhausted),
        ] {
            let mut f = Fuel::new(mem, work, 32);
            assert_eq!(
                accept_recursive(g, &b, &mut f),
                Err(err),
                "{g:?} {mem} {work}"
            );
            assert_eq!(f.depth(), 0);
        }
        assert_eq!(
            accept_recursive(g, &b, &mut Fuel::new(bytes, steps, 32)),
            Ok(accepted)
        );
        assert_eq!(
            accept(g, &b, &mut Fuel::new(bytes, steps, 0)),
            Err(BudgetError::DepthExceeded)
        );
    }
}

fn at(bytes: &[u8], token: &[u8]) -> usize {
    bytes.windows(token.len()).position(|w| w == token).unwrap()
}

#[test]
fn pdf_headers_streams_and_trailer() {
    let mut b = pdf();
    for v in [b"1.4", b"1.5", b"1.6", b"1.7", b"2.0"] {
        b[5..8].copy_from_slice(v);
        positive(SafePdfV1, &b);
    }
    b.pop();
    positive(SafePdfV1, &b);
    b.extend(b"\r\n");
    positive(SafePdfV1, &b);
    for end in [b".".as_slice(), b"\n", b"1 0 obj\n<<>>\nendobj\n%%EOF"] {
        negative(SafePdfV1, &[b.as_slice(), end].concat());
    }
    let mut objs = objects(&jpeg(), &sfnt(false, None, false), false);
    negative(SafePdfV1, &pdf_with(&objs, "/Prev 0"));
    let mut wrong = pdf();
    let p = at(&wrong, b" 00000 n") - 1;
    wrong[p] = b'9';
    negative(SafePdfV1, &wrong);
    let mut wrong = pdf();
    let p = at(&wrong, b"startxref\n") + 10;
    wrong[p] = b'0';
    negative(SafePdfV1, &wrong);
    for info in [
        "/Length 1",
        "/Filter /LZWDecode",
        "/Filter [/FlateDecode]",
        "/Filter /DCTDecode",
    ] {
        objs[3] = pdf_stream(info, b"q Q");
        negative(SafePdfV1, &pdf_with(&objs, ""));
    }
    objs[3] = b"<< /Length 7 0 R >>\nstream\nq Q\nendstream".to_vec();
    negative(SafePdfV1, &pdf_with(&objs, ""));
    let mut bad = zlib(b"q Q");
    bad.push(0);
    objs[3] = pdf_stream("/Filter /FlateDecode", &bad);
    negative(SafePdfV1, &pdf_with(&objs, ""));
    for op in [
        b"/JS".as_slice(),
        b"BT (unterminated Tj ET",
        b"BI",
        b"Q",
        b"q",
        b"1 2 3 m",
    ] {
        objs[3] = pdf_stream("", op);
        negative(SafePdfV1, &pdf_with(&objs, ""));
    }
}

#[test]
fn closed_pdf_keys() {
    let mut objs = objects(&jpeg(), &sfnt(false, None, false), false);
    for key in "JS JavaScript OpenAction AA Launch URI GoToR GoToE SubmitForm ImportData ResetForm RichMedia 3D EmbeddedFile EmbeddedFiles Filespec EF XFA AcroForm Encrypt ObjStm XRef Sig Perms OCProperties Names Metadata Threads Sound Movie Rendition Prev Bogus".split_whitespace(){
        objs[0]=format!("<< /Type /Catalog /Pages 2 0 R /{key} 1 >>").into_bytes();
        negative(SafePdfV1,&pdf_with(&objs,""));
    }
    for value in [
        "/Type /Catalog /Type /Catalog /Pages 2 0 R",
        "/Type /Catalog /Pages 99 0 R",
        "/Type /Catalog /Pages 3 0 R",
    ] {
        objs[0] = format!("<< {value} >>").into_bytes();
        negative(SafePdfV1, &pdf_with(&objs, ""));
    }
}

#[test]
fn pdf_rechecks_compressed_fonts_and_raw_assets() {
    for compressed in [false, true] {
        let mut font = sfnt(false, None, false);
        let mut image = jpeg();
        let mut objs = objects(&image, &font, compressed);
        let spans = positive(SafePdfV1, &pdf_with(&objs, ""));
        assert_eq!(spans.len(), if compressed { 1 } else { 2 });
        font.push(0);
        objs = objects(&image, &font, compressed);
        negative(SafePdfV1, &pdf_with(&objs, ""));
        font.pop();
        image.pop();
        negative(
            SafePdfV1,
            &pdf_with(&objects(&image, &font, compressed), ""),
        );
        let otf = sfnt(true, None, false);
        let mut objs = objects(&jpeg(), &otf, compressed);
        replace(&mut objs[5], "/TrueType", "/Type1");
        replace(&mut objs[6], "FontFile2", "FontFile3");
        objs[7] = if compressed {
            pdf_stream("/Subtype /OpenType /Filter /FlateDecode", &zlib(&otf))
        } else {
            pdf_stream("/Subtype /OpenType", &otf)
        };
        positive(SafePdfV1, &pdf_with(&objs, ""));
    }
}

#[test]
fn png_checked_chunks_and_rows() {
    let stream = zlib(&[0, 20, 90, 240]);
    for tag in [
        b"tEXt", b"zTXt", b"iTXt", b"eXIf", b"eXIF", b"abcd", b"IHDR",
    ] {
        negative(SafeImageV1, &png_with(&stream, Some(tag), 0));
    }
    for raw in [vec![5, 0, 0, 0], vec![0; 3], vec![0; 5]] {
        negative(SafeImageV1, &png_with(&zlib(&raw), None, 0));
    }
    let mut damaged = png();
    damaged[32] ^= 1;
    negative(SafeImageV1, &damaged);
    negative(SafeImageV1, &png_with(&stream[..stream.len() - 1], None, 0));
    let mut trailing = stream.clone();
    trailing.push(0);
    negative(SafeImageV1, &png_with(&trailing, None, 0));
    positive(SafeImageV1, &png_with(&stream, None, 1));
    negative(SafeImageV1, &png_with(&stream, None, 2));
    let mut interlaced = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(
        &mut interlaced,
        b"IHDR",
        &[0, 0, 0, 8, 0, 0, 0, 8, 8, 0, 0, 0, 1],
    );
    chunk(&mut interlaced, b"IDAT", &zlib(&[0; 79]));
    chunk(&mut interlaced, b"IEND", &[]);
    positive(SafeImageV1, &interlaced);
}

#[test]
fn jpeg_markers_and_scan_boundaries() {
    let good = jpeg();
    for tag in [224, 225, 226, 239, 254, 193] {
        let mut out = good[..2].to_vec();
        marker(&mut out, tag, b"Exif\0\0XMP");
        out.extend(&good[2..]);
        negative(SafeImageV1, &out);
    }
    let end = good.len() - 3;
    for suffix in [
        vec![255, 217],
        vec![0, 255],
        vec![0, 255, 208, 1, 255, 217],
        vec![0, 255, 1, 255, 217],
    ] {
        negative(SafeImageV1, &[&good[..end], &suffix].concat());
    }
    negative(
        SafeImageV1,
        &[&good[..end], &[255, 0, 63, 255, 217]].concat(),
    );
    positive(SafeImageV1, &stuffed_jpeg());
    let mut progressive = good[..at(&good, &[255, 218])].to_vec();
    let p = at(&progressive, &[255, 192]);
    progressive[p + 1] = 194;
    marker(&mut progressive, 218, &[1, 1, 0, 0, 0, 0]);
    progressive.push(127);
    marker(&mut progressive, 218, &[1, 1, 0, 1, 63, 0]);
    progressive.extend([127, 255, 217]);
    positive(SafeImageV1, &progressive);
}

#[test]
fn font_table_directory_and_checksums() {
    for tag in [
        b"fpgm", b"prep", b"cvt ", b"SVG ", b"DSIG", b"CBDT", b"CBLC", b"sbix", b"COLR", b"CPAL",
        b"EBDT", b"EBLC", b"zzzz",
    ] {
        negative(SafeFontV1, &sfnt(false, Some(tag), false));
    }
    negative(SafeFontV1, &sfnt(false, None, true));
    let good = sfnt(false, None, false);
    let mut swapped = good.clone();
    swapped[12..44].rotate_left(16);
    negative(SafeFontV1, &swapped);
    for value in [124u32, 164, 161] {
        let mut b = good.clone();
        b[36..40].copy_from_slice(&value.to_be_bytes());
        negative(SafeFontV1, &b);
    }
    for i in [6, 8, 10, 16, 124, 180] {
        let mut b = good.clone();
        b[i] ^= 1;
        negative(SafeFontV1, &b);
    }
    let mut adjusted = good.clone();
    let off = u32::from_be_bytes(good[52..56].try_into().unwrap()) as usize;
    adjusted[off + 8] ^= 1;
    negative(SafeFontV1, &adjusted);
}

#[test]
fn canonical_zip_fields() {
    for g in [SafeDocxV1, SafeXlsxV1, SafePptxV1] {
        let members = parts(g);
        let good = zip(&members);
        let cd = at(&good, b"PK\x01\x02");
        for (i, bit) in [
            (6, 1),
            (6, 8),
            (8, 2),
            (14, 1),
            (18, 1),
            (22, 1),
            (28, 1),
            (cd + 10, 1),
            (cd + 16, 1),
            (cd + 20, 1),
            (cd + 24, 1),
            (cd + 30, 1),
            (cd + 32, 1),
            (cd + 42, 1),
            (cd + 46, 1),
            (good.len() - 2, 1),
        ] {
            let mut b = good.clone();
            b[i] ^= bit;
            negative(g, &b);
        }
        for missing in 0..=2 {
            let mut m = members.clone();
            m.remove(missing);
            negative(g, &zip(&m));
        }
        let mut duplicate = members.clone();
        duplicate.push(members[0].clone());
        negative(g, &zip(&duplicate));
        for name in [
            "",
            "../bad",
            "/root",
            "a//b",
            "x\\a",
            "word/media/\n.png",
            "word/vbaProject.bin",
            "xl/vbaProject.bin",
            "ppt/vbaProject.bin",
            "word/embeddings/x.dat",
            "word/activeX/x.xml",
            "customXml/item1.xml",
            "word/media/x.bmp",
            "unknown.xml",
        ] {
            let mut m = members.clone();
            m.push((name.to_owned(), vec![0], false));
            negative(g, &zip(&m));
        }
    }
}

#[test]
fn xml_is_closed() {
    for g in [SafeDocxV1, SafeXlsxV1, SafePptxV1] {
        for prefix in ["<!DOCTYPE x>", "<!ENTITY x 'x'>", "<?p x?>", "<!--data-->"] {
            let mut m = parts(g);
            m[2].1.splice(0..0, prefix.bytes());
            negative(g, &zip(&m));
        }
        for url in [
            "https://example.org",
            "http://example.org",
            "file://x",
            "ftp://x",
            "mailto:x",
            "../absent.xml",
        ] {
            let mut m = parts(g);
            m[1].1 = rels(&[("rId1", "officeDocument", url)]);
            negative(g, &zip(&m));
        }
        let mut m = parts(g);
        replace(&mut m[3].1, "Target=", r#"TargetMode="External" Target="#);
        negative(g, &zip(&m));
        let mut m = parts(g);
        replace(&mut m[2].1, NS, "urn:unknown");
        negative(g, &zip(&m));
        let mut m = parts(g);
        replace(&mut m[0].1, "main+xml", "macroEnabled.main+xml");
        negative(g, &zip(&m));
    }
    for tag in [
        "<w:instrText>DDE</w:instrText>",
        "<mc:AlternateContent/>",
        "<w:bad/>",
        "<w:oleObj/>",
        "<w:p xmlns:w=\"urn:other\"/>",
    ] {
        let mut m = parts(SafeDocxV1);
        replace(&mut m[2].1, "</w:body>", &format!("{tag}</w:body>"));
        negative(SafeDocxV1, &zip(&m));
    }
    for tag in [
        "<externalLink/>",
        "<f>1+2</f><v>4</v>",
        "<f>1*2</f>",
        "<f>HYPERLINK(A1)</f><v>6</v>",
        "<f>[book]Sheet!A1</f><v>6</v>",
    ] {
        let mut m = parts(SafeXlsxV1);
        replace(&mut m[4].1, "<f>2*3</f><v>6</v>", tag);
        negative(SafeXlsxV1, &zip(&m));
    }
    let mut m = parts(SafePptxV1);
    replace(&mut m[4].1, "<p:sp>", "<p:sp><p:oleObj/>");
    negative(SafePptxV1, &zip(&m));
}

#[test]
fn internal_relationship_cycle_and_dangling_ids() {
    let mut m = parts(SafeXlsxV1);
    m.push((
        "xl/worksheets/_rels/sheet1.xml.rels".into(),
        rels(&[("self", "worksheet", "sheet1.xml")]),
        false,
    ));
    negative(SafeXlsxV1, &zip(&m));
    let mut m = parts(SafePptxV1);
    replace(&mut m[2].1, "rId1", "rId2");
    negative(SafePptxV1, &zip(&m));
    let mut m = parts(SafeDocxV1);
    replace(&mut m[3].1, "rId2", "rId1");
    negative(SafeDocxV1, &zip(&m));
}

#[test]
fn stored_and_deflated_office_assets() {
    for compressed in [true, false] {
        let mut m = parts(SafeDocxV1);
        m[4].2 = compressed;
        m[5].2 = compressed;
        let good = zip(&m);
        let spans = positive(SafeDocxV1, &good);
        assert_eq!(spans.len(), if compressed { 0 } else { 2 });
        for (s, file) in spans.iter().zip(&m[4..]) {
            assert_eq!(
                &good[s.offset as usize..(s.offset + s.len) as usize],
                file.1
            );
        }
        for i in [4, 5] {
            let mut bad = m.clone();
            bad[i].1.push(0);
            negative(SafeDocxV1, &zip(&bad));
        }
        replace(&mut m[0].1, "one.png", "one.jpg");
        replace(&mut m[0].1, "image/png", "image/jpeg");
        replace(&mut m[3].1, "one.png", "one.jpg");
        m[4].0 = "word/media/one.jpg".into();
        m[4].1 = jpeg();
        positive(SafeDocxV1, &zip(&m));
    }
}

fn invariant(g: GrammarId, b: &[u8]) -> bool {
    let mut budget = fuel();
    let verdict = accept_recursive(g, b, &mut budget).unwrap();
    assert_eq!(budget.depth(), 0);
    match verdict {
        AcceptResult::Accepted {
            consumed_bytes,
            nested_assets,
        } => {
            assert_eq!(consumed_bytes, b.len() as u64);
            for span in nested_assets.iter() {
                assert!(span.offset.checked_add(span.len).unwrap() <= consumed_bytes);
            }
            true
        }
        AcceptResult::Rejected {
            consumed_bytes,
            rejection_offset,
            ..
        } => {
            assert_eq!(rejection_offset, consumed_bytes);
            assert!(consumed_bytes <= b.len() as u64);
            false
        }
    }
}

#[test]
fn exact_offsets_at_every_prefix_and_byte_substitution() {
    let mut totals = [0u64; 4];
    for (g, mut bytes) in fixtures() {
        for i in 0..bytes.len() {
            totals[0] += 1;
            if invariant(g, &bytes[..i]) {
                assert_eq!((g, i), (SafePdfV1, bytes.len() - 1));
            }
            let old = bytes[i];
            let limit = if cfg!(debug_assertions) { 1 } else { 255 };
            for mask in 1..=limit {
                bytes[i] = old ^ mask;
                totals[1] += 1;
                totals[2] += u64::from(invariant(g, &bytes));
            }
            bytes[i] = old;
            let mut one_less = bytes.clone();
            one_less.remove(i);
            invariant(g, &one_less);
            totals[3] += 1;
        }
        let length = bytes.len() as u64;
        bytes.push(0);
        assert!(
            matches!(accept(g,&bytes,&mut fuel()),Ok(AcceptResult::Rejected{consumed_bytes,rejection_offset,..}) if length==consumed_bytes && length==rejection_offset)
        );
    }
    println!(
        "prefixes={} substitutions={} accepted_substitutions={} deletions={}",
        totals[0], totals[1], totals[2], totals[3]
    );
}

#[test]
fn nested_depth_is_balanced() {
    let mut f = Fuel::new(1_000_000, 1_000_000, 2);
    assert_eq!(
        accept_recursive(SafePdfV1, &pdf(), &mut f),
        Err(BudgetError::DepthExceeded)
    );
    assert_eq!(f.depth(), 0);
    let mut f = Fuel::new(1_000_000, 1_000_000, 1);
    assert_eq!(
        accept_recursive(SafeDocxV1, &zip(&parts(SafeDocxV1)), &mut f),
        Err(BudgetError::DepthExceeded)
    );
    assert_eq!(f.depth(), 0);
}

#[test]
fn binding_pdf_resource_names() {
    let mut o = objects(&jpeg(), &sfnt(false, None, false), false);
    o[3] = pdf_stream("", b"q /Im2 Do Q");
    negative(SafePdfV1, &pdf_with(&o, ""));
}

#[test]
fn binding_pdf_image_dimensions() {
    let mut o = objects(&jpeg(), &sfnt(false, None, false), false);
    let x = at(&o[4], b"/Width 1") + 7;
    o[4][x] = b'2';
    negative(SafePdfV1, &pdf_with(&o, ""));
}

#[test]
fn binding_xlsx_formula_to_one_cell_value() {
    let mut m = parts(SafeXlsxV1);
    replace(&mut m[4].1, "<v>6</v>", "<v>6</v><v>7</v>");
    negative(SafeXlsxV1, &zip(&m));
}

#[test]
fn binding_cff_charstring_end() {
    let mut otto = sfnt(true, None, false);
    let end = at(&otto, &[0, 1, 1, 1, 2, 14]) + 5;
    otto[end] = 0;
    let sum = u32::from_be_bytes(otto[16..20].try_into().unwrap());
    let change = 14 << (8 * (3 - end % 4));
    otto[16..20].copy_from_slice(&sum.wrapping_sub(change).to_be_bytes());
    let head = at(&otto, b"head");
    let adj = u32::from_be_bytes(otto[head + 8..head + 12].try_into().unwrap()) as usize + 8;
    let old = u32::from_be_bytes(otto[adj..adj + 4].try_into().unwrap());
    otto[adj..adj + 4].copy_from_slice(&old.wrapping_add(change * 2).to_be_bytes());
    negative(SafeFontV1, &otto);
}

#[test]
fn deflate_member_must_end_exactly() {
    let mut m = parts(SafeDocxV1);
    m.swap(4, 5);
    let mut b = zip(&m);
    let cd = at(&b, b"PK\x01\x02");
    let last = b.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
    let start = u32::from_le_bytes(b[last + 42..last + 46].try_into().unwrap()) as usize;
    let end = b.len();
    for field in [start + 18, last + 20, end - 6] {
        let old = u32::from_le_bytes(b[field..field + 4].try_into().unwrap());
        b[field..field + 4].copy_from_slice(&(old + 1).to_le_bytes());
    }
    b.insert(cd, 0);
    negative(SafeDocxV1, &b);
}

#[test]
fn known_crc_and_pinned_grammar_names() {
    assert_eq!(crc(b"123456789"), 0xcbf43926);
    for (g, b) in fixtures() {
        let other = match g {
            SafeDocxV1 => SafePptxV1,
            SafePptxV1 => SafeXlsxV1,
            _ => SafeDocxV1,
        };
        negative(other, &b);
    }
}
