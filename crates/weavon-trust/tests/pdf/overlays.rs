use super::common::*;
use weavon_trust::FindingKind as Kind;

const OVER_TEXT: &str = "/Rect[70 690 320 716]";
const EMPTY: &str = "/Rect[70 90 320 116]";

fn with_annotation(annotation: &str) -> Vec<Kind> {
    findings(&update(&sign(&Base::contract().build()), |u| {
        u.annotate(PAGE_1, &format!("<</Type/Annot/F 4{annotation}>>"));
    }))
}

fn with_stamps(count: usize, place: &str, content: &str) -> Vec<Kind> {
    let mut file = sign(&Base::contract().build());
    for _ in 0..count {
        file = update(&file, |u| {
            let (one, hundred) = (u.add("1.0"), u.add("100.0"));
            let profile = u.add_stream("<</N 1/Alternate/DeviceGray>>", "profile");
            let resources = format!(
                "/Resources<</Font<</F1 5 0 R/F2<</Type/Font/Subtype/Type1/BaseFont/ZapfDingbats>>\
                 >>/XObject<</I 8 0 R>>/ColorSpace<</Gray[/ICCBased {profile}]>>/ExtGState<<\
                 /Mark<</BM/Multiply>>/Half<</ca 0.5>>/Full<</ca 1>>/Solid<</ca {one}>>\
                 /Veil<</ca 0.6>>/Below<</ca -10.0>>/Thin<</LW 1>>/Wide<</LW {hundred}>>>>>>"
            );
            let entries = format!("<</Type/XObject/Subtype/Form/BBox[0 0 250 26]{resources}>>");
            let look = u.add_stream(&entries, content);
            u.annotate(
                PAGE_1,
                &format!("<</Type/Annot/Subtype/Stamp/F 4{place}/AP<</N {look}>>>>"),
            );
        });
    }
    findings(&file)
}

#[test]
fn a_new_annotation_has_a_type_of_the_standard() {
    let annotation = |entries: &str| with_annotation(&format!("{entries}{EMPTY}"));
    assert_eq!(annotation("/Subtype/Square"), []);
    assert_eq!(annotation("/Subtype/Sticker"), [Kind::AnnotationType]);
    assert_eq!(annotation("/Subtype/"), [Kind::AnnotationType]);
    assert_eq!(annotation(""), [Kind::AnnotationType]);
}

#[test]
fn a_look_hides_text_only_when_the_text_does_not_show_through() {
    let over_text = |content: &str| with_stamps(1, OVER_TEXT, content);
    for content in [
        "",
        "/Mark gs 1 1 0 rg 0 0 250 26 re f",
        "/Mark gs 0 0 1 rg 0 0 250 26 re f",
        "/Half gs 1 g 0 0 250 26 re f",
        "1 0 0 RG 0 2 m 250 2 l S",
        "q 1 0 0 rg 0 0 250 2 re f Q",
    ] {
        assert_eq!(over_text(content), [], "{content}");
    }
    for content in [
        "1 g 0 0 250 26 re f",
        "/Mark gs 0 g 0 0 250 26 re f",
        "/Half gs /Full gs 1 g 0 0 250 26 re f",
        "/Half gs 1 g 0 0 250 26 re f 0 0 250 26 re f",
        "1 G 0 2 m 250 2 l S",
        "1 G 26 w 0 13 m 250 13 l S",
        "250 0 0 26 0 0 cm /I Do",
        "BT /F1 14 Tf 2 10 Td (000) Tj ET",
        "1 G 0 0 m 250 0 l 0 4 m 250 4 l 0 8 m 250 8 l S",
        "/Unknown Do",
    ] {
        assert_eq!(over_text(content), [Kind::Overlay], "{content}");
        assert_eq!(with_stamps(1, EMPTY, content), [], "{content}");
    }
}

#[test]
fn see_through_layers_hide_text_together() {
    let layer = "/Half gs 1 g 0 0 250 26 re f";
    assert_eq!(with_stamps(1, OVER_TEXT, layer), []);
    assert_eq!(with_stamps(2, OVER_TEXT, layer), [Kind::Overlay; 2]);
    assert_eq!(with_stamps(2, EMPTY, layer), []);
}

#[test]
fn the_numbers_of_a_graphics_state_have_the_value_that_a_reader_uses() {
    let bar = "0 0 250 26 re f";
    let bars: String = (0..7)
        .map(|at| format!("0 {} 250 4 re f ", at * 4))
        .collect();
    for content in [
        format!("/Half gs /Solid gs 1 g {bar}"),
        "/Thin gs /Wide gs 0 G 0 13 m 250 13 l S".to_string(),
        format!("/Veil gs 1 g {bar} {bar} /Below gs {bar}"),
        format!("0 g {bars} -100 w 0 0 m 100 0 l S"),
        format!("1 g 7 {bar}"),
        "1 g 0 0 250 --26 re f".to_string(),
    ] {
        let found = with_stamps(1, OVER_TEXT, &content);
        assert_eq!(found, [Kind::Overlay], "{content}");
        assert_eq!(with_stamps(1, EMPTY, &content), [], "{content}");
    }
}

#[test]
fn colors_that_multiply_hide_text_together() {
    let layers = |count: usize, ink: &str| {
        let content = format!("/Mark gs {ink} {}", "0 0 250 26 re f ".repeat(count));
        with_stamps(1, OVER_TEXT, &content)
    };
    for ink in ["1 1 0 rg", "0.5 1 0.5 rg", "1 g"] {
        assert_eq!(layers(1, ink), [], "{ink}");
        assert_eq!(layers(10, ink), [], "{ink}");
    }
    assert_eq!(layers(1, "0.5 g"), []);
    assert_eq!(layers(10, "0.5 g"), [Kind::Overlay]);
    assert_eq!(
        layers(1, "1 1 0 rg 0 0 250 26 re f 0 0 1 rg"),
        [Kind::Overlay]
    );
    assert_eq!(layers(1, "/Gray cs 1 sc"), [Kind::Overlay]);
}

#[test]
fn highlights_with_no_look_hide_text_only_when_they_are_dark() {
    let highlights = |count: usize, color: &str| {
        let mut file = sign(&Base::contract().build());
        for _ in 0..count {
            let highlight = format!(
                "<</Type/Annot/Subtype/Highlight{OVER_TEXT}/C[{color}]\
                 /QuadPoints[70 716 320 716 70 690 320 690]>>"
            );
            file = update(&file, |u| {
                u.annotate(PAGE_1, &highlight);
            });
        }
        findings(&file)
    };
    assert_eq!(highlights(1, "1 1 0"), []);
    assert_eq!(highlights(9, "1 0.82 0"), []);
    assert_eq!(highlights(1, "0.5 0.5 0.5"), []);
    assert_eq!(highlights(1, "0 0 0"), [Kind::Overlay]);
    assert_eq!(highlights(3, "0.5 0.5 0.5"), [Kind::Overlay; 3]);
}

fn with_looks(looks: &[(&str, &str)]) -> Vec<Kind> {
    let mut file = sign(&Base::contract().build());
    for (place, content) in looks {
        file = update(&file, |u| {
            let look = u.add_stream(&look(250, 80), content);
            let stamp = format!("<</Type/Annot/Subtype/Stamp{place}/AP<</N {look}>>>>");
            u.annotate(PAGE_1, &stamp);
        });
    }
    findings(&file)
}

#[test]
fn thin_bars_hide_a_line_of_text_together() {
    let place = "/Rect[70 680 320 760]";
    let bars = |first: usize, step: usize, height: &str| -> String {
        let bar = |at: usize| format!("0 {} 250 {height} re f ", first + at * step);
        (0..5).map(bar).collect()
    };
    assert_eq!(with_looks(&[(place, &bars(18, 4, "4"))]), [Kind::Overlay]);
    assert_eq!(with_looks(&[(place, &bars(18, 4, "3.9"))]), [Kind::Overlay]);
    assert_eq!(with_looks(&[(place, &bars(48, 4, "3.9"))]), []);
    assert_eq!(with_looks(&[(place, &bars(2, 12, "2"))]), []);

    let apart: Vec<String> = (0..5)
        .map(|at| format!("0 {} 250 3.9 re f", 18 + at * 4))
        .collect();
    let looks: Vec<(&str, &str)> = apart.iter().map(|bar| (place, &bar[..])).collect();
    assert_eq!(with_looks(&looks[..1]), []);
    assert!(with_looks(&looks).contains(&Kind::Overlay));

    let around = "/Rect[70 620 320 740]";
    let above_and_below = [bars(0, 4, "2.6"), bars(66, 4, "2.6")].concat();
    assert_eq!(with_looks(&[(around, &above_and_below)]), []);
    assert_eq!(
        with_looks(&[(around, &bars(48, 4, "2.6"))]),
        [Kind::Overlay]
    );

    let hairlines: String = (0..40)
        .map(|at| format!("0 {0} m 250 {0} l S ", 18.0 + f64::from(at) * 0.5))
        .collect();
    let hairlines = format!("0 w {hairlines}");
    assert_eq!(with_looks(&[(place, &hairlines)]), [Kind::Overlay]);
}

#[test]
fn a_border_around_text_does_not_hide_it() {
    for border in [
        "1 0 0 RG 3 w 2 12 246 40 re S",
        "1 w 2 12 246 40 re S 5 15 240 34 re S",
        "0.5 w 0 10 m 250 10 l 0 30 m 250 30 l 0 50 m 250 50 l 80 10 m 80 50 l S",
    ] {
        assert_eq!(
            with_looks(&[("/Rect[70 680 320 760]", border)]),
            [],
            "{border}"
        );
    }
}

#[test]
fn each_look_of_an_annotation_can_hide_text() {
    let with_look = |state: &str| {
        findings(&update(&sign(&Base::contract().build()), |u| {
            let look = u.add_stream(&look(250, 26), "1 g 0 0 250 26 re f");
            let square = format!("/Subtype/Square{OVER_TEXT}/BS<</W 0>>/AP<</{state} {look}>>");
            u.annotate(PAGE_1, &format!("<</Type/Annot{square}>>"));
        }))
    };
    for state in ["N", "R", "D"] {
        assert_eq!(with_look(state), [Kind::Overlay], "{state}");
    }
}

#[test]
fn a_line_through_text_and_a_thick_border_hide_text() {
    let annotation = |entries: &str| with_annotation(&format!("/Subtype{entries}"));
    let quads = "/QuadPoints[70 716 320 716 70 690 320 690]";
    let outside = annotation(&format!("/StrikeOut{quads}{EMPTY}"));
    assert_eq!(outside, [Kind::Overlay]);
    for entries in [
        "/StrikeOut/C[0 0 0]",
        "/Square/BS<</W 4>>/C[0.79 0.79 0.79]",
    ] {
        let over_text = annotation(&format!("{entries}{OVER_TEXT}"));
        assert_eq!(over_text, [Kind::Overlay], "{entries}");
        assert_eq!(annotation(&format!("{entries}{EMPTY}")), [], "{entries}");
    }
    for entries in [
        format!("/Underline{quads}/C[1 0 0]"),
        "/Square/BS<</W 2>>/C[1 0 0]".to_string(),
    ] {
        assert_eq!(
            annotation(&format!("{entries}{OVER_TEXT}")),
            [],
            "{entries}"
        );
    }
}

#[test]
fn a_reader_draws_some_annotations_that_have_no_look() {
    let annotation = |entries: &str| with_annotation(&format!("/Subtype{entries}"));
    for entries in [
        format!("/Text{EMPTY}"),
        format!("/FileAttachment{EMPTY}"),
        format!("/Link/Border[0 0 1]{OVER_TEXT}"),
        format!("/Ink/InkList[[70 700 320 700]]/C[1 0 0]/BS<</W 2>>{OVER_TEXT}"),
    ] {
        assert_eq!(annotation(&entries), [], "{entries}");
    }
    for entries in [
        format!("/Text{OVER_TEXT}"),
        format!("/Text/IRT 12 0 R{OVER_TEXT}"),
        format!("/FileAttachment{OVER_TEXT}"),
        "/Text/Rect[72 706 72 706]".to_string(),
        format!("/FreeText/DA(/F1 14 Tf){OVER_TEXT}"),
        format!("/Link/Border[0 0 30]{OVER_TEXT}"),
        format!("/Ink/InkList[[70 700 320 700]]/C[0 0 1]/BS<</W 20>>{OVER_TEXT}"),
        format!("/Ink/InkList[[70 700 320 700]]/C[1]{OVER_TEXT}"),
        format!("/Ink/InkList[[70 703 320 703]]/BS<</W 20>>{EMPTY}"),
        format!("/Circle/IC[1]/AP<<>>{OVER_TEXT}"),
    ] {
        assert_eq!(annotation(&entries), [Kind::Overlay], "{entries}");
    }
}

#[test]
fn zero_size_icon_annotations_cover_both_upward_and_downward_placement() {
    let mut base = Base::contract();
    base.stream(
        CONTENT_1,
        "",
        "BT /F1 20 Tf 72 700 Td (Contract) Tj ET\n\
         BT /F1 12 Tf 72 672 Td (Pay Alice $10.) Tj ET\n",
    );
    let signed = sign(&base.build());
    let check_annot = |annot: &str| {
        findings(&update(&signed, |u| {
            u.annotate(PAGE_1, &format!("<</Type/Annot/F 4{annot}>>"));
        }))
    };

    for hit in [
        "/Subtype/Text/Rect[72 665 72 665]",
        "/Subtype/FileAttachment/Rect[72 665 72 665]",
        "/Subtype/Text/Rect[72 694 72 694]",
        "/Subtype/FileAttachment/Rect[72 694 72 694]",
    ] {
        assert_eq!(check_annot(hit), [Kind::Overlay], "{hit}");
    }

    for miss in [
        "/Subtype/Text/Rect[72 620 72 620]",
        "/Subtype/FileAttachment/Rect[400 665 400 665]",
    ] {
        assert_eq!(check_annot(miss), [], "{miss}");
    }
}

#[test]
fn the_icon_of_a_note_can_have_a_look_that_hides_text() {
    let file = update(&sign(&Base::contract().build()), |u| {
        let look = u.add_stream(&look(24, 24), "1 g 0 0 24 24 re f");
        let note = format!("<</Type/Annot/Subtype/Text/Rect[72 694 96 718]/AP<</N {look}>>>>");
        u.annotate(PAGE_1, &note);
    });
    assert_eq!(findings(&file), [Kind::Overlay]);
}

#[test]
fn the_window_of_a_note_can_move_but_not_become_something_else() {
    let mut base = Base::contract();
    base.set(
        PAGE_1,
        "<</Type/Page/Parent 2 0 R/Contents 6 0 R/Annots[12 0 R 28 0 R]>>",
    );
    base.set(
        28,
        "<</Type/Annot/Subtype/Popup/Rect[70 690 320 716]/Parent 12 0 R/S/GoTo>>",
    );
    base.add(CATALOG, "/OpenAction 28 0 R");
    let signed = sign(&base.build());
    let change = |entries: &str| findings(&update(&signed, |u| u.edit(28, entries)));
    assert_eq!(
        change("<</Subtype/Stamp>>"),
        [Kind::CatalogEntry, Kind::Overlay]
    );
    assert_eq!(change("<</S/JavaScript>>"), [Kind::CatalogEntry]);

    let mut base = Base::contract();
    base.set(
        PAGE_1,
        "<</Type/Page/Parent 2 0 R/Contents 6 0 R/Annots[12 0 R 28 0 R]>>",
    );
    base.set(
        28,
        "<</Type/Annot/Subtype/Popup/Rect[70 690 320 716]/Parent 12 0 R>>",
    );
    let signed = sign(&base.build());
    let change = |entries: &str| findings(&update(&signed, |u| u.edit(28, entries)));
    assert_eq!(change("<</Rect[70 90 320 116]/Open true>>"), []);
    assert_eq!(change("<</Subtype/Stamp>>"), [Kind::Overlay]);
}

fn with_white_stamp(base: &Base, place: &str) -> Vec<Kind> {
    findings(&update(&sign(&base.build()), |u| {
        let look = u.add_stream(&look(250, 26), "1 g 0 0 250 26 re f");
        let stamp = format!("<</Type/Annot/Subtype/Stamp{place}/AP<</N {look}>>>>");
        u.annotate(PAGE_1, &stamp);
    }))
}

#[test]
fn a_signed_value_is_content_that_a_new_annotation_can_hide() {
    let over_field = "/Rect[72 400 272 420]";
    let mut base = Base::form();
    assert_eq!(with_white_stamp(&base, over_field), []);
    base.add(NAME_FIELD, "/V(Ann)/AP<</N 23 0 R>>");
    let look = look(200, 20);
    let text = "BT /F1 12 Tf 2 5 Td (Ann) Tj ET";
    base.stream(23, &look[2..look.len() - 2], text);
    assert_eq!(with_white_stamp(&base, over_field), [Kind::Overlay]);
    assert_eq!(with_white_stamp(&base, "/Rect[72 480 272 500]"), []);
}

#[test]
fn a_drawing_is_content_that_a_new_annotation_can_hide() {
    let wave = "0 0 m 9 9 9 -9 20 0 c 29 9 29 -9 40 0 c 49 9 49 -9 60 0 c 69 9 69 -9 80 0 c \
                89 9 89 -9 100 0 c S";
    let image = "BI /W 1 /H 1 /BPC 8 /CS /G ID x EI";
    let round = "60 80 m 340 80 l 350 80 350 80 350 90 c 350 130 l 350 140 350 140 340 140 c \
                 60 140 l 50 140 50 140 50 130 c 50 90 l 50 80 50 80 60 80 c f";
    let below = |content: &str| {
        let mut base = Base::contract();
        base.stream(CONTENT_1, "", content);
        with_white_stamp(&base, EMPTY)
    };
    assert_eq!(
        below(&format!("1 0 0 1 100 100 cm {wave}")),
        [Kind::Overlay]
    );
    assert_eq!(
        below(&format!(
            "q 5 0 0 5 9 9 cm {image} Q 1 0 0 1 100 100 cm {wave}"
        )),
        [Kind::Overlay]
    );
    assert_eq!(below(&format!("1 0 0 1 100 300 cm {wave}")), []);
    assert_eq!(below(round), []);
}

#[test]
fn a_drawing_of_straight_lines_is_content_that_a_new_annotation_can_hide() {
    let below = |content: &str, place: &str| {
        let mut base = Base::contract();
        base.stream(CONTENT_1, "", content);
        with_white_stamp(&base, place)
    };
    let around = "/Rect[90 90 210 210]";
    let polygon = "100 100 m 200 100 l 200 200 l 100 200 l S";
    let check = "150 150 m 155 145 l 165 160 l S";
    let chart = "80 80 m 120 190 l 160 95 l 220 230 l S";
    for content in [polygon, "100 100 100 100 re S", check, chart] {
        assert_eq!(below(content, around), [Kind::Overlay], "{content}");
        assert_eq!(below(content, "/Rect[390 390 510 510]"), [], "{content}");
    }
    for content in [
        "0 0 612 792 re f",
        "90 90 120 120 re S",
        "72 120 m 272 120 l S",
        "60 60 400 60 re S 60 120 400 60 re S 200 60 m 200 180 l S",
        "1 g 100 100 100 100 re f",
        "100 100 100 100 re W n",
    ] {
        assert_eq!(below(content, around), [], "{content}");
    }
}

fn with_value(signed_look: Option<&str>, content: &str) -> Vec<Kind> {
    with_value_in(signed_look, &look(250, 26), content)
}

fn with_value_in(signed_look: Option<&str>, new_look: &str, content: &str) -> Vec<Kind> {
    let mut base = Base::form();
    base.set(
        NAME_FIELD,
        "<</Type/Annot/Subtype/Widget/FT/Tx/T(name)/Rect[70 650 320 676]/F 4>>",
    );
    if let Some(content) = signed_look {
        base.add(NAME_FIELD, "/AP<</N 23 0 R>>");
        let look = look(250, 26);
        base.stream(23, &look[2..look.len() - 2], content);
    }
    findings(&update(&sign(&base.build()), |u| {
        let look = u.add_stream(new_look, content);
        u.edit(NAME_FIELD, &format!("<</V(Bob)/AP<</N {look}>>>>"));
    }))
}

#[test]
fn a_font_with_other_characters_hides_the_text_below_its_field() {
    let with_font = |encoding: &str, text: &str| {
        let font = format!("<</Type/Font/Subtype/TrueType/BaseFont/Arial/Encoding<<{encoding}>>>>");
        let look = look(250, 26).replace("5 0 R", &font);
        let text = format!("BT /F1 12 Tf 0 g 2 8 Td {text} Tj ET");
        with_value_in(None, &look, &text).contains(&Kind::Overlay)
    };
    let common = "/Differences[24/breve 39/quotesingle 66/B 96/grave 128/bullet 233/eacute]";
    for (encoding, text) in [
        ("/BaseEncoding/WinAnsiEncoding", "(Bob)"),
        (common, "(Bob)"),
        (common, "<42E96F62>"),
        ("/Differences[9223372036854775807/A/B]", "(Bob)"),
    ] {
        assert!(!with_font(encoding, text), "{encoding} {text}");
    }
    for (encoding, text) in [
        ("/Differences[111/filledbox]", "(Bob)"),
        ("/Differences[65/A/H18533]", "(Bob)"),
        ("/Differences[255/B/ydieresis 200/filledbox]", "<42C86F62>"),
    ] {
        assert!(with_font(encoding, text), "{encoding} {text}");
    }
}

#[test]
fn a_value_hides_the_text_below_its_field_only_with_a_new_background() {
    let value = "BT /F1 12 Tf 0 g 2 8 Td (Bob) Tj ET";
    let background = "1 g 0 0 250 26 re f";
    let both = format!("{background} {value}");
    assert_eq!(with_value(None, value), []);
    assert_eq!(with_value(None, &both), [Kind::Overlay]);
    assert_eq!(with_value(Some(background), &both), []);
    for signed_look in [
        "1 g 0 0 100 26 re f",
        "0 0 1 1 re W n 1 g 0 0 250 26 re f",
        "/Mark gs 1 g 0 0 250 26 re f",
        "/OC /L BDC 1 g 0 0 250 26 re f EMC",
    ] {
        let found = with_value(Some(signed_look), &both);
        assert_eq!(found, [Kind::Overlay], "{signed_look}");
    }
    for unusual_text in [
        "BT /F1 12 Tf 1 g 2 8 Td (Bob) Tj ET",
        "BT /F1 60 Tf 0 g 2 8 Td (Bob) Tj ET",
        "BT /F1 6 Tf 9 0 0 9 2 8 Tm (Bob) Tj ET",
        "BT /F1 12 Tf 2 Tr 9 w 2 8 Td (Bob) Tj ET",
    ] {
        let found = with_value(None, unusual_text);
        assert!(found.contains(&Kind::Overlay), "{unusual_text}");
    }
}

#[test]
fn a_field_shows_its_new_value() {
    let mut base = Base::form();
    base.add(NAME_FIELD, "/V(Ann)/AP<</N 23 0 R>>");
    let look = look(200, 20);
    let text = "BT /F1 12 Tf 2 5 Td (Ann) Tj ET";
    base.stream(23, &look[2..look.len() - 2], text);
    let signed = sign(&base.build());
    let change = |reader_draws: bool| {
        findings(&update(&signed, |u| {
            u.edit(NAME_FIELD, "<</V(Bob)>>");
            if reader_draws {
                u.edit(ACRO_FORM, "<</NeedAppearances true>>");
            }
        }))
    };
    assert_eq!(change(false), [Kind::FieldAppearance]);
    assert_eq!(change(true), [Kind::FieldAppearance]);
}

#[test]
fn metadata_stream_updates_must_be_well_formed_xmp_xml() {
    let signed = sign(&Base::contract().build());
    let zlib_bad = vec![
        120, 156, 243, 243, 15, 137, 143, 240, 245, 137, 119, 12, 114, 242, 12, 9, 114, 12, 138,
        140, 119, 138, 12, 113, 13, 6, 0, 87, 11, 7, 55,
    ];
    let zlib_good = vec![
        120, 156, 179, 169, 176, 170, 200, 45, 200, 77, 45, 73, 212, 183, 3, 0, 29, 14, 4, 88,
    ];
    let xmp_full = "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\
        <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
        <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
        <rdf:Description rdf:about=\"\"/>\
        </rdf:RDF></x:xmpmeta><?xpacket end=\"w\"?>";

    for (label, entries, data) in [
        (
            "plain xmp",
            "<</Type/Metadata/Subtype/XML>>",
            xmp_full.as_bytes().to_vec(),
        ),
        (
            "compressed xmp",
            "<</Type/Metadata/Subtype/XML/Filter/FlateDecode>>",
            zlib_good,
        ),
    ] {
        let updated = update(&signed, |u| {
            let xmp = u.writer.add_stream(dict(entries), data);
            u.edit(CATALOG, &format!("<</Metadata {xmp}>>"));
        });
        assert_eq!(findings(&updated), [], "{label}");
    }

    for (label, entries, data) in [
        (
            "compressed non-xml no type",
            "<</Filter/FlateDecode>>",
            zlib_bad.clone(),
        ),
        (
            "compressed non-xml with type",
            "<</Type/Metadata/Subtype/XML/Filter/FlateDecode>>",
            zlib_bad,
        ),
        (
            "raw non-xml",
            "<</Type/Metadata/Subtype/XML>>",
            b"NOT_XML_ARBITRARY_BYTES".to_vec(),
        ),
        (
            "unclosed xml",
            "<</Type/Metadata/Subtype/XML>>",
            b"<x:xmpmeta><unclosed>".to_vec(),
        ),
        (
            "doctype rejected",
            "<</Type/Metadata/Subtype/XML>>",
            b"<!DOCTYPE x><x:xmpmeta/>".to_vec(),
        ),
        (
            "non-xmp root",
            "<</Type/Metadata/Subtype/XML>>",
            b"<evil/>".to_vec(),
        ),
        (
            "missing subtype",
            "<</Type/Metadata>>",
            b"<x:xmpmeta/>".to_vec(),
        ),
    ] {
        let updated = update(&signed, |u| {
            let bad = u.writer.add_stream(dict(entries), data);
            u.edit(CATALOG, &format!("<</Metadata {bad}>>"));
        });
        assert_eq!(findings(&updated), [Kind::CatalogEntry], "{label}");
    }

    let page_bad = update(&signed, |u| {
        let bad = u.add_stream("<</Type/Metadata/Subtype/XML>>", "NOT_XML");
        u.edit(PAGE_1, &format!("<</Metadata {bad}>>"));
    });
    assert_eq!(findings(&page_bad), [Kind::PageEntry]);
}
