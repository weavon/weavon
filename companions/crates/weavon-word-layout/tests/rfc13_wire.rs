pub mod common;
use common::*;
use weavon_base::{BudgetError, Fuel};
use weavon_flow::{ChooserKind, Freshness, LayoutDocument, LayoutProfile, WordCompatVersion};
use weavon_word_layout::*;

#[test]
fn round_trip_each_version_and_reject_optimization() {
    for (n, version) in [
        (12, WordCompatVersion::Word2007),
        (14, WordCompatVersion::Word2010),
        (15, WordCompatVersion::Word2013),
    ] {
        let bytes = doc(
            &format!(
                "<w:p>{}<w:r><w:t>here</w:t></w:r></w:p>{}",
                anchor(1, "Square", 90, 30, 0, 0),
                p("a").repeat(70)
            ),
            &format!(
                "{}<w:noLeading/><w:noLeading/><w:usePrinterMetrics/>",
                mode(n)
            ),
            &[],
        );
        let r = render(&bytes);
        let json = std::str::from_utf8(&r.rfc13_json).unwrap();
        let d = LayoutDocument::from_json_verified(json, &mut default_fuel()).unwrap();
        assert_eq!(d.to_json(&mut default_fuel()).unwrap(), json);
        assert_eq!(
            (d.profile, d.chooser_kind, d.freshness),
            (
                LayoutProfile::WordReplay,
                ChooserKind::Replay,
                Freshness::Exact
            )
        );
        assert!(d.optimum_certificate_digest_sha256.is_none());
        assert!(d.page_count >= 2);
        assert!(
            d.pages[0].boundary_in.is_flushed()
                && d.pages.last().unwrap().boundary_out.is_flushed()
        );
        let c = d.word_replay_config.unwrap();
        assert_eq!(c.compat_version, version);
        assert_eq!(c.anchored_drawing_count, Some(1));
        assert!(c.compat_flags.windows(2).all(|p| p[0] < p[1]));
        assert_eq!(c.anchor_resolution_policy, "word_single_pass_replay");
        assert!(
            LayoutDocument::from_json_verified(
                &json.replace("\"replay\"", "\"optimize\""),
                &mut default_fuel()
            )
            .is_err()
        );
    }
}
#[test]
fn budget_and_page_limit_errors_balance_depth() {
    let bytes = doc(&(p("text").repeat(5) + &page(100, 18)), "", &[]);
    for mut fuel in [
        Fuel::new(0, 1000000, 96),
        Fuel::new(1000000, 0, 96),
        Fuel::new(1000000, 1000000, 0),
    ] {
        let result = layout_docx(
            &bytes,
            &WordLayoutConfig::default(),
            &mut Metrics,
            &mut Shapes,
            &mut fuel,
        );
        assert!(matches!(
            result,
            Err(WordLayoutError::Budget(
                BudgetError::BytesExhausted
                    | BudgetError::StepsExhausted
                    | BudgetError::DepthExceeded
            ))
        ));
        assert_eq!(fuel.depth(), 0);
    }
    let mut fuel = default_fuel();
    assert!(matches!(
        layout_docx(
            &bytes,
            &WordLayoutConfig {
                max_pages: 1,
                ..Default::default()
            },
            &mut Metrics,
            &mut Shapes,
            &mut fuel
        ),
        Err(WordLayoutError::TooManyPages { limit: 1 })
    ));
    assert_eq!(fuel.depth(), 0);
}
#[test]
fn digest_includes_paint_and_text() {
    let a = run(&p("red"), "");
    let b = run(&p("bed"), "");
    assert_eq!(a.replay.lines, b.replay.lines);
    assert_ne!(a.page_atoms_digest, b.page_atoms_digest);
    assert_eq!(a.page_atoms_digest, run(&p("red"), "").page_atoms_digest);
}
#[test]
fn fields_notes_columns_headers_and_footers() {
    let rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="h" Target="header1.xml" Type="{R}/header"/><Relationship Id="f" Target="footer1.xml" Type="{R}/footer"/></Relationships>"#
    );
    let header = format!(r#"<w:hdr xmlns:w="{W}">{}</w:hdr>"#, p("head"));
    let footer = format!(
        r#"<w:ftr xmlns:w="{W}"><w:p><w:fldSimple w:instr="PAGE">{}</w:fldSimple></w:p></w:ftr>"#,
        p("9")
    );
    let foot = format!(
        r#"<w:footnotes xmlns:w="{W}"><w:footnote w:id="1">{}</w:footnote></w:footnotes>"#,
        p("foot")
    );
    let end = format!(
        r#"<w:endnotes xmlns:w="{W}"><w:endnote w:id="2">{}</w:endnote></w:endnotes>"#,
        p("end")
    );
    let body = r#"<w:p><w:bookmarkStart w:name="A"/><w:r><w:t>abc</w:t><w:footnoteReference w:id="1"/><w:br w:type="column"/><w:t>def</w:t><w:endnoteReference w:id="2"/></w:r></w:p><w:p><w:fldSimple w:instr="NUMPAGES"><w:r><w:t>9</w:t></w:r></w:fldSimple><w:fldSimple w:instr="PAGEREF A"><w:r><w:t>7</w:t></w:r></w:fldSimple></w:p><w:sectPr><w:headerReference r:id="h"/><w:footerReference r:id="f"/><w:cols w:num="2"/></w:sectPr>"#;
    let bytes = doc(
        body,
        "",
        &[
            ("word/_rels/document.xml.rels", &rels),
            ("word/header1.xml", &header),
            ("word/footer1.xml", &footer),
            ("word/footnotes.xml", &foot),
            ("word/endnotes.xml", &end),
        ],
    );
    let r = render(&bytes);
    assert!(r.replay.lines[1].x_left_sp > r.replay.lines[0].x_left_sp);
    for kind in [
        AtomKind::Header,
        AtomKind::Footer,
        AtomKind::Footnote,
        AtomKind::Endnote,
    ] {
        assert!(r.atoms.iter().any(|a| a.kind == kind));
    }
    assert_eq!(r.fields.len(), 3);
    assert!(
        r.fields
            .iter()
            .all(|v| v.state == FieldState::Live && v.value == "1")
    );
    let r = layout_docx(
        &bytes,
        &WordLayoutConfig {
            recompute_stale_fields: false,
            ..Default::default()
        },
        &mut Metrics,
        &mut Shapes,
        &mut default_fuel(),
    )
    .unwrap();
    assert!(
        r.fields
            .iter()
            .all(|v| v.state == FieldState::Stale && v.value == v.cached)
    );
}

#[test]
fn paint_order_restarts_and_geometry_binds_blank_space() {
    let body = format!(
        "<w:p>{}<w:r><w:t>A</w:t><w:br w:type=\"page\"/><w:t>B</w:t></w:r></w:p>{}<w:p><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></w:p>",
        anchor(1, "None", 12, 12, 0, 0),
        table(false, 1, 20)
    );
    let a = run(&format!("{body}{}", page(240, 220)), "");
    let b = run(&format!("{body}{}", page(240, 280)), "");
    assert_eq!(a.atoms, b.atoms);
    assert_ne!(a.page_atoms_digest, b.page_atoms_digest);
    for p in &a.replay.pages {
        let mut count = 0;
        for (at, atom) in a.atoms.iter().filter(|a| a.page == p.page).enumerate() {
            assert_eq!(atom.paint_order, at as u64);
            let [left, top, right, bottom] = atom.bbox_pt();
            assert!(left <= right && top <= bottom);
            count += 1;
        }
        assert!(count > 0);
    }
    for kind in [
        AtomKind::Text,
        AtomKind::Drawing,
        AtomKind::Table,
        AtomKind::Math,
    ] {
        assert!(a.atoms.iter().any(|a| a.kind == kind));
    }
    for (from, to) in [
        ("shape", "other"),
        ("row0", "row1"),
        (">x<", ">y<"),
        (">A<", ">Z<"),
    ] {
        let changed = run(&format!("{}{}", body.replace(from, to), page(240, 220)), "");
        assert_ne!(a.page_atoms_digest, changed.page_atoms_digest);
    }
}
