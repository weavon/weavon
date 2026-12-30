#![forbid(unsafe_code)]
use weavon_base::{Fuel, hash::Sha256};
use weavon_office_io::zip;
use weavon_office_merge::{ConflictReason::*, *};
use weavon_opc_kernel::opc::Package;
use weavon_xlsx_calc_core::CellPos;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const X: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const DOC: &str = "word/document.xml";
const BOOK: &str = "xl/workbook.xml";
const SHEET: &str = "xl/worksheets/sheet1.xml";

fn fuel() -> Fuel {
    Fuel::new(1_500_000_000, usize::MAX / 2, 128)
}
fn p(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}
fn row(y: u32, body: &str) -> String {
    format!(r#"<row r="{y}">{body}</row>"#)
}
fn cell(addr: &str, value: &str) -> String {
    format!(r#"<c r="{addr}"><v>{value}</v></c>"#)
}
fn formula(addr: &str, expr: &str) -> String {
    format!(r#"<c r="{addr}"><f>{expr}</f><v>0</v></c>"#)
}
fn word(body: &str) -> Result<Vec<u8>> {
    let xml = format!(
        r#"<w:document xmlns:w="{W}" xmlns:r="{REL}" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"><w:body>{body}</w:body></w:document>"#
    );
    let mut pkg = Package::new();
    let f = &mut fuel();
    pkg.put_part(
        DOC,
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
        xml.as_bytes(),
        &mut weavon_office_io::session(f),
    )?;
    pkg.add_relationship(
        None,
        &format!("{REL}/officeDocument"),
        DOC,
        false,
        &mut weavon_office_io::session(f),
    )?;
    Ok(pkg.write_bytes(&mut weavon_office_io::session(f))?)
}
fn book(tabs: &[(&str, &str, &str)]) -> Result<Vec<u8>> {
    let f = &mut fuel();
    let mut pkg = Package::new();
    let ty = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
    pkg.put_part(
        BOOK,
        ty,
        format!(r#"<workbook xmlns="{X}"/>"#).as_bytes(),
        &mut weavon_office_io::session(f),
    )?;
    pkg.add_relationship(
        None,
        &format!("{REL}/officeDocument"),
        BOOK,
        false,
        &mut weavon_office_io::session(f),
    )?;
    let mut sheets = String::new();
    for (i, (name, path, rows)) in tabs.iter().enumerate() {
        let xml = format!(r#"<worksheet xmlns="{X}"><sheetData>{rows}</sheetData></worksheet>"#);
        pkg.put_part(
            path,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml",
            xml.as_bytes(),
            &mut weavon_office_io::session(f),
        )?;
        let rid = pkg.add_relationship(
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
    let xml =
        format!(r#"<workbook xmlns="{X}" xmlns:r="{REL}"><sheets>{sheets}</sheets></workbook>"#);
    pkg.put_part(BOOK, ty, xml.as_bytes(), &mut weavon_office_io::session(f))?;
    Ok(pkg.write_bytes(&mut weavon_office_io::session(f))?)
}
fn sheet(rows: &str) -> Result<Vec<u8>> {
    book(&[("Data", SHEET, rows)])
}
fn part(bytes: &[u8], name: &str) -> Result<String> {
    let f = &mut fuel();
    let p = zip::Index::open(bytes, f)?
        .read(name, f)?
        .ok_or(Error::InvalidOffice)?;
    String::from_utf8(p).map_err(|_| Error::InvalidOffice)
}
fn with_part(bytes: &[u8], path: &str, ty: &str, data: &str) -> Result<Vec<u8>> {
    let f = &mut fuel();
    let mut pkg = Package::open(bytes, &mut weavon_office_io::session(f))?;
    pkg.put_part(path, ty, data.as_bytes(), &mut weavon_office_io::session(f))?;
    Ok(pkg.write_bytes(&mut weavon_office_io::session(f))?)
}
fn with_rel_part(
    bytes: &[u8],
    src: &str,
    rel_type: &str,
    target: &str,
    path: &str,
    ty: &str,
    data: &str,
) -> Result<Vec<u8>> {
    let f = &mut fuel();
    let mut pkg = Package::open(bytes, &mut weavon_office_io::session(f))?;
    pkg.put_part(path, ty, data.as_bytes(), &mut weavon_office_io::session(f))?;
    pkg.add_relationship(
        Some(src),
        rel_type,
        target,
        false,
        &mut weavon_office_io::session(f),
    )?;
    Ok(pkg.write_bytes(&mut weavon_office_io::session(f))?)
}

#[test]
fn mf01a_static_copy_under_two_branch_shifts_silently_publishes_stale_copy() -> Result<()> {
    let base = sheet(
        &(row(1, &cell("A1", "1"))
            + &row(2, &cell("A2", "2"))
            + &row(3, &cell("A3", "3"))
            + &row(4, &cell("A4", "4"))
            + &row(5, &cell("A5", "100"))
            + &row(6, &cell("A6", "6"))),
    )?;
    let ours = sheet(
        &(row(1, &(cell("A1", "999") + &cell("B1", "100")))
            + &row(2, &cell("A2", "1"))
            + &row(3, &cell("A3", "2"))
            + &row(4, &cell("A4", "3"))
            + &row(5, &cell("A5", "4"))
            + &row(6, &cell("A6", "100"))
            + &row(7, &cell("A7", "6"))),
    )?;
    let theirs = sheet(
        &(row(1, &cell("A1", "1"))
            + &row(2, &cell("A2", "2"))
            + &row(3, &cell("A3", "3"))
            + &row(4, &cell("A4", "4"))
            + &row(5, &cell("A5", "100"))
            + &row(6, &cell("A6", "200"))
            + &row(7, &cell("A7", "6"))),
    )?;
    let opts = Options {
        copy_log_complete: true,
        copies: vec![StaticCopy {
            side: Side::Ours,
            source: Address {
                sheet_id: 1,
                cell: CellPos::new(4, 0),
            },
            destination: Address {
                sheet_id: 1,
                cell: CellPos::new(0, 1),
            },
        }],
        shifts: vec![
            Shift {
                side: Side::Ours,
                sheet_id: 1,
                axis: Axis::Row,
                first: 1,
                count: 1,
            },
            Shift {
                side: Side::Theirs,
                sheet_id: 1,
                axis: Axis::Row,
                first: 5,
                count: 1,
            },
        ],
        ..Options::default()
    };
    let m = merge_with(&base, &ours, &theirs, &opts)?;
    assert!(
        m.output.is_none()
            && m.report
                .conflicts
                .iter()
                .any(|c| c.reason == StaticCopyMutated),
        "stale copy of mutated base!A5 (now A6=200) must refuse with StaticCopyMutated, got clean output"
    );
    Ok(())
}

#[test]
fn mf01b_static_copy_under_two_branch_shifts_false_conflict_on_unmutated_source() -> Result<()> {
    let base = sheet(
        &(row(1, &cell("A1", "1"))
            + &row(2, &cell("A2", "2"))
            + &row(3, &cell("A3", "3"))
            + &row(4, &cell("A4", "4"))
            + &row(5, &cell("A5", "100"))
            + &row(6, &cell("A6", "6"))),
    )?;
    let ours = sheet(
        &(row(1, &(cell("A1", "999") + &cell("B1", "100")))
            + &row(2, &cell("A2", "1"))
            + &row(3, &cell("A3", "2"))
            + &row(4, &cell("A4", "3"))
            + &row(5, &cell("A5", "4"))
            + &row(6, &cell("A6", "100"))
            + &row(7, &cell("A7", "6"))),
    )?;
    let theirs = sheet(
        &(row(1, &cell("A1", "1"))
            + &row(2, &cell("A2", "2"))
            + &row(3, &cell("A3", "3"))
            + &row(4, &cell("A4", "4"))
            + &row(5, &cell("A5", "777"))
            + &row(6, &cell("A6", "100"))
            + &row(7, &cell("A7", "6"))),
    )?;
    let opts = Options {
        copy_log_complete: true,
        copies: vec![StaticCopy {
            side: Side::Ours,
            source: Address {
                sheet_id: 1,
                cell: CellPos::new(4, 0),
            },
            destination: Address {
                sheet_id: 1,
                cell: CellPos::new(0, 1),
            },
        }],
        shifts: vec![
            Shift {
                side: Side::Ours,
                sheet_id: 1,
                axis: Axis::Row,
                first: 1,
                count: 1,
            },
            Shift {
                side: Side::Theirs,
                sheet_id: 1,
                axis: Axis::Row,
                first: 5,
                count: 1,
            },
        ],
        ..Options::default()
    };
    let m = merge_with(&base, &ours, &theirs, &opts)?;
    assert!(
        m.output.is_some(),
        "unmutated base!A5 (shifted to A6=100) must merge cleanly, got {:?}",
        m.report.conflicts
    );
    Ok(())
}

#[test]
fn mf01c_heuristic_static_copy_misses_mutated_shifted_source() -> Result<()> {
    let base = sheet(
        &(row(1, &cell("A1", "10")) + &row(2, &cell("A2", "10")) + &row(3, &cell("A3", "30"))),
    )?;
    let ours = sheet(
        &(row(1, &cell("A1", "10"))
            + &row(2, &cell("A2", "99"))
            + &row(3, &cell("A3", "10"))
            + &row(4, &cell("A4", "30"))),
    )?;
    let theirs = sheet(
        &(row(1, &cell("A1", "10"))
            + &row(2, &cell("A2", "10"))
            + &row(3, &(cell("A3", "30") + &cell("B3", "10")))),
    )?;
    let opts = Options {
        shifts: vec![Shift {
            side: Side::Ours,
            sheet_id: 1,
            axis: Axis::Row,
            first: 1,
            count: 1,
        }],
        ..Options::default()
    };
    let m = merge_with(&base, &ours, &theirs, &opts)?;
    assert_eq!(
        m.report.conflicts.first().map(|c| c.reason),
        Some(StaticCopyMutated)
    );
    assert!(
        m.output.is_none(),
        "mutated shifted source base!A1 (now A2=99) must conflict with paste B3=10"
    );
    Ok(())
}

#[test]
fn mf02_deleting_entire_formula_range_flips_endpoints() -> Result<()> {
    let base = sheet(
        &(row(1, &cell("A1", "100"))
            + &row(2, &cell("A2", "10"))
            + &row(3, &cell("A3", "20"))
            + &row(4, &cell("A4", "30"))),
    )?;
    let ours = sheet(&(row(1, &cell("A1", "100")) + &row(2, &cell("A2", "30"))))?;
    let theirs = sheet(
        &(row(1, &(cell("A1", "100") + &formula("B1", "SUM(A2:A3)")))
            + &row(2, &cell("A2", "10"))
            + &row(3, &cell("A3", "20"))
            + &row(4, &cell("A4", "30"))),
    )?;
    let m = merge(&base, &ours, &theirs)?;
    assert_eq!(
        m.report.conflicts.first().map(|c| c.reason),
        Some(DeletedTarget)
    );
    assert!(
        m.output.is_none(),
        "deleting all rows of SUM(A2:A3) must refuse, got {:?}",
        m.output.as_deref().and_then(|b| part(b, SHEET).ok())
    );
    Ok(())
}

#[test]
fn mf03a_whole_row_formula_reference_not_shifted() -> Result<()> {
    let make = |rows: &str, expr: &str| {
        book(&[
            ("Data", SHEET, rows),
            (
                "Sum",
                "xl/worksheets/sheet2.xml",
                &row(1, &formula("A1", expr)),
            ),
        ])
    };
    let old = row(1, &cell("A1", "10")) + &row(2, &cell("A2", "20")) + &row(3, &cell("A3", "30"));
    let ins = row(1, &cell("A1", "100"))
        + &row(2, &cell("A2", "10"))
        + &row(3, &cell("A3", "20"))
        + &row(4, &cell("A4", "30"));
    let m = merge(
        &make(&old, "Data!A1")?,
        &make(&ins, "Data!A2")?,
        &make(&old, "SUM(Data!1:2)")?,
    )?;
    assert!(m.output.is_some(), "{:?}", m.report.conflicts);
    let bytes = m.output.as_deref().ok_or(Error::InvalidOffice)?;
    let xml = part(bytes, "xl/worksheets/sheet2.xml")?;
    assert!(
        xml.contains("SUM(Data!2:3)</f><v>30</v>"),
        "expected SUM(Data!2:3)=30, got {xml}"
    );
    Ok(())
}

#[test]
fn mf03b_whole_column_formula_reference_not_shifted() -> Result<()> {
    let make = |rows: &str, expr: &str| {
        book(&[
            ("Data", SHEET, rows),
            (
                "Sum",
                "xl/worksheets/sheet2.xml",
                &row(1, &formula("A1", expr)),
            ),
        ])
    };
    let old = row(
        1,
        &(cell("A1", "10") + &cell("B1", "20") + &cell("C1", "30")),
    );
    let ins = row(
        1,
        &(cell("A1", "100") + &cell("B1", "10") + &cell("C1", "20") + &cell("D1", "30")),
    );
    let m = merge(
        &make(&old, "Data!A1")?,
        &make(&ins, "Data!B1")?,
        &make(&old, "SUM(Data!A:B)")?,
    )?;
    assert!(m.output.is_some(), "{:?}", m.report.conflicts);
    let bytes = m.output.as_deref().ok_or(Error::InvalidOffice)?;
    let xml = part(bytes, "xl/worksheets/sheet2.xml")?;
    assert!(
        xml.contains("SUM(Data!B:C)</f><v>30</v>"),
        "expected SUM(Data!B:C)=30, got {xml}"
    );
    Ok(())
}

#[test]
fn mf04a_shared_formula_si_collision_corrupts_follower() -> Result<()> {
    let base = sheet(&(row(1, &cell("A1", "10")) + &row(2, &cell("A2", "20"))))?;
    let ours = sheet(
        &(row(
            1,
            &(cell("A1", "10")
                + r#"<c r="B1"><f t="shared" ref="B1:B2" si="0">A1+1</f><v>11</v></c>"#),
        ) + &row(
            2,
            &(cell("A2", "20") + r#"<c r="B2"><f t="shared" si="0"/><v>21</v></c>"#),
        )),
    )?;
    let theirs = sheet(
        &(row(
            1,
            &(cell("A1", "10")
                + r#"<c r="C1"><f t="shared" ref="C1:C2" si="0">A1*10</f><v>100</v></c>"#),
        ) + &row(
            2,
            &(cell("A2", "20") + r#"<c r="C2"><f t="shared" si="0"/><v>200</v></c>"#),
        )),
    )?;
    let m = merge(&base, &ours, &theirs)?;
    assert!(m.output.is_some(), "{:?}", m.report.conflicts);
    let bytes = m.output.as_deref().ok_or(Error::InvalidOffice)?;
    let xml = part(bytes, SHEET)?;
    assert_eq!(xml.matches(r#"si="0""#).count(), 2, "{xml}");
    assert_eq!(xml.matches(r#"si="1""#).count(), 2, "{xml}");
    assert!(xml.contains("<v>200</v>"), "{xml}");
    assert!(
        xml.contains(r#"<c r="B2"><f t="shared""#) && xml.contains("<v>21</v>"),
        "B2 follower corrupted by colliding si=0: {xml}"
    );
    let shifted = sheet(
        &(row(1, &cell("A1", "5")) + &row(2, &cell("A2", "10")) + &row(3, &cell("A3", "20"))),
    )?;
    let m = merge(&base, &shifted, &ours)?;
    let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, SHEET)?;
    assert!(
        xml.contains(r#"ref="B2:B3""#) && xml.contains("<v>21</v>"),
        "{xml}"
    );
    Ok(())
}

#[test]
fn mf04b_array_formula_ref_attribute_not_shifted() -> Result<()> {
    let base = sheet(
        &(row(
            1,
            &(cell("A1", "10") + r#"<c r="B1"><f t="array" ref="B1">A1*2</f><v>20</v></c>"#),
        ) + &row(2, &cell("A2", "20"))),
    )?;
    let ours = sheet(
        &(row(1, &cell("A1", "5"))
            + &row(
                2,
                &(cell("A2", "10") + r#"<c r="B2"><f t="array" ref="B2">A2*2</f><v>20</v></c>"#),
            )
            + &row(3, &cell("A3", "20"))),
    )?;
    let theirs = sheet(
        &(row(
            1,
            &(cell("A1", "10") + r#"<c r="B1"><f t="array" ref="B1">A1*2</f><v>20</v></c>"#),
        ) + &row(
            2,
            &(cell("A2", "20") + r#"<c r="C2"><f t="array" ref="C2">A2+5</f><v>25</v></c>"#),
        )),
    )?;
    let m = merge(&base, &ours, &theirs)?;
    assert!(m.output.is_some(), "{:?}", m.report.conflicts);
    let bytes = m.output.as_deref().ok_or(Error::InvalidOffice)?;
    let xml = part(bytes, SHEET)?;
    assert!(
        xml.contains(r#"ref="C3""#),
        "array formula on C3 kept stale ref=\"C2\": {xml}"
    );
    Ok(())
}

#[test]
fn mf05_inferred_shift_hallucinates_insert_and_erases_conflict() -> Result<()> {
    let base = sheet(
        &(row(1, &cell("A1", "10")) + &row(2, &cell("A2", "20")) + &row(3, &cell("A3", "30"))),
    )?;
    let ours = sheet(
        &(row(1, &cell("A1", "10"))
            + &row(2, &cell("A2", "20"))
            + &row(3, &cell("A3", "99"))
            + &row(4, &cell("A4", "30"))),
    )?;
    let theirs = sheet(
        &(row(1, &cell("A1", "10")) + &row(2, &cell("A2", "20")) + &row(3, &cell("A3", "50"))),
    )?;
    let m = merge(&base, &ours, &theirs)?;
    assert_eq!(
        m.report.conflicts.first().map(|c| c.reason),
        Some(OrderDivergence)
    );
    assert!(
        m.output.is_none(),
        "concurrent A3=99 vs A3=50 must conflict instead of hallucinating row insert: {:?}",
        m.output.as_deref().and_then(|b| part(b, SHEET).ok())
    );
    Ok(())
}

#[test]
fn mf06_formula_lexer_shifts_function_name_before_space_paren() -> Result<()> {
    let base = sheet(&(row(1, &cell("A1", "100")) + &row(2, &cell("A2", "1000"))))?;
    let ours = sheet(
        &(row(1, &cell("A1", "10")) + &row(2, &cell("A2", "100")) + &row(3, &cell("A3", "1000"))),
    )?;
    let theirs = sheet(
        &(row(1, &(cell("A1", "100") + &formula("B1", "LOG10 (A1)")))
            + &row(2, &cell("A2", "1000"))),
    )?;
    let m = merge(&base, &ours, &theirs)?;
    let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, SHEET)?;
    assert!(
        xml.contains("LOG10 (A2)</f><v>2</v>"),
        "function LOG10 corrupted to LOG11: {xml}"
    );
    let second = sheet(
        &(row(1, &(cell("A1", "100") + &formula("B1", "ATAN2 (A1,0)")))
            + &row(2, &cell("A2", "1000"))),
    )?;
    let m = merge(&base, &ours, &second)?;
    let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, SHEET)?;
    assert!(xml.contains("ATAN2 (A2,0)</f><v>0</v>"), "{xml}");
    Ok(())
}

#[test]
fn mf07a_rfc9_invalid_identical_both_sides_change_mismatch() -> Result<()> {
    let base = sheet(&row(1, &(cell("A1", "10") + &cell("B1", "0"))))?;
    let ours = sheet(&row(1, &(cell("A1", "20") + &cell("B1", "10"))))?;
    let theirs = sheet(&row(1, &(cell("A1", "10") + &cell("B1", "10"))))?;
    let m = merge(&base, &ours, &theirs)?;
    assert_eq!(m.report.dispositions.len(), 3);
    assert!(
        m.report
            .dispositions
            .iter()
            .any(|d| d.stable_id.id == "xlsx_cell:B1"
                && d.change == "static_copy"
                && matches!(d.disposition, Disposition::Conflicted(_)))
    );
    for d in &m.report.dispositions {
        if let Disposition::Preserved { identical_with } = &d.disposition {
            let other = m
                .report
                .dispositions
                .iter()
                .find(|x| &x.edit_id == identical_with)
                .ok_or(Error::InvalidOffice)?;
            assert_eq!(
                d.change, other.change,
                "RFC 9 violation: identical_both_sides {} ({}) != {} ({})",
                d.edit_id, d.change, other.edit_id, other.change
            );
        }
    }
    Ok(())
}

#[test]
fn mf07b_rfc9_invalid_cross_namespace_kind_in_docx_report() -> Result<()> {
    let base = word(r#"<w:p w14:paraId="00000001"><w:r><w:t>Hi</w:t></w:r></w:p>"#)?;
    let ours = word(
        r#"<w:p w14:paraId="00000001"><w:r><w:t>Hi</w:t></w:r></w:p><x:sheet xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main" sheetId="1"/>"#,
    )?;
    let m = merge(&base, &ours, &base)?;
    assert_eq!(m.report.dispositions.len(), 1);
    assert_eq!(m.report.dispositions[0].stable_id.kind, "package_part");
    for d in &m.report.dispositions {
        assert!(
            d.stable_id.kind.starts_with("docx_") || d.stable_id.kind == "package_part",
            "RFC 9 violation: docx report emitted non-docx kind {:?}",
            d.stable_id.kind
        );
    }
    Ok(())
}

#[test]
fn mf08a_docx_swapped_footnote_refs_in_paragraph_silently_dropped() -> Result<()> {
    for kind in ["footnote", "endnote"] {
        let notes = format!(
            r#"<w:{kind}s xmlns:w="{W}"><w:{kind} w:id="1">{}</w:{kind}><w:{kind} w:id="2">{}</w:{kind}></w:{kind}s>"#,
            p("First"),
            p("Second")
        );
        let make = |a: u32, b: u32| -> Result<Vec<u8>> {
            let doc = word(&format!(
                r#"<w:p w14:paraId="00000001"><w:r><w:t>A</w:t></w:r><w:r><w:{kind}Reference w:id="{a}"/></w:r><w:r><w:t>B</w:t></w:r><w:r><w:{kind}Reference w:id="{b}"/></w:r></w:p>"#
            ))?;
            with_rel_part(
                &doc,
                DOC,
                &format!("{REL}/{kind}s"),
                &format!("{kind}s.xml"),
                &format!("word/{kind}s.xml"),
                "application/xml",
                &notes,
            )
        };
        let base = make(1, 2)?;
        let ours = make(2, 1)?;
        let m = merge(&base, &ours, &base)?;
        let output = m.output.as_deref().ok_or(Error::InvalidOffice)?;
        assert_eq!(part(output, DOC)?, part(&ours, DOC)?);
        let path = format!("word/{kind}s.xml");
        assert_eq!(part(output, &path)?, part(&base, &path)?);
    }
    Ok(())
}

#[test]
fn mf08b_docx_overlapping_comment_range_swap_silently_dropped() -> Result<()> {
    let cmts = format!(
        r#"<w:comments xmlns:w="{W}"><w:comment w:id="1">{}</w:comment><w:comment w:id="2">{}</w:comment></w:comments>"#,
        p("C1"),
        p("C2")
    );
    let make = |s1: u32, s2: u32, e1: u32, e2: u32| -> Result<Vec<u8>> {
        let doc = word(&format!(
            r#"<w:p w14:paraId="00000001"><w:commentRangeStart w:id="{s1}"/><w:r><w:t>A</w:t></w:r><w:commentRangeStart w:id="{s2}"/><w:r><w:t>B</w:t></w:r><w:commentRangeEnd w:id="{e1}"/><w:r><w:t>C</w:t></w:r><w:commentRangeEnd w:id="{e2}"/><w:r><w:commentReference w:id="1"/></w:r><w:r><w:commentReference w:id="2"/></w:r></w:p>"#
        ))?;
        with_rel_part(
            &doc,
            DOC,
            &format!("{REL}/comments"),
            "comments.xml",
            "word/comments.xml",
            "application/xml",
            &cmts,
        )
    };
    let base = make(1, 2, 1, 2)?;
    for ours in [make(1, 2, 2, 1)?, make(2, 1, 1, 2)?] {
        let m = merge(&base, &ours, &base)?;
        let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, DOC)?;
        assert_eq!(xml, part(&ours, DOC)?);
    }
    Ok(())
}

#[test]
fn mf08c_docx_xml_space_preserve_silently_dropped() -> Result<()> {
    let base = word(r#"<w:p w14:paraId="00000001"><w:r><w:t> padded </w:t></w:r></w:p>"#)?;
    let ours = word(
        r#"<w:p w14:paraId="00000001"><w:r><w:t xml:space="preserve"> padded </w:t></w:r></w:p>"#,
    )?;
    let m = merge(&base, &ours, &base)?;
    let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, DOC)?;
    assert!(
        xml.contains(r#"xml:space="preserve""#),
        "xml:space=\"preserve\" silently dropped: {xml}"
    );
    let removed = merge(&ours, &ours, &base)?;
    let xml = part(removed.output.as_deref().ok_or(Error::InvalidOffice)?, DOC)?;
    assert_eq!(xml, part(&base, DOC)?);
    Ok(())
}

#[test]
fn mf09a_docx_concurrent_first_footnotes_duplicate_separators() -> Result<()> {
    let base = word(
        r#"<w:p w14:paraId="00000001"><w:r><w:t>One</w:t></w:r></w:p><w:p w14:paraId="00000002"><w:r><w:t>Two</w:t></w:r></w:p>"#,
    )?;
    let add_fn = |at: usize, body: &str| -> Result<Vec<u8>> {
        let p1 = if at == 1 {
            r#"<w:p w14:paraId="00000001"><w:r><w:t>One</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#
        } else {
            r#"<w:p w14:paraId="00000001"><w:r><w:t>One</w:t></w:r></w:p>"#
        };
        let p2 = if at == 2 {
            r#"<w:p w14:paraId="00000002"><w:r><w:t>Two</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#
        } else {
            r#"<w:p w14:paraId="00000002"><w:r><w:t>Two</w:t></w:r></w:p>"#
        };
        let doc = word(&format!("{p1}{p2}"))?;
        let fns = format!(
            r#"<w:footnotes xmlns:w="{W}"><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote><w:footnote w:id="1">{}</w:footnote></w:footnotes>"#,
            p(body)
        );
        with_rel_part(
            &doc,
            DOC,
            &format!("{REL}/footnotes"),
            "footnotes.xml",
            "word/footnotes.xml",
            "application/xml",
            &fns,
        )
    };
    let m = merge(&base, &add_fn(1, "Alpha")?, &add_fn(2, "Beta")?)?;
    let fns = part(
        m.output.as_deref().ok_or(Error::InvalidOffice)?,
        "word/footnotes.xml",
    )?;
    for id in [-1, 0, 1, 2] {
        assert_eq!(fns.matches(&format!(r#"w:id="{id}""#)).count(), 1, "{fns}");
    }
    assert_eq!(
        fns.matches(r#"w:type="separator""#).count(),
        1,
        "duplicate separator footnotes: {fns}"
    );
    assert_eq!(
        fns.matches(r#"w:type="continuationSeparator""#).count(),
        1,
        "duplicate continuationSeparator: {fns}"
    );
    Ok(())
}

#[test]
fn mf09b_docx_align_renames_emits_duplicate_style_id() -> Result<()> {
    let base = with_part(
        &word(&p("Doc"))?,
        "word/styles.xml",
        "application/xml",
        &format!(
            r#"<w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style></w:styles>"#
        ),
    )?;
    let ours = with_part(
        &word(&p("Doc"))?,
        "word/styles.xml",
        "application/xml",
        &format!(
            r#"<w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="Heading 1"/></w:style></w:styles>"#
        ),
    )?;
    let theirs = with_part(
        &word(&p("Doc"))?,
        "word/styles.xml",
        "application/xml",
        &format!(
            r#"<w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="Other"/></w:style></w:styles>"#
        ),
    )?;
    let m = merge(&base, &ours, &theirs)?;
    assert_eq!(
        m.report.conflicts.first().map(|c| c.reason),
        Some(StyleRenameCollision)
    );
    if let Some(bytes) = m.output.as_deref() {
        let styles = part(bytes, "word/styles.xml")?;
        assert!(
            styles.matches(r#"w:styleId="Heading1""#).count() <= 1,
            "duplicate w:styleId=\"Heading1\" emitted in clean merge: {styles}"
        );
    }
    Ok(())
}

#[test]
fn mf10_encode_resolutions_bypasses_fuel_byte_budget() -> Result<()> {
    let base = word(&p("Hi"))?;
    let dig = Sha256::digest(&base);
    let mut resolutions = Vec::with_capacity(5_000);
    for i in 0..5_000usize {
        resolutions.push(StructuralResolution {
            resolution_id: format!("sr_r_{i}"),
            authority: Authority::DeterministicRule,
            source_id: "doc.docx".into(),
            digest: dig,
            page: 1,
            block: Some(1),
            rule: "a.b".into(),
            quote_excerpt: "Q".repeat(500),
            op: StructuralOp::MarkArtifact {
                target_id: StableIdentity {
                    kind: "docx_paragraph",
                    id: format!("p{i}"),
                    part_path: Some(DOC.into()),
                },
                artifact_subtype: "footer".into(),
            },
        });
    }
    let budget = 100_000usize;
    let opts = Options {
        limits: Limits {
            bytes: budget,
            steps: 1_000_000,
            depth: 128,
        },
        resolutions,
        ..Options::default()
    };
    assert!(matches!(
        merge_with(&base, &base, &base, &opts),
        Err(Error::Budget(weavon_base::BudgetError::BytesExhausted))
    ));
    let mut late = opts;
    late.resolutions[4999].resolution_id.clear();
    assert!(matches!(
        merge_with(&base, &base, &base, &late),
        Err(Error::Budget(weavon_base::BudgetError::BytesExhausted))
    ));
    late.resolutions.truncate(1);
    late.limits = Limits::default();
    let plain = merge(&base, &base, &base)?;
    let encoded = merge_with(&base, &base, &base, &late)?;
    assert!(encoded.inputs[0].bytes > plain.inputs[0].bytes);
    assert!(encoded.inputs[0].steps > plain.inputs[0].steps);
    Ok(())
}

#[test]
fn mf11_xlsx_phonetic_rph_corrupts_string_value() -> Result<()> {
    let make = |c1: &str| -> Result<Vec<u8>> {
        let rows = row(
            1,
            &(r#"<c r="A1" t="s"><v>0</v></c>"#.to_owned()
                + &formula("B1", "LEN(A1)")
                + &cell("C1", c1)),
        );
        with_part(
            &sheet(&rows)?,
            "xl/sharedStrings.xml",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml",
            &format!(
                r#"<sst xmlns="{X}" count="1" uniqueCount="1"><si><t>Tokyo</t><rPh sb="0" eb="2"><t>トウキョウ</t></rPh><phoneticPr fontId="1"/></si></sst>"#
            ),
        )
    };
    let m = merge(&make("1")?, &make("2")?, &make("1")?)?;
    let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, SHEET)?;
    assert!(
        xml.contains("LEN(A1)</f><v>5</v>"),
        "phonetic <rPh> corrupted LEN(A1): {xml}"
    );
    Ok(())
}

#[test]
fn mf12_overlapping_deletes_return_invalid_office_error() -> Result<()> {
    let base = sheet(
        &(row(1, &cell("A1", "1"))
            + &row(2, &cell("A2", "2"))
            + &row(3, &cell("A3", "3"))
            + &row(4, &cell("A4", "4"))
            + &row(5, &cell("A5", "5"))),
    )?;
    let ours =
        sheet(&(row(1, &cell("A1", "1")) + &row(2, &cell("A2", "4")) + &row(3, &cell("A3", "5"))))?;
    let theirs =
        sheet(&(row(1, &cell("A1", "1")) + &row(2, &cell("A2", "2")) + &row(3, &cell("A3", "5"))))?;
    let opts = Options {
        shifts: vec![
            Shift {
                side: Side::Ours,
                sheet_id: 1,
                axis: Axis::Row,
                first: 2,
                count: -2,
            },
            Shift {
                side: Side::Theirs,
                sheet_id: 1,
                axis: Axis::Row,
                first: 3,
                count: -2,
            },
        ],
        ..Options::default()
    };
    let m = merge_with(&base, &ours, &theirs, &opts)?;
    assert!(m.output.is_none());
    assert_eq!(
        m.report.conflicts.first().map(|c| c.reason),
        Some(MoveAnchorCollision)
    );
    let mut identical = opts;
    identical.shifts[1].first = 2;
    let m = merge_with(&base, &ours, &ours, &identical)?;
    let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, SHEET)?;
    assert_eq!(xml, part(&ours, SHEET)?);
    Ok(())
}

#[test]
fn dr01_docx_duplicate_bookmark_docpr_and_track_ids() -> Result<()> {
    let base = word(
        r#"<w:p w14:paraId="00000001"><w:r><w:t>One</w:t></w:r></w:p><w:p w14:paraId="00000002"><w:r><w:t>Two</w:t></w:r></w:p>"#,
    )?;
    let ours = word(
        r#"<w:p w14:paraId="00000001"><w:bookmarkStart w:id="0" w:name="b1"/><w:r><w:t>One</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p><w:p w14:paraId="00000002"><w:r><w:t>Two</w:t></w:r></w:p>"#,
    )?;
    let theirs = word(
        r#"<w:p w14:paraId="00000001"><w:r><w:t>One</w:t></w:r></w:p><w:p w14:paraId="00000002"><w:bookmarkStart w:id="0" w:name="b2"/><w:r><w:t>Two</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>"#,
    )?;
    let m = merge(&base, &ours, &theirs)?;
    assert!(m.output.is_some(), "{:?}", m.report.conflicts);
    let bytes = m.output.as_deref().ok_or(Error::InvalidOffice)?;
    let doc = part(bytes, DOC)?;
    assert!(
        doc.matches(r#"<w:bookmarkStart w:id="0""#).count() <= 1,
        "duplicate bookmarkStart w:id=\"0\" emitted: {doc}"
    );
    Ok(())
}

#[test]
fn dr02_docx_multi_paragraph_field_split_unbalanced() -> Result<()> {
    let base = word(
        r#"<w:p w14:paraId="00000001"><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>TOC</w:instrText></w:r></w:p><w:p w14:paraId="00000002"><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Item</w:t></w:r></w:p><w:p w14:paraId="00000003"><w:r><w:t>End</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
    )?;
    let ours = word(
        r#"<w:p w14:paraId="00000002"><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Item</w:t></w:r></w:p><w:p w14:paraId="00000003"><w:r><w:t>End</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
    )?;
    let theirs = word(
        r#"<w:p w14:paraId="00000001"><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>TOC</w:instrText></w:r></w:p><w:p w14:paraId="00000002"><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Item</w:t></w:r></w:p><w:p w14:paraId="00000003"><w:r><w:t>End2</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
    )?;
    let m = merge(&base, &ours, &theirs)?;
    assert_eq!(
        m.report.conflicts.first().map(|c| c.reason),
        Some(DeletedTarget)
    );
    if let Some(bytes) = m.output.as_deref() {
        let doc = part(bytes, DOC)?;
        assert_eq!(
            doc.matches(r#"w:fldCharType="begin""#).count(),
            doc.matches(r#"w:fldCharType="end""#).count(),
            "unbalanced fldChar markers published in clean DOCX: {doc}"
        );
    }
    Ok(())
}

#[test]
fn dr03a_xlsx_newly_added_table_dropped_by_merged_tabs() -> Result<()> {
    let base = sheet(&row(2, &(cell("A2", "6") + &cell("B2", "10"))))?;
    let ours = with_rel_part(
        &sheet(&row(
            2,
            &(cell("A2", "6")
                + &cell("B2", "10")
                + &formula("C2", "Ledger[[#This Row],[Price]]*B2")),
        ))?,
        SHEET,
        &format!("{REL}/table"),
        "../tables/table1.xml",
        "xl/tables/table1.xml",
        "application/xml",
        &format!(
            r#"<table xmlns="{X}" id="1" displayName="Ledger" ref="A1:C2"><tableColumns count="3"><tableColumn id="1" name="Price"/><tableColumn id="2" name="Count"/><tableColumn id="3" name="Total"/></tableColumns></table>"#
        ),
    )?;
    let theirs = sheet(&row(2, &(cell("A2", "6") + &cell("B2", "11"))))?;
    let m = merge(&base, &ours, &theirs)?;
    assert!(
        m.output.is_some(),
        "newly added table caused false conflict: {:?}",
        m.report.conflicts
    );
    Ok(())
}

#[test]
fn dr03b_xlsx_concurrent_new_shared_strings_different_counts() -> Result<()> {
    let base = sheet(&row(1, &cell("A1", "1")))?;
    let make = |cells: &str, n: usize, items: &str| -> Result<Vec<u8>> {
        with_rel_part(
            &sheet(&row(1, &(cell("A1", "1") + cells)))?,
            BOOK,
            &format!("{REL}/sharedStrings"),
            "sharedStrings.xml",
            "xl/sharedStrings.xml",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml",
            &format!(r#"<sst xmlns="{X}" count="{n}" uniqueCount="{n}">{items}</sst>"#),
        )
    };
    let ours = make(r#"<c r="B1" t="s"><v>0</v></c>"#, 1, "<si><t>Left</t></si>")?;
    let theirs = make(
        r#"<c r="C1" t="s"><v>0</v></c><c r="D1" t="s"><v>1</v></c>"#,
        2,
        "<si><t>R1</t></si><si><t>R2</t></si>",
    )?;
    let m = merge(&base, &ours, &theirs)?;
    assert!(
        m.output.is_some(),
        "concurrent new sharedStrings falsely conflicted: {:?}",
        m.report.conflicts
    );
    Ok(())
}

#[test]
fn dr03c_xlsx_sheet_rename_unquoted_formula_false_conflict() -> Result<()> {
    let make = |name: &str, expr: &str| {
        book(&[
            (name, SHEET, &row(1, &cell("A1", "10"))),
            (
                "Out",
                "xl/worksheets/sheet2.xml",
                &row(1, &formula("A1", expr)),
            ),
        ])
    };
    let m = merge(
        &make("Data", "Data!A1")?,
        &make("Summary", "Summary!A1")?,
        &make("Data", "Data!A1*2")?,
    )?;
    assert!(
        m.output.is_some(),
        "sheet rename with unquoted formula update falsely conflicted: {:?}",
        m.report.conflicts
    );
    Ok(())
}

#[test]
fn dr03d_xlsx_iso_date_cell_refuses_formula_free_merge() -> Result<()> {
    let base = sheet(&row(
        1,
        r#"<c r="A1" t="d"><v>2026-12-27</v></c><c r="B1"><v>1</v></c>"#,
    ))?;
    let ours = sheet(&row(
        1,
        r#"<c r="A1" t="d"><v>2026-12-27</v></c><c r="B1"><v>2</v></c>"#,
    ))?;
    let m = merge(&base, &ours, &base)?;
    assert!(
        m.output.is_some(),
        "ISO date cell t=\"d\" falsely refused: {:?}",
        m.report.conflicts
    );
    Ok(())
}

#[test]
fn dr03e_xlsx_conditional_formatting_fails_on_row_insert() -> Result<()> {
    let make = |sqref: &str, rows: &str| -> Result<Vec<u8>> {
        let b = sheet(rows)?;
        let xml = part(&b, SHEET)?.replace(
            "</worksheet>",
            &format!(r#"<conditionalFormatting sqref="{sqref}"><cfRule type="cellIs" priority="1"/></conditionalFormatting></worksheet>"#),
        );
        let f = &mut fuel();
        let mut pkg = Package::open(&b, &mut weavon_office_io::session(f))?;
        pkg.replace_parts(
            &[(SHEET, xml.as_bytes())],
            &mut weavon_office_io::session(f),
        )?;
        Ok(pkg.write_bytes(&mut weavon_office_io::session(f))?)
    };
    let base = make(
        "A1:A2",
        &(row(1, &cell("A1", "10")) + &row(2, &cell("A2", "20"))),
    )?;
    let ours = make(
        "A2:A3",
        &(row(1, &cell("A1", "5")) + &row(2, &cell("A2", "10")) + &row(3, &cell("A3", "20"))),
    )?;
    let theirs = make(
        "A1:A2",
        &(row(1, &cell("A1", "10")) + &row(2, &(cell("A2", "20") + &cell("B2", "7")))),
    )?;
    let m = merge(&base, &ours, &theirs)?;
    assert!(
        m.output.is_some(),
        "conditionalFormatting falsely failed on row insert: {:?}",
        m.report.conflicts
    );
    Ok(())
}

#[test]
fn dr04_unrelated_cell_conflict_misclassified_as_formula_provenance() -> Result<()> {
    let base = sheet(&row(1, &(cell("A1", "4") + &formula("B1", "A1*2"))))?;
    let ours = sheet(&row(1, &(cell("A1", "5") + &formula("B1", "A1*2"))))?;
    let theirs = sheet(&row(1, &(cell("A1", "6") + &formula("B1", "A1*2"))))?;
    let m = merge(&base, &ours, &theirs)?;
    assert!(m.report.commutation_check.static_copy_dependencies_clean);
    assert_eq!(
        m.report.conflicts.first().map(|c| c.reason),
        Some(OrderDivergence),
        "A1=5 vs A1=6 conflict misclassified as {:?}",
        m.report.conflicts.first().map(|c| c.reason)
    );
    Ok(())
}

#[test]
fn mf13_new_formula_referencing_deleted_sheet_publishes_ref_error() -> Result<()> {
    let base = book(&[
        ("S1", SHEET, &row(1, &cell("A1", "1"))),
        ("S2", "xl/worksheets/sheet2.xml", &row(1, &cell("A1", "42"))),
    ])?;
    let ours = book(&[("S1", SHEET, &row(1, &cell("A1", "1")))])?;
    let theirs = book(&[
        (
            "S1",
            SHEET,
            &row(1, &(cell("A1", "1") + &formula("B1", "S2!A1*2"))),
        ),
        ("S2", "xl/worksheets/sheet2.xml", &row(1, &cell("A1", "42"))),
    ])?;
    let m = merge(&base, &ours, &theirs)?;
    assert_eq!(
        m.report.conflicts.first().map(|c| c.reason),
        Some(DeletedTarget)
    );
    assert!(
        m.output.is_none(),
        "new formula referencing deleted sheet S2 published cleanly with #REF!: {:?}",
        m.output.as_deref().and_then(|b| part(b, SHEET).ok())
    );
    Ok(())
}

#[test]
fn mn03_shifted_static_copy_emits_phantom_disposition() -> Result<()> {
    let base = sheet(&(row(1, &cell("A1", "10")) + &row(2, &cell("A2", "20"))))?;
    let ours = sheet(
        &(row(1, &cell("A1", "5")) + &row(2, &cell("A2", "99")) + &row(3, &cell("A3", "20"))),
    )?;
    let theirs =
        sheet(&(row(1, &(cell("A1", "10") + &cell("B1", "10"))) + &row(2, &cell("A2", "20"))))?;
    let opts = Options {
        shifts: vec![Shift {
            side: Side::Ours,
            sheet_id: 1,
            axis: Axis::Row,
            first: 1,
            count: 1,
        }],
        ..Options::default()
    };
    let m = merge_with(&base, &ours, &theirs, &opts)?;
    let theirs_edits: Vec<_> = m
        .report
        .dispositions
        .iter()
        .filter(|d| d.side == Side::Theirs)
        .collect();
    assert_eq!(
        theirs_edits.len(),
        1,
        "expected 1 theirs disposition for B1->B2 paste, got {}: {:?}",
        theirs_edits.len(),
        theirs_edits
    );
    assert_eq!(theirs_edits[0].stable_id.id, "xlsx_cell:B2");
    assert_eq!(theirs_edits[0].change, "static_copy");
    assert_eq!(
        m.report.conflicts.first().map(|c| c.reason),
        Some(StaticCopyMutated)
    );
    Ok(())
}

#[test]
fn mn02_range_start_with_space_before_colon() -> Result<()> {
    let old = row(1, &cell("A1", "10")) + &row(2, &cell("A2", "20")) + &row(3, &cell("A3", "30"));
    let new = row(1, &cell("A1", "20")) + &row(2, &cell("A2", "30"));
    let edit = row(1, &cell("A1", "10"))
        + &row(2, &(cell("A2", "20") + &formula("B2", "SUM(A1 :A2)")))
        + &row(3, &cell("A3", "30"));
    let m = merge(&sheet(&old)?, &sheet(&new)?, &sheet(&edit)?)?;
    assert!(m.output.is_some(), "{:?}", m.report.conflicts);
    let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, SHEET)?;
    assert!(xml.contains("SUM(A1 :A1)</f><v>20</v>"), "{xml}");
    Ok(())
}

#[test]
fn body_bookmark_ends_follow_names_and_new_ids() -> Result<()> {
    let bm = |name: &str, id: u32| {
        format!(r#"<w:bookmarkStart w:name="{name}" w:id="{id}"/><w:bookmarkEnd w:id="{id}"/>"#)
    };
    let original = bm("original", 1);
    let left = bm("left", 0) + &original;
    let right = original.clone() + &bm("right", 0);
    let m = merge(&word(&original)?, &word(&left)?, &word(&right)?)?;
    assert!(m.output.is_some(), "{:?}", m.report.conflicts);
    let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, DOC)?;
    for id in 0..=2 {
        assert_eq!(xml.matches(&format!(r#"w:id="{id}""#)).count(), 2, "{xml}");
    }
    Ok(())
}

#[test]
fn drawing_and_revision_ids_are_unique() -> Result<()> {
    let make = |side: u32| {
        let mut body = String::new();
        for i in 1..=2 {
            let mut extra = String::new();
            if i == side {
                let tag = if i == 1 { "ins" } else { "del" };
                extra = format!(
                    r#"<w:{tag} w:id="1"><w:r><w:t>Track</w:t></w:r></w:{tag}><w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><wp:docPr id="1" name="D{i}"/></wp:inline></w:drawing></w:r>"#
                );
            }
            body.push_str(&format!(
                r#"<w:p w14:paraId="0000000{i}"><w:r><w:t>P{i}</w:t></w:r>{extra}</w:p>"#
            ));
        }
        word(&body)
    };
    let m = merge(&make(0)?, &make(1)?, &make(2)?)?;
    let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, DOC)?;
    for id in 1..=2 {
        assert_eq!(xml.matches(&format!(r#"w:id="{id}""#)).count(), 1, "{xml}");
        assert_eq!(
            xml.matches(&format!(r#"<wp:docPr id="{id}""#)).count(),
            1,
            "{xml}"
        );
    }
    Ok(())
}

#[test]
fn retarget_one_note_without_renumbering_its_contents() -> Result<()> {
    for family in ["footnote", "endnote"] {
        let make = |id| {
            let xml = format!(
                r#"<w:p w14:paraId="00000001"><w:r><w:{family}Reference w:id="{id}"/></w:r></w:p>"#
            );
            let notes = format!(
                r#"<w:{family}s xmlns:w="{W}"><w:{family} w:id="1">{}</w:{family}><w:{family} w:id="2">{}</w:{family}></w:{family}s>"#,
                p("First"),
                p("Second")
            );
            with_rel_part(
                &word(&xml)?,
                DOC,
                &format!("{REL}/{family}s"),
                &format!("{family}s.xml"),
                &format!("word/{family}s.xml"),
                "application/xml",
                &notes,
            )
        };
        let a = make(1)?;
        let b = make(2)?;
        let m = merge(&a, &b, &a)?;
        assert!(m.output.is_some(), "{:?}", m.report.conflicts);
        let output = m.output.as_deref().ok_or(Error::InvalidOffice)?;
        assert_eq!(part(output, DOC)?, part(&b, DOC)?);
        let path = format!("word/{family}s.xml");
        assert_eq!(part(output, &path)?, part(&a, &path)?);
    }
    Ok(())
}

#[test]
fn separate_extended_comments_survive_both_orders() -> Result<()> {
    let path = "word/commentsExtended.xml";
    let make = |id: u32| {
        let xml = format!(
            r#"<w15:commentsEx xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml"><w15:commentEx w15:paraId="0000000{id}" w15:done="0"/></w15:commentsEx>"#
        );
        with_part(&word(&p("Body"))?, path, "application/xml", &xml)
    };
    let m = merge(&word(&p("Body"))?, &make(1)?, &make(2)?)?;
    assert!(m.output.is_some(), "{:?}", m.report.conflicts);
    let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, path)?;
    assert!(
        xml.contains("00000001") && xml.contains("00000002"),
        "{xml}"
    );
    Ok(())
}

#[test]
fn deleting_the_first_column_removes_its_width() -> Result<()> {
    let make = |left: bool, last: &str| {
        let cells = if left {
            cell("A1", "1") + &cell("B1", "2") + &cell("C1", last)
        } else {
            cell("A1", "2") + &cell("B1", last)
        };
        let b = sheet(&row(1, &cells))?;
        let cols = if left {
            r#"<cols><col min="1" max="1" width="14"/></cols>"#
        } else {
            ""
        };
        let xml = part(&b, SHEET)?.replace("<sheetData>", &format!("{cols}<sheetData>"));
        let mut pkg = Package::open(&b, &mut weavon_office_io::session(&mut fuel()))?;
        pkg.replace_parts(
            &[(SHEET, xml.as_bytes())],
            &mut weavon_office_io::session(&mut fuel()),
        )?;
        Ok::<_, Error>(pkg.write_bytes(&mut weavon_office_io::session(&mut fuel()))?)
    };
    let m = merge(&make(true, "3")?, &make(false, "3")?, &make(true, "9")?)?;
    let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, SHEET)?;
    assert!(
        xml.contains(&cell("B1", "9")) && !xml.contains("width="),
        "{xml}"
    );
    Ok(())
}

#[test]
fn structured_references_skip_string_literals() -> Result<()> {
    let make = |v: &str| {
        with_rel_part(
            &sheet(&row(
                2,
                &(cell("A2", v)
                    + &formula(
                        "B2",
                        r#"IF(Ledger[[#This Row],[Price]]&gt;5,"Ledger[[#This Row],[Price]]","Low")"#,
                    )),
            ))?,
            SHEET,
            &format!("{REL}/table"),
            "../tables/table1.xml",
            "xl/tables/table1.xml",
            "application/xml",
            &format!(
                r#"<table xmlns="{X}" id="1" displayName="Ledger" ref="A1:B2"><tableColumns count="2"><tableColumn id="1" name="Price"/><tableColumn id="2" name="Label"/></tableColumns></table>"#
            ),
        )
    };
    let base = make("1")?;
    let m = merge(&base, &make("6")?, &base)?;
    let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, SHEET)?;
    assert!(xml.contains("<v>Ledger[[#This Row],[Price]]</v>"), "{xml}");
    Ok(())
}

#[test]
fn absolute_whole_axis_ranges_shift_or_refuse_deleted_targets() -> Result<()> {
    for (axis, expr, expected) in [
        (Axis::Row, "SUM('Data'!$1:$2)", "SUM('Data'!$2:$3)"),
        (Axis::Column, "SUM('Data'!$A:$B)", "SUM('Data'!$B:$C)"),
    ] {
        let make = |start: usize, values: &[u32], expression: &str| {
            let mut data = String::new();
            for (offset, value) in values.iter().enumerate() {
                let n = start + offset;
                let address = if axis == Axis::Row {
                    format!("A{}", n + 1)
                } else {
                    format!("{}1", char::from(b'A' + n as u8))
                };
                let literal = cell(&address, &value.to_string());
                if axis == Axis::Row {
                    data.push_str(&row(n as u32 + 1, &literal));
                } else {
                    data.push_str(&literal);
                }
            }
            if axis == Axis::Column {
                data = row(1, &data);
            }
            book(&[
                ("Data", SHEET, &data),
                (
                    "Summary",
                    "xl/worksheets/sheet2.xml",
                    &row(1, &formula("A1", expression)),
                ),
            ])
        };
        let base = make(0, &[10, 20, 30], "1")?;
        let other = make(0, &[10, 20, 30], expr)?;
        for count in [1, -2] {
            let options = Options {
                copy_log_complete: true,
                shifts: vec![Shift {
                    first: 1,
                    count,
                    side: Side::Ours,
                    sheet_id: 1,
                    axis,
                }],
                ..Options::default()
            };
            let values: &[u32] = if count == 1 { &[9, 10, 20, 30] } else { &[30] };
            let m = merge_with(&base, &make(0, values, "1")?, &other, &options)?;
            if count == 1 {
                let xml = part(
                    m.output.as_deref().ok_or(Error::InvalidOffice)?,
                    "xl/worksheets/sheet2.xml",
                )?;
                assert!(xml.contains(&format!("{expected}</f><v>30</v>")), "{xml}");
            } else {
                assert_eq!(
                    m.report.conflicts.first().map(|c| c.reason),
                    Some(DeletedTarget),
                    "{:?}",
                    m.report.conflicts
                );
            }
        }
    }
    Ok(())
}

#[test]
fn deleting_disjoint_rows_keeps_surviving_rows_once() -> Result<()> {
    let make = |values: &[u32]| {
        sheet(
            &values
                .iter()
                .enumerate()
                .map(|(i, v)| row(i as u32 + 1, &cell(&format!("A{}", i + 1), &v.to_string())))
                .collect::<String>(),
        )
    };
    let shifts = vec![
        Shift {
            first: 1,
            count: -1,
            side: Side::Ours,
            sheet_id: 1,
            axis: Axis::Row,
        },
        Shift {
            first: 3,
            count: -1,
            side: Side::Theirs,
            sheet_id: 1,
            axis: Axis::Row,
        },
    ];
    let m = merge_with(
        &make(&[1, 2, 3, 4])?,
        &make(&[2, 3, 4])?,
        &make(&[1, 2, 4])?,
        &Options {
            shifts,
            ..Options::default()
        },
    )?;
    assert!(m.output.is_some(), "{:?}", m.report.conflicts);
    assert_eq!(
        part(m.output.as_deref().ok_or(Error::InvalidOffice)?, SHEET)?,
        part(&make(&[2, 4])?, SHEET)?
    );
    Ok(())
}

#[test]
fn inline_phonetic_text_is_not_a_cell_value() -> Result<()> {
    let b=sheet(&row(1,&(r#"<c r="A1" t="inlineStr"><is><r><t>Tokyo</t></r><rPh sb="0" eb="2"><t>トウキョウ</t></rPh></is></c>"#.to_owned()+&formula("B1","LEN(A1)"))))?;
    let m = merge(&b, &b, &b)?;
    let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, SHEET)?;
    assert!(
        xml.contains("LEN(A1)</f><v>5</v>") && xml.contains("トウキョウ"),
        "{xml}"
    );
    Ok(())
}

#[test]
fn shift_log_exhausts_small_budgets_before_replay() -> Result<()> {
    let b = sheet(&row(1, &cell("A1", "1")))?;
    let shifts = (1..=15000)
        .map(|first| Shift {
            first,
            count: 1,
            axis: Axis::Row,
            sheet_id: 1,
            side: Side::Ours,
        })
        .collect();
    let mut options = Options {
        shifts,
        ..Options::default()
    };
    options.limits.bytes = 500_000;
    assert!(matches!(
        merge_with(&b, &b, &b, &options),
        Err(Error::Budget(weavon_base::BudgetError::BytesExhausted))
    ));
    options.limits.bytes = 50_000_000;
    options.limits.steps = 200_000;
    assert!(matches!(
        merge_with(&b, &b, &b, &options),
        Err(Error::Budget(weavon_base::BudgetError::StepsExhausted))
    ));
    Ok(())
}

#[test]
fn removing_a_sheet_and_its_last_reference_is_valid() -> Result<()> {
    let make = |expr: &str| {
        book(&[
            ("Data", SHEET, &row(1, &formula("A1", expr))),
            (
                "Old",
                "xl/worksheets/sheet2.xml",
                &row(1, &cell("A1", "10")),
            ),
        ])
    };
    let original = make("Old!A1")?;
    let removed = sheet(&row(1, &formula("A1", "1+1")))?;
    let m = merge(&original, &removed, &original)?;
    assert!(m.output.is_some(), "{:?}", m.report.conflicts);
    let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, SHEET)?;
    assert!(xml.contains("1+1</f><v>2</v>"), "{xml}");
    Ok(())
}

#[test]
fn ref_text_in_a_literal_survives_a_delete() -> Result<()> {
    let base = sheet(&(row(1, &cell("A1", "5")) + &row(2, &cell("A2", "12"))))?;
    let ours = sheet(&row(1, &cell("A1", "12")))?;
    let theirs = sheet(
        &(row(1, &cell("A1", "5"))
            + &row(2, &(cell("A2", "12") + &formula("B2", r##"LEN("#REF!")"##)))),
    )?;
    let m = merge(&base, &ours, &theirs)?;
    assert!(m.output.is_some(), "{:?}", m.report.conflicts);
    let xml = part(m.output.as_deref().ok_or(Error::InvalidOffice)?, SHEET)?;
    assert!(xml.contains("</f><v>5</v>"), "{xml}");
    Ok(())
}
