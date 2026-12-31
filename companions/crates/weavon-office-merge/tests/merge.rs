#[path = "../examples/support/mod.rs"]
mod support;
use support::*;
use weavon_base::hash::Sha256;
use weavon_office_io::zip;
use weavon_office_merge::{ConflictReason::*, *};
use weavon_opc_kernel::opc::Package;

fn clean(m: &Merge) -> Result<&[u8]> {
    assert!(m.report.conflicts.is_empty(), "{:?}", m.report.conflicts);
    let data = m.output.as_deref().ok_or(Error::InvalidOffice)?;
    let pin = Sha256::digest(data);
    let c = &m.report.commutation_check;
    assert_eq!(c.ours_then_theirs_digest, Some(pin));
    assert_eq!(c.theirs_then_ours_digest, Some(pin));
    assert_eq!(m.report.output.map(|p| p.digest_sha256), Some(pin));
    assert!(c.static_copy_dependencies_clean && c.untouched_parts_byte_equal);
    Ok(data)
}
fn refused(m: &Merge, why: ConflictReason) {
    assert!(m.output.is_none() && m.report.output.is_none());
    assert!(!m.report.canonical_json().contains("\"output\""));
    assert_eq!(m.report.conflicts.first().map(|c| c.reason), Some(why));
}
#[test]
fn six_wire_examples() -> Result<()> {
    let docs = fixtures()?;
    assert_eq!(docs.len(), 6);
    for (_, m) in docs {
        for key in [
            "clean", "verdict", "passed", "valid", "status", "is_valid", "checked", "accepted",
            "ok",
        ] {
            assert!(!m.report.canonical_json().contains(&format!("\"{key}\":")));
        }
    }
    Ok(())
}
#[test]
fn untouched_table_twins_do_not_block_a_paragraph_change() -> Result<()> {
    let doc = |a: &str, b: &str| {
        word(&(p(a) + &p(b) + "<w:tbl><w:tr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr></w:tbl>"))
    };
    let m = merge(&doc("A", "B")?, &doc("C", "B")?, &doc("A", "D")?)?;
    assert!(part(clean(&m)?, DOC)?.contains(&(p("C") + &p("D"))));
    assert_eq!(m.report.dispositions.len(), 2);
    Ok(())
}
#[test]
fn shifted_twins_have_no_positional_proof() -> Result<()> {
    refused(&twins()?, MoveAnchorCollision);
    Ok(())
}
#[test]
fn word_noise_and_run_splits_preserve_both_edits() -> Result<()> {
    let m = noise()?;
    let out = part(clean(&m)?, DOC)?;
    assert!(out.contains(&(p("Left") + &p("Right"))));
    assert_eq!(m.report.dispositions.len(), 2);
    Ok(())
}
#[test]
fn shifted_formula_is_evaluated_twice() -> Result<()> {
    let m = shifted()?;
    let out = part(clean(&m)?, SHEET)?;
    assert!(
        out.contains(r#"<c r="B2"><f>SUM(A2:$A$3)</f><v>30</v>"#),
        "{out}"
    );
    assert!(
        m.report
            .canonical_json()
            .contains("\"disposition\":\"recalculated\"")
    );
    Ok(())
}
#[test]
fn renamed_part_binds_by_sheet_id() -> Result<()> {
    let m = renamed()?;
    let raw = clean(&m)?;
    assert!(part(raw, BOOK)?.contains("FY 27"));
    assert!(part(raw, SHEET)?.contains("'FY 27'!A1*2</f><v>26</v>"));
    Ok(())
}
#[test]
fn equal_replays_cannot_hide_a_stale_paste() -> Result<()> {
    let m = pasted()?;
    refused(&m, StaticCopyMutated);
    let c = m.report.commutation_check;
    assert!(!c.static_copy_dependencies_clean && c.ours_then_theirs_digest.is_some());
    assert_eq!(c.ours_then_theirs_digest, c.theirs_then_ours_digest);
    Ok(())
}

#[test]
fn same_node_is_atomic_even_when_different_runs_changed() -> Result<()> {
    let doc = |a: &str, b: &str| {
        word(&format!(
            "<w:p><w:r><w:t>{a}</w:t></w:r><w:r><w:t>{b}</w:t></w:r></w:p>"
        ))
    };
    let m = merge(
        &doc("left", "right")?,
        &doc("one", "right")?,
        &doc("left", "two")?,
    )?;
    refused(&m, OrderDivergence);
    assert_ne!(
        m.report.commutation_check.ours_then_theirs_digest,
        m.report.commutation_check.theirs_then_ours_digest
    );
    Ok(())
}
#[test]
fn identical_edits_have_reciprocal_links() -> Result<()> {
    let b = word(&p("Base"))?;
    let a = word(&p("Revised"))?;
    let m = merge(&b, &a, &a)?;
    clean(&m)?;
    let d = &m.report.dispositions;
    assert_eq!(d.len(), 2);
    for i in 0..2 {
        assert_eq!(
            d[i].disposition,
            Disposition::Preserved {
                identical_with: d[1 - i].edit_id.clone()
            }
        )
    }
    assert!(verify_report(
        &b,
        &a,
        &a,
        &Options::default(),
        m.report.canonical_json().as_bytes()
    )?);
    let wrong = m
        .report
        .canonical_json()
        .replace("identical_both_sides", "untouched_skin_bytes");
    assert!(!verify_report(
        &b,
        &a,
        &a,
        &Options::default(),
        wrong.as_bytes()
    )?);
    assert!(verify_report(&b, &a, &a, &Options::default(), br#"{"a":1,"a":1}"#).is_err());
    Ok(())
}
#[test]
fn word_delete_edit_and_independent_insert() -> Result<()> {
    let b = word(&(p("A") + &p("B") + &p("C")))?;
    let a = word(&(p("A") + &p("C")))?;
    let t = word(&(p("A") + &p("Updated") + &p("C")))?;
    refused(&merge(&b, &a, &t)?, DeletedTarget);
    let t = word(&(p("New") + &p("A") + &p("B") + &p("C")))?;
    let m = merge(&b, &a, &t)?;
    let doc = part(clean(&m)?, DOC)?;
    assert!(doc.contains(&(p("New") + &p("A") + &p("C"))));
    Ok(())
}
#[test]
fn distinct_table_cells_and_tracking() -> Result<()> {
    let doc = |a: &str, b: &str| {
        word(&format!(
            "<w:tbl><w:tr><w:tc>{a}</w:tc><w:tc>{b}</w:tc></w:tr></w:tbl>"
        ))
    };
    let tracked = r#"<w:p><w:ins w:id="2"><w:r><w:t>New</w:t></w:r></w:ins></w:p>"#;
    let deleted = r#"<w:p><w:del w:id="8"><w:r><w:delText>Old</w:delText></w:r></w:del></w:p>"#;
    let m = merge(
        &doc(&p("A"), &p("B"))?,
        &doc(tracked, &p("B"))?,
        &doc(&p("A"), deleted)?,
    )?;
    let xml = part(clean(&m)?, DOC)?;
    assert!(xml.contains(tracked) && xml.contains(deleted));
    Ok(())
}
#[test]
fn moved_paragraph_carries_other_branches_edit() -> Result<()> {
    let doc = |names: &[&str]| {
        word(
            &names
                .iter()
                .map(|s| {
                    format!(
                        r#"<w:p w14:paraId="0000000{}"><w:r><w:t>{s}</w:t></w:r></w:p>"#,
                        &s[..1]
                    )
                })
                .collect::<String>(),
        )
    };
    let m = merge(
        &doc(&["1", "2", "3", "4"])?,
        &doc(&["1", "4", "2", "3"])?,
        &doc(&["1", "2", "3", "4edited"])?,
    )?;
    let out = part(clean(&m)?, DOC)?;
    assert!(out.find("4edited") < out.find(">2<") && out.contains("4edited"));
    Ok(())
}
fn with_part(b: &[u8], path: &str, data: &str) -> Result<Vec<u8>> {
    let f = &mut fuel();
    let mut pkg = Package::open(b, &mut weavon_office_io::session(f))?;
    pkg.put_part(
        path,
        "application/xml",
        data.as_bytes(),
        &mut weavon_office_io::session(f),
    )?;
    Ok(pkg.write_bytes(&mut weavon_office_io::session(f))?)
}
#[test]
fn headers_footers_and_untouched_media() -> Result<()> {
    let head = "word/header1.xml";
    let foot = "word/footer1.xml";
    let xml = |tag: &str, a: &str, b: &str| {
        format!(r#"<w:{tag} xmlns:w="{W}">{}{}</w:{tag}>"#, p(a), p(b))
    };
    let b = with_part(
        &with_part(&word(&p("Body"))?, head, &xml("hdr", "A", "B"))?,
        foot,
        &xml("ftr", "C", "D"),
    )?;
    let a = with_part(&b, head, &xml("hdr", "X", "B"))?;
    let t = with_part(
        &with_part(&b, head, &xml("hdr", "A", "Y"))?,
        foot,
        &xml("ftr", "C", "Z"),
    )?;
    let m = merge(&b, &a, &t)?;
    let bytes = clean(&m)?;
    assert!(part(bytes, head)?.contains(&(p("X") + &p("Y"))));
    assert!(part(bytes, foot)?.contains(&p("Z")));
    for name in [DOC, "word/media/pixel.png", "[Content_Types].xml"] {
        assert_eq!(
            zip::Index::open(&b, &mut fuel())?.local_record(name),
            zip::Index::open(bytes, &mut fuel())?.local_record(name)
        );
    }
    Ok(())
}
#[test]
fn style_rename_collision() -> Result<()> {
    let b = word(&p("Doc"))?;
    let style = |s: &str| {
        with_part(
            &b,
            "word/styles.xml",
            &format!(
                r#"<w:styles xmlns:w="{W}"><w:style w:styleId="Body"><w:name w:val="{s}"/></w:style></w:styles>"#
            ),
        )
    };
    refused(
        &merge(&style("Body")?, &style("Main")?, &style("Text")?)?,
        StyleRenameCollision,
    );
    Ok(())
}

#[test]
fn cross_sheet_insert_moves_absolute_and_relative_references() -> Result<()> {
    let make = |data: &str, expr: &str| {
        book(
            &[
                ("Input Data", SHEET, data),
                (
                    "Summary",
                    "xl/worksheets/sheet2.xml",
                    &row(1, &formula("A1", expr)),
                ),
            ],
            "",
        )
    };
    let old = row(1, &(cell("A1", "2") + &cell("B1", "3")));
    let new = row(1, &(cell("A1", "9") + &cell("B1", "2") + &cell("C1", "3")));
    let b = make(&old, "'Input Data'!A1")?;
    let a = make(&new, "'Input Data'!B1")?;
    let t = make(&old, "SUM('Input Data'!$A$1:B1)")?;
    let m = merge(&b, &a, &t)?;
    let xml = part(clean(&m)?, "xl/worksheets/sheet2.xml")?;
    assert!(
        xml.contains("SUM('Input Data'!$B$1:C1)</f><v>5</v>"),
        "{xml}"
    );
    Ok(())
}
#[test]
fn live_formula_recomputed_without_read_conflict() -> Result<()> {
    let make = |v: &str, expr: &str| sheet(&row(1, &(cell("A1", v) + &formula("B1", expr))));
    let b = make("4", "A1")?;
    let a = make("5", "A1")?;
    let t = make("4", "A1*10")?;
    let m = merge(&b, &a, &t)?;
    let xml = part(clean(&m)?, SHEET)?;
    assert!(xml.contains("A1*10</f><v>50</v>"));
    let again = merge(&b, &t, &a)?;
    assert_eq!(clean(&m)?, clean(&again)?);
    Ok(())
}
#[test]
fn frozen_formula_depends_on_old_result_not_stale_cache() -> Result<()> {
    let make = |v: &str| sheet(&row(1, &(cell("A1", v) + &formula("B1", "A1*10"))));
    let b = make("4")?;
    let a = make("5")?;
    let t = sheet(&row(1, &(cell("A1", "4") + &cell("B1", "40"))))?;
    let m = merge(&b, &a, &t)?;
    refused(&m, StaticCopyMutated);
    assert_eq!(m.report.commutation_check.checked_static_copies, 1);
    Ok(())
}
#[test]
fn unknown_formula_cannot_publish_a_cached_value() -> Result<()> {
    let b = sheet(&row(1, &cell("A1", "4")))?;
    let a = sheet(&row(1, &cell("A1", "5")))?;
    let t = sheet(&row(
        1,
        &(cell("A1", "4") + &formula("B1", "NO_SUCH_FUNCTION(A1)")),
    ))?;
    refused(&merge(&b, &a, &t)?, FormulaProvenanceUncertain);
    Ok(())
}
#[test]
fn deleted_row_and_edit_to_following_row() -> Result<()> {
    let b =
        sheet(&(row(1, &cell("A1", "1")) + &row(2, &cell("A2", "2")) + &row(3, &cell("A3", "3"))))?;
    let a = sheet(&(row(1, &cell("A1", "1")) + &row(2, &cell("A2", "3"))))?;
    let t = sheet(
        &(row(1, &cell("A1", "1")) + &row(2, &cell("A2", "2")) + &row(3, &cell("A3", "97"))),
    )?;
    let m = merge(&b, &a, &t)?;
    assert!(part(clean(&m)?, SHEET)?.contains(&cell("A2", "97")));
    let t = sheet(
        &(row(1, &cell("A1", "1")) + &row(2, &cell("A2", "99")) + &row(3, &cell("A3", "3"))),
    )?;
    refused(&merge(&b, &a, &t)?, DeletedTarget);
    Ok(())
}
#[test]
fn sheet_addition_and_native_id_collision() -> Result<()> {
    let first = row(1, &cell("A1", "1"));
    let b = sheet(&first)?;
    let make = |name: &str| {
        book(
            &[
                ("Data", SHEET, &first),
                (
                    name,
                    "xl/worksheets/sheet2.xml",
                    &row(1, &formula("A1", "Data!A1*3")),
                ),
            ],
            "",
        )
    };
    let a = make("More")?;
    let t = sheet(&row(1, &cell("A1", "12")))?;
    let m = merge(&b, &a, &t)?;
    assert!(part(clean(&m)?, "xl/worksheets/sheet2.xml")?.contains("<v>36</v>"));
    refused(&merge(&b, &a, &make("Different")?)?, StyleRenameCollision);
    Ok(())
}
#[test]
fn defined_names_are_live() -> Result<()> {
    let make = |n: &str, v: &str| {
        book(
            &[(
                "Data",
                SHEET,
                &row(1, &(cell("A1", v) + &formula("B1", "Total*3"))),
            )],
            &format!(r#"<definedName name="Total">{n}</definedName>"#),
        )
    };
    let b = make("Data!$A$1", "10")?;
    let a = make("Data!$A$1+1", "10")?;
    let t = make("Data!$A$1", "20")?;
    let m = merge(&b, &a, &t)?;
    assert!(part(clean(&m)?, SHEET)?.contains("Total*3</f><v>63</v>"));
    Ok(())
}
#[test]
fn calculation_chain_and_its_relationship_are_removed() -> Result<()> {
    let make = |v: &str| -> Result<Vec<u8>> {
        let f = &mut fuel();
        let data = sheet(&row(1, &(cell("A1", v) + &formula("B1", "A1*2"))))?;
        let mut p = Package::open(&data, &mut weavon_office_io::session(f))?;
        p.put_part(
            "xl/calcChain.xml",
            "application/xml",
            format!(r#"<calcChain xmlns="{X}"/>"#).as_bytes(),
            &mut weavon_office_io::session(f),
        )?;
        p.add_relationship(
            Some(BOOK),
            &format!("{REL}/calcChain"),
            "calcChain.xml",
            false,
            &mut weavon_office_io::session(f),
        )?;
        Ok(p.write_bytes(&mut weavon_office_io::session(f))?)
    };
    let b = make("4")?;
    let m = merge(&b, &make("9")?, &b)?;
    let out = clean(&m)?;
    assert!(
        Package::open(out, &mut weavon_office_io::session(&mut fuel()))?
            .part("xl/calcChain.xml")
            .is_none()
    );
    assert!(!part(out, "xl/_rels/workbook.xml.rels")?.contains("calcChain"));
    Ok(())
}
#[test]
fn colliding_shared_string_indexes_are_rebased() -> Result<()> {
    let make = |idx: &str, cell_id: &str| -> Result<Vec<u8>> {
        let data = if cell_id.is_empty() {
            String::new()
        } else {
            format!(r#"<c r="{cell_id}" t="s"><v>1</v></c>"#)
        };
        let rows = row(1, &(r#"<c r="A1" t="s"><v>0</v></c>"#.to_owned() + &data));
        let extra = if idx.is_empty() {
            String::new()
        } else {
            format!("<si><t>{idx}</t></si>")
        };
        with_part(
            &sheet(&rows)?,
            "xl/sharedStrings.xml",
            &format!(
                r#"<sst xmlns="{X}" count="1" uniqueCount="1"><si><t>Base</t></si>{extra}</sst>"#
            ),
        )
    };
    let m = merge(&make("", "")?, &make("Left", "B1")?, &make("Right", "C1")?)?;
    let out = clean(&m)?;
    let sst = part(out, "xl/sharedStrings.xml")?;
    assert!(sst.contains("Left") && sst.contains("Right") && sst.contains("uniqueCount=\"3\""));
    assert!(part(out, SHEET)?.contains(r#"r="C1" t="s"><v>2</v>"#));
    Ok(())
}

#[test]
fn concurrent_first_notes_get_distinct_joins() -> Result<()> {
    for family in ["comment", "footnote", "endnote"] {
        let doc = |at: usize, id: u32, body: &str| -> Result<Vec<u8>> {
            let mut xml = String::new();
            for i in 1..=2 {
                let r = if i == at {
                    format!(r#"<w:r><w:{family}Reference w:id="{id}"/></w:r>"#)
                } else {
                    String::new()
                };
                xml.push_str(&format!(
                    r#"<w:p w14:paraId="0000000{i}"><w:r><w:t>Text{i}</w:t></w:r>{r}</w:p>"#
                ));
            }
            let bytes = word(&xml)?;
            if at == 0 {
                return Ok(bytes);
            }
            let path = format!("word/{family}s.xml");
            let f = &mut fuel();
            let mut pkg = Package::open(&bytes, &mut weavon_office_io::session(f))?;
            let notes = format!(
                r#"<w:{family}s xmlns:w="{W}"><w:{family} w:id="{id}">{}</w:{family}></w:{family}s>"#,
                p(body)
            );
            pkg.put_part(
                &path,
                "application/xml",
                notes.as_bytes(),
                &mut weavon_office_io::session(f),
            )?;
            pkg.add_relationship(
                Some(DOC),
                &format!("{REL}/{family}s"),
                &format!("{family}s.xml"),
                false,
                &mut weavon_office_io::session(f),
            )?;
            Ok(pkg.write_bytes(&mut weavon_office_io::session(f))?)
        };
        let b = doc(0, 0, "")?;
        let m = merge(&b, &doc(1, 1, "alpha")?, &doc(2, 1, "beta")?)?;
        let output = clean(&m)?;
        let xml = part(output, DOC)?;
        let notes = part(output, &format!("word/{family}s.xml"))?;
        for i in 1..=2 {
            assert!(
                xml.contains(&format!(r#"{family}Reference w:id="{i}""#)),
                "{xml}"
            );
            assert!(
                notes.contains(&format!(r#"<w:{family} w:id="{i}""#)),
                "{notes}"
            );
        }
        assert!(notes.contains("alpha") && notes.contains("beta"));
        let one = doc(1, 1, "alpha")?;
        let renumbered = doc(1, 8, "alpha")?;
        let m = merge(&one, &renumbered, &one)?;
        assert_eq!(part(clean(&m)?, DOC)?, part(&one, DOC)?);
        assert!(m.report.dispositions.is_empty())
    }
    Ok(())
}
#[test]
fn independent_hyperlinks_with_the_same_branch_id() -> Result<()> {
    let make = |at: usize, link: &str| -> Result<Vec<u8>> {
        let b = word(&(p("A") + &p("B")))?;
        if at == 0 {
            return Ok(b);
        }
        let f = &mut fuel();
        let mut pkg = Package::open(&b, &mut weavon_office_io::session(f))?;
        let id = pkg.add_relationship(
            Some(DOC),
            &format!("{REL}/hyperlink"),
            link,
            true,
            &mut weavon_office_io::session(f),
        )?;
        let run = format!(
            r#"<w:p><w:hyperlink r:id="{id}"><w:r><w:t>New{at}</w:t></w:r></w:hyperlink></w:p>"#
        );
        let xml = part(&b, DOC)?.replace(&p(if at == 1 { "A" } else { "B" }), &run);
        pkg.replace_parts(&[(DOC, xml.as_bytes())], &mut weavon_office_io::session(f))?;
        Ok(pkg.write_bytes(&mut weavon_office_io::session(f))?)
    };
    let m = merge(
        &make(0, "")?,
        &make(1, "https://a.test/")?,
        &make(2, "https://b.test/")?,
    )?;
    let out = clean(&m)?;
    let pkg = Package::open(out, &mut weavon_office_io::session(&mut fuel()))?;
    let rel = pkg.relationships(Some(DOC)).ok_or(Error::InvalidOffice)?;
    assert_eq!(rel.links().len(), 2);
    assert_eq!(
        rel.get("rId2").map(|r| r.target.as_str()),
        Some("https://b.test/")
    );
    assert!(part(out, DOC)?.contains(r#"r:id="rId2""#));
    Ok(())
}
#[test]
fn branches_can_create_different_cells_in_one_new_row() -> Result<()> {
    let b = sheet(&row(1, &cell("A1", "8")))?;
    let a = sheet(&(row(1, &cell("A1", "8")) + &row(2, &cell("B2", "18"))))?;
    let t = sheet(&(row(1, &cell("A1", "8")) + &row(2, &cell("C2", "21"))))?;
    let m = merge(&b, &a, &t)?;
    assert!(part(clean(&m)?, SHEET)?.contains(&(cell("B2", "18") + &cell("C2", "21"))));
    Ok(())
}
#[test]
fn divergent_defined_name_renames_are_not_two_new_names() -> Result<()> {
    let make = |name: &str| {
        book(
            &[("Data", SHEET, &row(1, &cell("A1", "8")))],
            &format!(r#"<definedName name="{name}">Data!$A$1</definedName>"#),
        )
    };
    refused(
        &merge(&make("Total")?, &make("First")?, &make("Second")?)?,
        StyleRenameCollision,
    );
    Ok(())
}
#[test]
fn no_new_dangling_relationship_references() -> Result<()> {
    let b = word(&p("Base"))?;
    let a = word(
        r#"<w:p><w:hyperlink r:id="rId7"><w:r><w:t>Dangling</w:t></w:r></w:hyperlink></w:p>"#,
    )?;
    refused(&merge(&b, &a, &b)?, DeletedTarget);
    Ok(())
}
#[test]
fn stale_reference_is_reserved_and_opaque_metadata_survives() -> Result<()> {
    let b =
        word(r#"<w:p><w:hyperlink r:id="rId7"><w:r><w:t>Link</w:t></w:r></w:hyperlink></w:p>"#)?;
    let b = with_part(&b, "docProps/app.xml", "<app/>")?;
    let b = zip::Index::open(&b, &mut fuel())?.write_replacing(
        "docProps/app.xml",
        b"<!DOCTYPE app><app/>",
        &mut fuel(),
    )?;
    let m = merge(&b, &b, &b)?;
    let out = clean(&m)?;
    assert_eq!(
        zip::Index::open(&b, &mut fuel())?.local_record("docProps/app.xml"),
        zip::Index::open(out, &mut fuel())?.local_record("docProps/app.xml")
    );
    Ok(())
}
#[test]
fn spreadsheet_budget_and_resolution_boundaries() -> Result<()> {
    let (b, mut opts) = resolutions()?;
    opts.resolutions[1].authority = Authority::DeterministicRule;
    assert!(matches!(
        merge_with(&b, &b, &b, &opts),
        Err(Error::InvalidResolution)
    ));
    opts.resolutions[1].authority = Authority::SourceInherited;
    if let StructuralOp::SetAltText { alt_text, .. } = &mut opts.resolutions[1].op {
        *alt_text = " Image ".into()
    }
    assert!(matches!(
        merge_with(&b, &b, &b, &opts),
        Err(Error::InvalidResolution)
    ));
    opts.limits.bytes = 128;
    assert!(matches!(
        merge_with(&b, &b, &b, &opts),
        Err(Error::Budget(_))
    ));
    Ok(())
}

#[test]
fn sort_permutation_detects_an_overwritten_key() -> Result<()> {
    let make = |a: &str, b: &str| sheet(&(row(1, &cell("A1", a)) + &row(2, &cell("A2", b))));
    let m = merge(&make("9", "4")?, &make("4", "9")?, &make("12", "4")?)?;
    refused(&m, StaticCopyMutated);
    Ok(())
}
#[test]
fn explicit_copy_provenance_on_a_frozen_sort_key() -> Result<()> {
    let b = sheet(&row(1, &cell("A1", "8")))?;
    let a = sheet(&row(1, &cell("A1", "18")))?;
    let t = sheet(&row(1, &(cell("A1", "8") + &cell("B1", "1"))))?;
    let address = |col| Address {
        sheet_id: 1,
        cell: weavon_xlsx_calc_core::CellPos::new(0, col),
    };
    let opts = Options {
        copies: vec![StaticCopy {
            side: Side::Theirs,
            source: address(0),
            destination: address(1),
        }],
        ..Options::default()
    };
    refused(&merge_with(&b, &a, &t, &opts)?, StaticCopyMutated);
    clean(&merge(&b, &a, &t)?)?;
    Ok(())
}
#[test]
fn structured_reference_uses_the_table_column_not_the_cached_result() -> Result<()> {
    let make = |a: &str, b: &str| -> Result<Vec<u8>> {
        let values = row(
            2,
            &(cell("A2", a) + &cell("B2", b) + &formula("C2", "Ledger[[#This Row],[Price]]*B2")),
        );
        let f = &mut fuel();
        let sheet_bytes = sheet(&values)?;
        let mut pkg = Package::open(&sheet_bytes, &mut weavon_office_io::session(f))?;
        let table = format!(
            r#"<table xmlns="{X}" id="1" displayName="Ledger" ref="A1:C2"><tableColumns count="3"><tableColumn id="1" name="Price"/><tableColumn id="2" name="Count"/><tableColumn id="3" name="Total"/></tableColumns></table>"#
        );
        pkg.put_part(
            "xl/tables/table1.xml",
            "application/xml",
            table.as_bytes(),
            &mut weavon_office_io::session(f),
        )?;
        pkg.add_relationship(
            Some(SHEET),
            &format!("{REL}/table"),
            "../tables/table1.xml",
            false,
            &mut weavon_office_io::session(f),
        )?;
        Ok(pkg.write_bytes(&mut weavon_office_io::session(f))?)
    };
    let m = merge(&make("6", "10")?, &make("8", "10")?, &make("6", "11")?)?;
    assert!(part(clean(&m)?, SHEET)?.contains("Ledger[[#This Row],[Price]]*B2</f><v>88</v>"));
    Ok(())
}
#[test]
fn column_deletion_shifts_the_surviving_target() -> Result<()> {
    let b = sheet(&row(
        1,
        &(cell("A1", "1") + &cell("B1", "2") + &cell("C1", "3")),
    ))?;
    let a = sheet(&row(1, &(cell("A1", "1") + &cell("B1", "3"))))?;
    let t = sheet(&row(
        1,
        &(cell("A1", "1") + &cell("B1", "2") + &cell("C1", "16")),
    ))?;
    let m = merge(&b, &a, &t)?;
    let xml = part(clean(&m)?, SHEET)?;
    assert!(xml.contains(&cell("B1", "16")) && !xml.contains("C1"));
    Ok(())
}
#[test]
fn deleted_precedent_of_a_new_formula_is_a_conflict() -> Result<()> {
    let b = sheet(&(row(1, &cell("A1", "5")) + &row(2, &cell("A2", "12"))))?;
    let a = sheet(&row(1, &cell("A1", "12")))?;
    let t =
        sheet(&(row(1, &cell("A1", "5")) + &row(2, &(cell("A2", "12") + &formula("B2", "A1*2")))))?;
    refused(&merge(&b, &a, &t)?, DeletedTarget);
    Ok(())
}
#[test]
fn conflict_does_not_claim_independent_edits() -> Result<()> {
    let doc = |a: &str, b: &str| word(&(p(a) + &p(b)));
    let m = merge(
        &doc("A", "B")?,
        &doc("left", "independent")?,
        &doc("right", "B")?,
    )?;
    refused(&m, OrderDivergence);
    assert_eq!(m.report.conflicts[0].stable_identities.len(), 1);
    assert_eq!(m.report.conflicts[0].conflicting_edit_ids.len(), 2);
    Ok(())
}
#[test]
fn references_to_an_already_missing_media_target_remain_inert() -> Result<()> {
    let doc = word(&p("Caption"))?;
    let f = &mut fuel();
    let mut pkg = Package::open(&doc, &mut weavon_office_io::session(f))?;
    pkg.add_relationship(
        Some(DOC),
        &format!("{REL}/image"),
        "media/pixel.png",
        false,
        &mut weavon_office_io::session(f),
    )?;
    let bytes = pkg.write_bytes(&mut weavon_office_io::session(f))?;
    let rel = "word/_rels/document.xml.rels";
    let xml = part(&bytes, rel)?.replace("pixel.png", "gone.png");
    let b = zip::Index::open(&bytes, f)?.write_replacing(rel, xml.as_bytes(), f)?;
    let xml = part(&b, DOC)?.replace("Caption", "Updated");
    let a = zip::Index::open(&b, f)?.write_replacing(DOC, xml.as_bytes(), f)?;
    let m = merge(&b, &a, &b)?;
    let output = clean(&m)?;
    assert_eq!(
        zip::Index::open(output, f)?.local_record(rel),
        zip::Index::open(&b, f)?.local_record(rel)
    );
    assert!(matches!(
        Package::open(output, &mut weavon_office_io::session(f))?
            .relationships(Some(DOC))
            .and_then(|r| r.get("rId1"))
            .map(|r| &r.resolved),
        Some(weavon_opc_kernel::opc::Target::Missing)
    ));
    Ok(())
}
#[test]
fn deterministic_bytes_and_separate_replay_fuel() -> Result<()> {
    let first = shifted()?;
    let next = shifted()?;
    assert_eq!(clean(&first)?, clean(&next)?);
    assert_eq!(first.report.canonical_json(), next.report.canonical_json());
    assert!(
        first
            .inputs
            .iter()
            .chain(&first.replays)
            .all(|u| u.steps > 0 && u.bytes > 0)
    );
    Ok(())
}

#[test]
fn same_branch_local_paragraph_identifier_cannot_leak_into_output_twice() -> Result<()> {
    let para = |id: u32, text: &str| {
        format!(r#"<w:p w14:paraId="{id:08x}"><w:r><w:t>{text}</w:t></w:r></w:p>"#)
    };
    let base = para(1, "A") + &para(2, "B");
    let ours = para(3, "Ours") + &base;
    let theirs = base.clone() + &para(3, "Theirs");
    refused(
        &merge(&word(&base)?, &word(&ours)?, &word(&theirs)?)?,
        MoveAnchorCollision,
    );
    Ok(())
}
#[test]
fn freeze_of_a_stale_cached_value_cannot_mask_source_change() -> Result<()> {
    let make = |v: &str| sheet(&row(1, &(cell("A1", v) + &formula("B1", "A1*10"))));
    let t = sheet(&row(1, &(cell("A1", "4") + &cell("B1", "9999"))))?;
    refused(&merge(&make("4")?, &make("5")?, &t)?, StaticCopyMutated);
    Ok(())
}
#[test]
fn independent_defined_names_survive_both_orders() -> Result<()> {
    let make = |names: &str| book(&[("Data", SHEET, &row(1, &cell("A1", "10")))], names);
    let a = make(r#"<definedName name="Cost">Data!$A$1</definedName>"#)?;
    let t = make(r#"<definedName name="Tax">Data!$A$1*0.1</definedName>"#)?;
    let m = merge(&make("")?, &a, &t)?;
    let xml = part(clean(&m)?, BOOK)?;
    assert!(xml.contains("Cost") && xml.contains("Tax"));
    Ok(())
}
#[test]
fn whitespace_in_an_unedited_sheet_preserves_the_local_record() -> Result<()> {
    let x = sheet(&format!(
        "\n{}\n{}\n",
        row(1, "\n<c r=\"A1\"><v>1</v></c>\n"),
        row(2, &cell("A2", "7"))
    ))?;
    let m = merge(&x, &x, &x)?;
    assert_eq!(part(clean(&m)?, SHEET)?, part(&x, SHEET)?);
    Ok(())
}

#[test]
fn complete_copy_evidence_distinguishes_typed_values_from_pastes() -> Result<()> {
    let b = sheet(&row(1, &cell("A1", "8")))?;
    let a = sheet(&row(1, &cell("A1", "18")))?;
    let t = sheet(&row(1, &(cell("A1", "8") + &cell("B1", "8"))))?;
    let mut opts = Options {
        copy_log_complete: true,
        ..Options::default()
    };
    let entered = merge_with(&b, &a, &t, &opts)?;
    let xml = part(clean(&entered)?, SHEET)?;
    assert!(xml.contains(&cell("A1", "18")) && xml.contains(&cell("B1", "8")));
    let address = |col| Address {
        sheet_id: 1,
        cell: weavon_xlsx_calc_core::CellPos::new(0, col),
    };
    opts.copies.push(StaticCopy {
        side: Side::Theirs,
        source: address(0),
        destination: address(1),
    });
    refused(&merge_with(&b, &a, &t, &opts)?, StaticCopyMutated);
    Ok(())
}
