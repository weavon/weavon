use super::common::*;
use weavon_cos::{CosDoc, CosLimits, FillOptions, FillValue, fill_form};
use weavon_trust::{FindingKind as Kind, SignatureKind};

const PLACE: &str = "/Rect[72 400 272 420]/F 4";

fn form_with(field: &str) -> Vec<u8> {
    let mut base = Base::form();
    base.set(
        NAME_FIELD,
        &format!("<</Type/Annot/Subtype/Widget/T(name){field}>>"),
    );
    sign(&base.build())
}

fn with_look(signed: &[u8], value: &str, content: &str) -> Vec<Kind> {
    findings(&update(signed, |u| {
        let resources = "/Resources<</Font<</F1 5 0 R/F0<</Type/Font/Subtype/Type0\
             /BaseFont/A/Encoding/Identity-H>>/F3<</Type/Font/Subtype/Type3/Encoding\
             <</Differences[65/A]>>>>>>/ExtGState<</None<</ca 0>>/Screen<</BM/Screen>>>>>>";
        let entries = format!("<</Type/XObject/Subtype/Form/BBox[0 0 200 20]{resources}>>");
        let look = u.add_stream(&entries, content);
        u.edit(NAME_FIELD, &format!("<</V{value}/AP<</N {look}>>>>"));
    }))
}

#[test]
fn a_field_shows_its_value_and_nothing_else() {
    let signed = form_with(&format!("/FT/Tx{PLACE}"));
    let shows = |value: &str, content: &str| with_look(&signed, value, content);
    for content in [
        "/Tx BMC q 2 2 196 16 re W n BT /F1 12 Tf 0 g 2 5 Td (not approved) Tj ET Q EMC",
        "BT /F1 12 Tf 1 0 0 1 2 5 Tm [(not) -278 (appr) 20 (oved)] TJ ET",
        "BT /F1 12 Tf 30 5 Td (approved) Tj -28 0 Td (not ) Tj ET",
        "0 0 0.5 rg 0 0 200 20 re f BT /F1 12 Tf 1 g 2 5 Td (not approved) Tj ET",
        "1 g 0 0 200 20 re f 0 G 0.5 0.5 199 19 re S BT /F1 12 Tf 0 g 2 5 Td (not approved) Tj ET",
    ] {
        assert_eq!(shows("(not approved)", content), [], "{content}");
    }
    for content in [
        "BT /F1 12 Tf 2 5 Td 1 g (not ) Tj 0 g (approved) Tj ET",
        "BT /F1 12 Tf 500 500 Td (not ) Tj -498 -495 Td (approved) Tj ET",
        "BT /F1 12 Tf 2 5 Td 3 Tr (not ) Tj 0 Tr (approved) Tj ET",
        "BT /F1 12 Tf 2 5 Td 0.95 g (not ) Tj 0 g (approved) Tj ET",
        "BT /F1 12 Tf 2 5 Td /None gs (not approved) Tj ET",
        "BT /F1 12 Tf 2 5 Td /Screen gs (not approved) Tj ET",
        "BT /F1 0.1 Tf 2 5 Td (not ) Tj /F1 12 Tf (approved) Tj ET",
        "BT /F1 12 Tf 2 5 Td 0 Tz (not ) Tj 100 Tz (approved) Tj ET",
        "BT /F1 12 Tf 2 5 Td 900 Ts (not ) Tj 0 Ts (approved) Tj ET",
        "BT /F1 12 Tf 2 5 Td [(n) -90000 (ot ) 90000 (approved)] TJ ET",
        "BT /F1 12 Tf 2 5 Td (n) Tj 900 Tc (ot) Tj 0 Tc 2 5 Td (approved) Tj ET",
        "BT /F1 12 Tf 2 5 Td (approved) Tj 197 0 Td (not) Tj ET",
        "q 2 2 1 1 re W n BT /F1 12 Tf 22 5 Td (not ) Tj ET Q BT /F1 12 Tf 2 5 Td (approved) Tj ET",
        "BT /F1 12 Tf 2 5 Td (not ) Tj ET 1 g 0 0 22 20 re f 0 g BT /F1 12 Tf 25 5 Td (approved) Tj ET",
        "/OC /L BDC BT /F1 12 Tf 2 5 Td (not approved) Tj ET EMC",
    ] {
        let found = shows("(not approved)", content);
        assert!(
            found.contains(&Kind::FieldAppearance),
            "{content}, {found:?}"
        );
    }
    for content in [
        "BT /F0 12 Tf 2 5 Td <0001> Tj ET",
        "BT /F3 12 Tf 2 5 Td (A) Tj ET",
        "BT /Other 12 Tf 2 5 Td (A) Tj ET",
        "",
    ] {
        let found = shows("(A)", content);
        assert!(
            found.contains(&Kind::FieldAppearance),
            "{content}, {found:?}"
        );
    }
}

#[test]
fn a_signed_background_does_not_permit_a_different_text() {
    let mut base = Base::form();
    base.set(
        NAME_FIELD,
        "<</Type/Annot/Subtype/Widget/FT/Tx/T(name)/Rect[70 690 270 710]/F 4/AP<</N 23 0 R>>>>",
    );
    let box_look = look(200, 20);
    base.stream(23, &box_look[2..box_look.len() - 2], "1 g 0 0 200 20 re f");
    let signed = sign(&base.build());
    let background = "1 g 0 0 200 20 re f";
    let shows =
        |value: &str, text: &str| with_look(&signed, value, &format!("{background} {text}"));
    let text = "BT /F1 12 Tf 0 g 2 5 Td (Accept) Tj ET";
    assert_eq!(shows("(Accept)", text), []);
    for (value, text) in [
        ("(Accept)", "BT /F0 12 Tf 0 g 2 5 Td (Reject) Tj ET"),
        (
            "(not approved)",
            "BT /F1 12 Tf 2 5 Td 1 g (not ) Tj 0 g (approved) Tj ET",
        ),
    ] {
        assert_eq!(shows(value, text), [Kind::FieldAppearance], "{text}");
    }
}

#[test]
fn a_field_shows_each_character_of_its_value() {
    let signed = form_with(&format!("/FT/Tx{PLACE}"));
    let shows = |value: &str, text: &str| {
        let content = format!("BT /F1 12 Tf 0 g 2 5 Td {text} Tj ET");
        with_look(&signed, value, &content)
    };
    for (value, text) in [
        ("(100 \\240)", "(100 \\200)"),
        ("<FEFF003100300030002020AC>", "(100 \\200)"),
        ("(\\243 100)", "(\\243 100)"),
        ("(Ren\\351e)", "(Ren\\351e)"),
        ("(Ann\\220s 1 \\205 2)", "(Ann\\222s 1 \\226 2)"),
    ] {
        assert_eq!(shows(value, text), [], "{value} {text}");
    }
    for (value, text) in [
        ("(100 \\200)", "(100 \\243)"),
        ("(100 \\240)", "(100 \\243)"),
        ("(100 \\240)", "(100 \\245)"),
        ("(100 \\240)", "(100)"),
        ("(Ren\\351e)", "(Ren\\350e)"),
    ] {
        let found = shows(value, text);
        assert_eq!(found, [Kind::FieldAppearance], "{value} {text}");
    }

    let with_remapped_ascii = |value: &str, text: &str| {
        findings(&update(&signed, |u| {
            let resources = "/Resources<</Font<</F2<</Type/Font/Subtype/Type1\
                /BaseFont/Helvetica/Encoding<</Type/Encoding/Differences[65/B]>>>>>>>>";
            let entries = format!("<</Type/XObject/Subtype/Form/BBox[0 0 200 20]{resources}>>");
            let content = format!("BT /F2 12 Tf 0 g 2 5 Td ({text}) Tj ET");
            let look = u.add_stream(&entries, &content);
            u.edit(NAME_FIELD, &format!("<</V({value})/AP<</N {look}>>>>"));
        }))
    };
    assert_eq!(with_remapped_ascii("B", "A"), []);
    assert_eq!(with_remapped_ascii("A", "A"), [Kind::FieldAppearance]);
}

#[test]
fn a_reader_that_draws_the_values_shows_the_signed_ones() {
    let look = look(200, 20);
    let with_text = |value: &str, text: &str| {
        let mut base = Base::form();
        base.add(NAME_FIELD, &format!("/V({value})/AP<</N 23 0 R>>"));
        let content = format!("BT /F1 12 Tf 2 5 Td ({text}) Tj ET");
        base.stream(23, &look[2..look.len() - 2], &content);
        sign(&base.build())
    };
    let turn_on = |file: &[u8]| {
        findings(&update(file, |u| {
            u.edit(ACRO_FORM, "<</NeedAppearances true>>")
        }))
    };
    assert_eq!(turn_on(&with_text("100 EUR", "100 EUR")), []);
    assert_eq!(
        turn_on(&with_text("9999 EUR", "100 EUR")),
        [Kind::FieldAppearance]
    );
    let changed = update(&with_text("100 EUR", "100 EUR"), |u| {
        u.edit(NAME_FIELD, "<</V(9999 EUR)>>");
        u.edit(ACRO_FORM, "<</NeedAppearances true>>");
    });
    assert_eq!(findings(&changed), [Kind::FieldAppearance]);
}

#[test]
fn the_other_looks_of_a_field_show_its_value() {
    let signed = form_with(&format!("/FT/Tx{PLACE}"));
    let with_state = |state: &str, text: &str| {
        findings(&update(&signed, |u| {
            let normal = u.add_stream(&look(200, 20), "BT /F1 12 Tf 2 5 Td (Bob) Tj ET");
            let content = format!("BT /F1 12 Tf 2 5 Td ({text}) Tj ET");
            let other = u.add_stream(&look(200, 20), &content);
            let looks = format!("<</V(Bob)/AP<</N {normal}/{state} {other}>>>>");
            u.edit(NAME_FIELD, &looks);
        }))
    };
    for state in ["R", "D"] {
        assert_eq!(with_state(state, "Bob"), [], "{state}");
        assert_eq!(with_state(state, "Ann"), [Kind::FieldAppearance], "{state}");
    }
}

#[test]
fn a_list_shows_its_choice() {
    let signed = form_with("/FT/Ch/Opt[(Accept)[(no)(Reject)](Wait)]/Rect[72 360 272 420]/F 4");
    let shows = |value: &str, content: &str| {
        findings(&update(&signed, |u| {
            let look = u.add_stream(&look(200, 60), content);
            u.edit(NAME_FIELD, &format!("<</V{value}/AP<</N {look}>>>>"));
        }))
    };
    let lines = "BT /F1 12 Tf 0 g 2 45 Td (Accept) Tj 0 -14 Td (Reject) Tj 0 -14 Td (Wait) Tj ET";
    let mark = |y: usize| format!("0.6 0.75 0.85 rg 0 {y} 200 14 re f {lines}");
    assert_eq!(shows("(Accept)", &mark(42)), []);
    assert_eq!(shows("(no)", &mark(28)), []);
    assert_eq!(shows("[(Accept)]", &mark(42)), []);
    for (value, content) in [
        ("(Accept)", "BT /F1 12 Tf 0 g 2 45 Td (Reject) Tj ET"),
        ("(Accept)", "BT /F1 12 Tf 0 g 2 45 Td (Accept now) Tj ET"),
        ("(Accept)", &mark(28)),
        ("(no)", &mark(42)),
        ("(Accept)", lines),
    ] {
        let found = shows(value, content);
        assert_eq!(found, [Kind::FieldAppearance], "{value} {content}");
    }
}

#[test]
fn the_values_that_a_program_draws_are_clean() {
    let long =
        "The seller sends each part of the machine to the buyer in the first week. ".repeat(9);
    let text = |value: &str| FillValue::Text(value.to_string());
    let tall = "/Rect[72 380 272 420]/F 4";
    for (field, value) in [
        (format!("/FT/Tx{PLACE}"), text("Zo\u{EB} pays 100 \u{20AC}")),
        (format!("/FT/Tx/Ff 4096{tall}"), text(&long)),
        (format!("/FT/Tx/Ff 4096{tall}"), text("one\ntwo\n\nthree")),
        (format!("/FT/Tx/Q 1/DA(/F1 12 Tf 0 g){PLACE}"), text(&long)),
        (format!("/FT/Tx/Q 2/DA(/F1 12 Tf 0 g){PLACE}"), text(&long)),
        (format!("/FT/Tx/Q 2{PLACE}"), text("1,000.00")),
        (
            format!("/FT/Tx/Ff 16777216/MaxLen 8{PLACE}"),
            text("12345678"),
        ),
        (
            "/FT/Tx/MK<</R 90>>/Rect[72 380 92 580]/F 4".to_string(),
            text("Ann Smith"),
        ),
        (
            format!("/FT/Tx/DA(/F1 12 Tf 1 g)/MK<</BG[0 0 0.5]/BC[0]>>{PLACE}"),
            text("Ann Smith"),
        ),
        (
            format!("/FT/Ch/Opt[(Accept)(Reject)(Wait)(Stop)(Go)]{tall}"),
            FillValue::Select("Reject".to_string()),
        ),
    ] {
        let signed = form_with(&field);
        let source = weavon_core::byte_source::SliceSource(&signed[..]);
        let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
        let mut out = Vec::new();
        fill_form(&doc, &[("name", value)], &FillOptions::default(), &mut out).unwrap();
        assert_eq!(findings(&out), [], "{field}");
        let twice = sign_as(&out, "second", SignatureKind::Approval);
        assert_eq!(findings(&twice), [], "{field}");
    }
}
