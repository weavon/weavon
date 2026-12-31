use weavon_base::{Fuel, hash::Sha256};
use weavon_office_io::zip;
use weavon_office_merge::*;
use weavon_opc_kernel::opc::Package;

pub const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
pub const X: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
pub const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub const DOC: &str = "word/document.xml";
pub const BOOK: &str = "xl/workbook.xml";
pub const SHEET: &str = "xl/worksheets/sheet1.xml";
pub fn fuel() -> Fuel {
    Fuel::new(1_500_000_000, usize::MAX / 2, 128)
}
pub fn word(body: &str) -> Result<Vec<u8>> {
    let xml = format!(
        r#"<w:document xmlns:w="{W}" xmlns:r="{REL}" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"><w:body>{body}</w:body></w:document>"#
    );
    let mut p = Package::new();
    let f = &mut fuel();
    p.put_part(
        DOC,
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
        xml.as_bytes(),
        &mut weavon_office_io::session(f),
    )?;
    p.add_relationship(
        None,
        &format!("{REL}/officeDocument"),
        DOC,
        false,
        &mut weavon_office_io::session(f),
    )?;
    p.put_part(
        "word/media/pixel.png",
        "image/png",
        b"unchanged binary payload",
        &mut weavon_office_io::session(f),
    )?;
    Ok(p.write_bytes(&mut weavon_office_io::session(f))?)
}
pub fn p(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}
pub fn row(y: u32, body: &str) -> String {
    format!(r#"<row r="{y}">{body}</row>"#)
}
pub fn cell(addr: &str, value: &str) -> String {
    format!(r#"<c r="{addr}"><v>{value}</v></c>"#)
}
pub fn formula(addr: &str, expr: &str) -> String {
    format!(r#"<c r="{addr}"><f>{expr}</f><v>9999</v></c>"#)
}
pub fn book(tabs: &[(&str, &str, &str)], names: &str) -> Result<Vec<u8>> {
    let f = &mut fuel();
    let mut p = Package::new();
    let ty = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
    p.put_part(
        BOOK,
        ty,
        format!(r#"<workbook xmlns="{X}"/>"#).as_bytes(),
        &mut weavon_office_io::session(f),
    )?;
    p.add_relationship(
        None,
        &format!("{REL}/officeDocument"),
        BOOK,
        false,
        &mut weavon_office_io::session(f),
    )?;
    let mut sheets = String::new();
    for (i, (name, path, rows)) in tabs.iter().enumerate() {
        let xml = format!(r#"<worksheet xmlns="{X}"><sheetData>{rows}</sheetData></worksheet>"#);
        p.put_part(
            path,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml",
            xml.as_bytes(),
            &mut weavon_office_io::session(f),
        )?;
        let rid = p.add_relationship(
            Some(BOOK),
            &format!("{REL}/worksheet"),
            &format!("/{path}"),
            false,
            &mut weavon_office_io::session(f),
        )?;
        sheets.push_str(&format!(
            r#"<sheet name="{name}" sheetId="{}" r:id="{rid}"/>"#,
            i + 1
        ));
    }
    let xml = format!(
        r#"<workbook xmlns="{X}" xmlns:r="{REL}"><sheets>{sheets}</sheets><definedNames>{names}</definedNames></workbook>"#
    );
    p.put_part(BOOK, ty, xml.as_bytes(), &mut weavon_office_io::session(f))?;
    Ok(p.write_bytes(&mut weavon_office_io::session(f))?)
}
pub fn sheet(rows: &str) -> Result<Vec<u8>> {
    book(&[("Data", SHEET, rows)], "")
}
pub fn part(bytes: &[u8], name: &str) -> Result<String> {
    let f = &mut fuel();
    let part = zip::Index::open(bytes, f)?
        .read(name, f)?
        .ok_or(Error::InvalidOffice)?;
    String::from_utf8(part).map_err(|_| Error::InvalidOffice)
}
pub fn noise() -> Result<Merge> {
    let base = word(&(p("Alpha") + &p("Beta")))?;
    let ours=word(&(r#"<w:p w:rsidR="00000011"><w:r><w:rPr/><w:t>Al</w:t></w:r><w:proofErr w:type="spellStart"/><w:r><w:t>pha</w:t></w:r></w:p>"#.to_owned()+&p("Right")))?;
    let theirs = word(&(p("Left") + &p("Beta")))?;
    merge(&base, &ours, &theirs)
}
pub fn twins() -> Result<Merge> {
    let base = word(&(p("Sig") + &p("Sig") + &p("Old")))?;
    let ours = word(&(p("New") + &p("Sig") + &p("Sig")))?;
    let theirs = word(&(p("Sig") + &p("Edited") + &p("Old")))?;
    merge(&base, &ours, &theirs)
}
pub fn shifted() -> Result<Merge> {
    let base = sheet(&(row(1, &cell("A1", "10")) + &row(2, &cell("A2", "20"))))?;
    let ours = sheet(
        &(row(1, &cell("A1", "5")) + &row(2, &cell("A2", "10")) + &row(3, &cell("A3", "20"))),
    )?;
    let theirs = sheet(
        &(row(1, &(cell("A1", "10") + &formula("B1", "SUM(A1:$A$2)")))
            + &row(2, &cell("A2", "20"))),
    )?;
    merge(&base, &ours, &theirs)
}
pub fn renamed() -> Result<Merge> {
    let base = sheet(&row(1, &cell("A1", "7")))?;
    let ours = book(
        &[(
            "FY 27",
            "xl/worksheets/sheet2.xml",
            &row(1, &cell("A1", "7")),
        )],
        "",
    )?;
    let theirs = sheet(&row(1, &(cell("A1", "13") + &formula("B1", "Data!A1*2"))))?;
    merge(&base, &ours, &theirs)
}
pub fn pasted() -> Result<Merge> {
    let base = sheet(&row(1, &cell("A1", "10")))?;
    let ours = sheet(&row(1, &cell("A1", "12")))?;
    let theirs = sheet(&row(1, &(cell("A1", "10") + &cell("B1", "10"))))?;
    merge(&base, &ours, &theirs)
}
pub fn resolutions() -> Result<(Vec<u8>, Options)> {
    let base = word(&(p("Heading") + &p("Caption")))?;
    let id = |kind, token: &str| StableIdentity {
        kind,
        id: token.into(),
        part_path: Some(DOC.into()),
    };
    let p1 = id("docx_paragraph", "p1");
    let p2 = id("docx_paragraph", "p2");
    let ops = [
        StructuralOp::SetRole {
            target_id: p1.clone(),
            role: "heading_1".into(),
            previous_role: Some("paragraph".into()),
        },
        StructuralOp::SetAltText {
            target_id: id("docx_drawing", "plot"),
            alt_text: "Sales rose by five units.".into(),
            language_tag: "en-US".into(),
        },
        StructuralOp::SetReadingOrder {
            container_id: id("pdf_struct_elem", "section"),
            ordered_ids: vec![p1, p2.clone()],
        },
        StructuralOp::SetTableScope {
            table_id: id("docx_table", "t1"),
            cell_id: id("pdf_struct_elem", "c1"),
            scope: "column".into(),
            header_ids: vec![],
        },
        StructuralOp::MarkArtifact {
            target_id: p2,
            artifact_subtype: "footer".into(),
        },
    ];
    let mut options = Options::default();
    for (i, op) in ops.into_iter().enumerate() {
        options.resolutions.push(StructuralResolution {
            resolution_id: format!("sr_op_{i}"),
            authority: Authority::SourceInherited,
            source_id: "source.docx".into(),
            digest: Sha256::digest(&base),
            page: 1,
            block: Some(1),
            rule: "office.source_structure".into(),
            quote_excerpt: "Heading".into(),
            op,
        });
    }
    Ok((base, options))
}
pub fn fixtures() -> Result<Vec<(&'static str, Merge)>> {
    let (base, ops) = resolutions()?;
    let docs = vec![
        ("docx-noise", noise()?),
        ("xlsx-shift", shifted()?),
        ("xlsx-rename", renamed()?),
        ("docx-twins", twins()?),
        ("xlsx-copy", pasted()?),
        ("resolution", merge_with(&base, &base, &base, &ops)?),
    ];
    for (name, m) in &docs {
        let good = !matches!(*name, "docx-twins" | "xlsx-copy");
        if good != m.output.is_some() {
            eprintln!("{name} {}", m.report.canonical_json());
            return Err(Error::InvalidOffice);
        }
        if let Some(bytes) = &m.output {
            let _ = part(
                bytes,
                if m.report.format == OfficeFormat::Docx {
                    DOC
                } else {
                    SHEET
                },
            )?;
        }
    }
    Ok(docs)
}
