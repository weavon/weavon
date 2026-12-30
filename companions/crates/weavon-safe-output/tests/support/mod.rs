use weavon_base::{
    Fuel,
    deflate::{Encoding, encode_raw, encode_zlib},
};
use weavon_safe_output::GrammarId::{self, *};

pub fn fuel() -> Fuel {
    Fuel::new(16_000_000, 64_000_000, 32)
}

pub fn zlib(data: &[u8]) -> Vec<u8> {
    encode_zlib(data, Encoding::Stored, &mut fuel()).unwrap()
}

pub fn crc(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for b in data {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb88320 } else { 0 };
        }
    }
    !crc
}

pub fn chunk(out: &mut Vec<u8>, tag: &[u8], bytes: &[u8]) {
    out.extend((bytes.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend(tag);
    out.extend(bytes);
    out.extend(crc(&out[start..]).to_be_bytes());
}

pub fn png_with(idat: &[u8], extra: Option<&[u8]>, interlace: u8) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(
        &mut out,
        b"IHDR",
        &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, interlace],
    );
    if let Some(tag) = extra {
        chunk(&mut out, tag, b"hello");
    }
    let (a, b) = idat.split_at(idat.len() / 2);
    chunk(&mut out, b"IDAT", a);
    chunk(&mut out, b"IDAT", b);
    chunk(&mut out, b"IEND", &[]);
    out
}

pub fn png() -> Vec<u8> {
    png_with(&zlib(&[0, 20, 90, 240]), None, 0)
}

pub fn marker(out: &mut Vec<u8>, tag: u8, payload: &[u8]) {
    out.extend([255, tag]);
    out.extend(((payload.len() + 2) as u16).to_be_bytes());
    out.extend(payload);
}

pub fn jpeg() -> Vec<u8> {
    let mut out = vec![255, 216];
    marker(&mut out, 224, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
    let mut table = vec![0];
    table.extend([1; 64]);
    marker(&mut out, 219, &table);
    marker(&mut out, 192, &[8, 0, 1, 0, 1, 1, 1, 17, 0]);
    for class in [0, 16] {
        let mut codes = [0; 18];
        codes[0] = class;
        codes[1] = 1;
        marker(&mut out, 196, &codes);
    }
    marker(&mut out, 218, &[1, 1, 0, 0, 63, 0]);
    out.extend([63, 255, 217]);
    out
}

fn sum(bytes: &[u8]) -> u32 {
    bytes
        .chunks(4)
        .map(|chunk| {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            u32::from_be_bytes(word)
        })
        .fold(0, u32::wrapping_add)
}

pub fn sfnt(otto: bool, extra: Option<&[u8; 4]>, hints: bool) -> Vec<u8> {
    font_tables(otto, extra, hints, false)
}

pub fn cff2() -> Vec<u8> {
    font_tables(true, None, false, true)
}

fn font_tables(otto: bool, extra: Option<&[u8; 4]>, hints: bool, v2: bool) -> Vec<u8> {
    let mut head = vec![0; 54];
    head[..4].copy_from_slice(&65536u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5f0f3cf5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    let mut hhea = vec![0; 36];
    hhea[1] = 1;
    hhea[35] = 1;
    let mut maxp = vec![0; if otto { 6 } else { 32 }];
    if otto {
        maxp[2] = 80;
    } else {
        maxp[1] = 1;
    }
    maxp[5] = 1;
    let cmap = vec![
        0, 0, 0, 1, 0, 3, 0, 1, 0, 0, 0, 12, 0, 4, 0, 24, 0, 0, 0, 2, 0, 2, 0, 0, 0, 0, 255, 255,
        0, 0, 255, 255, 0, 1, 0, 0,
    ];
    let mut tables = vec![
        (b"head", head),
        (b"hhea", hhea),
        (b"maxp", maxp),
        (b"hmtx", vec![1, 244, 0, 0]),
        (b"cmap", cmap),
    ];
    if v2 {
        tables.push((
            b"CFF2",
            vec![
                2, 0, 5, 0, 5, 163, 17, 153, 12, 36, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 4, 139, 163, 18,
                0, 0, 0, 1, 1, 1, 1,
            ],
        ));
    } else if otto {
        tables.push((
            b"CFF ",
            vec![
                1, 0, 4, 1, 0, 1, 1, 1, 2, b'A', 0, 1, 1, 1, 3, 160, 17, 0, 0, 0, 0, 0, 1, 1, 1, 2,
                14,
            ],
        ));
    } else {
        let mut glyph = vec![0; 12];
        if hints {
            glyph[11] = 1;
            glyph.extend([0, 0]);
        }
        tables.push((b"loca", vec![0, 0, 0, (glyph.len() / 2) as u8]));
        tables.push((b"glyf", glyph));
    }
    if let Some(tag) = extra {
        tables.push((tag, vec![0; 4]));
    }
    tables.sort_by_key(|t| t.0);
    let n = tables.len() as u16;
    let level = n.ilog2() as u16;
    let range = 16u16 << level;
    let mut out = if otto {
        b"OTTO".to_vec()
    } else {
        vec![0, 1, 0, 0]
    };
    for v in [n, range, level, n * 16 - range] {
        out.extend(v.to_be_bytes());
    }
    let mut body = vec![];
    let mut adj = 0;
    for (tag, bytes) in tables {
        let offset = 12 + n as usize * 16 + body.len();
        if tag == b"head" {
            adj = offset + 8;
        }
        out.extend(tag);
        out.extend(sum(&bytes).to_be_bytes());
        out.extend((offset as u32).to_be_bytes());
        out.extend((bytes.len() as u32).to_be_bytes());
        body.extend(bytes);
        while !body.len().is_multiple_of(4) {
            body.push(0);
        }
    }
    out.extend(body);
    let fix = 0xb1b0afbau32.wrapping_sub(sum(&out));
    out[adj..adj + 4].copy_from_slice(&fix.to_be_bytes());
    out
}

pub fn pdf_stream(info: &str, bytes: &[u8]) -> Vec<u8> {
    let mut obj = format!("<< /Length {} {info} >>\nstream\n", bytes.len()).into_bytes();
    obj.extend(bytes);
    obj.extend(b"\nendstream");
    obj
}

pub fn objects(image: &[u8], font: &[u8], compressed: bool) -> Vec<Vec<u8>> {
    let contents = zlib(b"q /Im1 Do Q BT /F1 10 Tf (Do not pay.) Tj ET");
    let mut info = format!("/Length1 {}", font.len());
    let encoded;
    let bytes = if compressed {
        info.push_str(" /Filter /FlateDecode");
        encoded = zlib(font);
        &encoded
    } else {
        font
    };
    vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 72] /Resources << /Font << /F1 6 0 R >> /XObject << /Im1 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        pdf_stream("/Filter /FlateDecode",&contents),
        pdf_stream("/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /Filter /DCTDecode",image),
        b"<< /Type /Font /Subtype /TrueType /BaseFont /A /FirstChar 32 /LastChar 33 /Widths [500 500] /FontDescriptor 7 0 R >>".to_vec(),
        b"<< /Type /FontDescriptor /FontName /A /Flags 32 /FontBBox [0 0 1000 1000] /ItalicAngle 0 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 /FontFile2 8 0 R >>".to_vec(),
        pdf_stream(&info,bytes),
    ]
}

pub fn pdf_with(objects: &[Vec<u8>], trailer: &str) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n%\xe1\xe2\xe3\xe4\n".to_vec();
    let mut offsets = vec![];
    for (i, obj) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend(obj);
        out.extend(b"\nendobj\n");
    }
    let start = out.len();
    let size = objects.len() + 1;
    out.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes());
    for off in offsets {
        out.extend(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend(
        format!("trailer\n<< /Size {size} /Root 1 0 R {trailer} >>\nstartxref\n{start}\n%%EOF\n")
            .as_bytes(),
    );
    out
}

pub fn pdf() -> Vec<u8> {
    pdf_with(&objects(&jpeg(), &sfnt(false, None, false), false), "")
}

pub type Member = (String, Vec<u8>, bool);

pub fn zip(parts: &[Member]) -> Vec<u8> {
    let mut out = vec![];
    let mut central = vec![];
    for (name, bytes, compressed) in parts {
        let start = out.len() as u32;
        let body = if *compressed {
            encode_raw(bytes, Encoding::Fixed, &mut fuel()).unwrap()
        } else {
            bytes.clone()
        };
        let mut header = vec![];
        for n in [20u16, 0, if *compressed { 8 } else { 0 }, 0, 33] {
            header.extend(n.to_le_bytes());
        }
        for n in [crc(bytes), body.len() as u32, bytes.len() as u32] {
            header.extend(n.to_le_bytes());
        }
        header.extend((name.len() as u16).to_le_bytes());
        header.extend([0, 0]);
        out.extend(b"PK\x03\x04");
        out.extend(&header);
        out.extend(name.as_bytes());
        out.extend(body);
        central.extend(b"PK\x01\x02\x14\0");
        central.extend(header);
        central.extend([0; 10]);
        central.extend(start.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let start = out.len() as u32;
    let len = central.len() as u32;
    out.extend(central);
    out.extend(b"PK\x05\x06\0\0\0\0");
    for _ in 0..2 {
        out.extend((parts.len() as u16).to_le_bytes());
    }
    out.extend(len.to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0, 0]);
    out
}

pub const NS: &str = "http://schemas.openxmlformats.org";
pub const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub const MIME: &str = "application/vnd.openxmlformats-officedocument";

pub fn rels(items: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut xml = format!(r#"<Relationships xmlns="{NS}/package/2006/relationships">"#);
    for (id, kind, target) in items {
        xml.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{R}/{kind}" Target="{target}"/>"#
        ));
    }
    xml.push_str("</Relationships>");
    xml.into_bytes()
}

pub const PICTURE: &str = r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="9525" cy="9525"/><wp:docPr id="1" name="Picture 1"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="1" name="Picture 1"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId1"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="9525" cy="9525"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;

const FRAME: &str =
    r#"<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>"#;
const SHAPE: &str =
    r#"<p:nvSpPr><p:cNvPr id="2" name="Title 1"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/>"#;

pub fn parts(g: GrammarId) -> Vec<Member> {
    let (dir,main,kind,xml,sub,subkind,relationship,payload)=match g {
        SafeDocxV1=>("word","document","wordprocessingml.document.main",format!(r#"<w:document xmlns:w="{NS}/wordprocessingml/2006/main" xmlns:r="{R}" xmlns:wp="{NS}/drawingml/2006/wordprocessingDrawing" xmlns:a="{NS}/drawingml/2006/main" xmlns:pic="{NS}/drawingml/2006/picture"><w:body><w:p><w:r><w:t>Do not pay.</w:t></w:r></w:p>{PICTURE}</w:body></w:document>"#),"media/one.png","image/png","image",png()),
        SafeXlsxV1=>("xl","workbook","spreadsheetml.sheet.main",format!(r#"<workbook xmlns="{NS}/spreadsheetml/2006/main" xmlns:r="{R}"><sheets><sheet name="A" sheetId="1" r:id="rId1"/></sheets></workbook>"#),"worksheets/sheet1.xml","spreadsheetml.worksheet","worksheet",format!(r#"<worksheet xmlns="{NS}/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><f>2*3</f><v>6</v></c></row></sheetData></worksheet>"#).into_bytes()),
        SafePptxV1=>("ppt","presentation","presentationml.presentation.main",format!(r#"<p:presentation xmlns:p="{NS}/presentationml/2006/main" xmlns:r="{R}"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#),"slides/slide1.xml","presentationml.slide","slide",format!(r#"<p:sld xmlns:p="{NS}/presentationml/2006/main" xmlns:a="{NS}/drawingml/2006/main"><p:cSld><p:spTree>{FRAME}<p:sp>{SHAPE}<p:txBody><a:bodyPr/><a:p><a:r><a:t>Do not pay.</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#).into_bytes()),
        _=>unreachable!(),
    };
    let root = format!("{dir}/{main}.xml");
    let second = if subkind == "image/png" {
        subkind.to_owned()
    } else {
        format!("{MIME}.{subkind}+xml")
    };
    let types = format!(
        r#"<?xml version="1.0"?><Types xmlns="{NS}/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/{root}" ContentType="{MIME}.{kind}+xml"/><Override PartName="/{dir}/{sub}" ContentType="{second}"/></Types>"#
    );
    let mut files = vec![
        ("[Content_Types].xml".into(), types.into_bytes(), false),
        (
            "_rels/.rels".into(),
            rels(&[("root", "officeDocument", &root)]),
            true,
        ),
        (root, xml.into_bytes(), true),
        (
            format!("{dir}/_rels/{main}.xml.rels"),
            rels(&[("rId1", relationship, sub)]),
            false,
        ),
        (format!("{dir}/{sub}"), payload, true),
    ];
    if g == SafeDocxV1 {
        replace(
            &mut files[0].1,
            "</Types>",
            &format!(
                r#"<Default Extension="ttf" ContentType="font/ttf"/><Override PartName="/word/fontTable.xml" ContentType="{MIME}.wordprocessingml.fontTable+xml"/></Types>"#
            ),
        );
        files[3].1 = rels(&[
            ("rId1", "image", sub),
            ("rId2", "fontTable", "fontTable.xml"),
        ]);
        files.push((
            "word/fonts/main.ttf".into(),
            sfnt(false, None, false),
            false,
        ));
        let table = format!(
            r#"<w:fonts xmlns:w="{NS}/wordprocessingml/2006/main" xmlns:r="{R}"><w:font w:name="A"><w:embedRegular r:id="rId1"/></w:font></w:fonts>"#
        );
        files.push(("word/fontTable.xml".into(), table.into_bytes(), true));
        files.push((
            "word/_rels/fontTable.xml.rels".into(),
            rels(&[("rId1", "font", "fonts/main.ttf")]),
            true,
        ));
    }
    files
}

pub fn replace(bytes: &mut Vec<u8>, from: &str, to: &str) {
    let s = std::str::from_utf8(bytes).unwrap();
    assert!(s.contains(from));
    *bytes = s.replace(from, to).into_bytes();
}

pub fn fixtures() -> Vec<(GrammarId, Vec<u8>)> {
    vec![
        (SafePdfV1, pdf()),
        (SafeDocxV1, zip(&parts(SafeDocxV1))),
        (SafeXlsxV1, zip(&parts(SafeXlsxV1))),
        (SafePptxV1, zip(&parts(SafePptxV1))),
        (SafeImageV1, png()),
        (SafeImageV1, jpeg()),
        (SafeFontV1, sfnt(false, None, false)),
        (SafeFontV1, sfnt(true, None, false)),
        (SafeFontV1, cff2()),
    ]
}
