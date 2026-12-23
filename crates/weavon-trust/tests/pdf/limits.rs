use super::common::*;
use weavon_trust::{
    CheckLimits, CheckOptions, FindingKind, SignatureKind, TrustError, Verdict, check_signatures,
};

fn limit(file: &[u8], limits: CheckLimits) -> &'static str {
    let options = CheckOptions {
        limits,
        ..CheckOptions::default()
    };
    match check_signatures(file, &options) {
        Err(TrustError::Limit(name)) => name,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_file_that_passes_a_limit_is_an_error() {
    let one = sign(&Base::contract().build());
    let two = sign_as(&one, "second", SignatureKind::Approval);
    let limits = CheckLimits::default;
    let revisions = CheckLimits {
        max_revisions: 2,
        ..limits()
    };
    assert_eq!(limit(&two, revisions), "max_revisions");
    let signatures = CheckLimits {
        max_signatures: 1,
        ..limits()
    };
    assert_eq!(limit(&two, signatures), "max_signatures");
    let values = CheckLimits {
        max_values: 10,
        ..limits()
    };
    assert_eq!(limit(&two, values), "max_values");
}

#[test]
fn a_large_declared_size_adds_no_work() {
    let signed = sign(&Base::contract().build());
    let trailer = format!("/Size 4294967295/Root 1 0 R/Prev {}", newest_xref(&signed));
    let note = "<</Type/Annot/Subtype/Text/Rect[540 600 560 620]/Contents(Read this)/F 4>>";
    let updated = raw_update(&signed, &[(NOTE, note)], &trailer);
    assert_eq!(check(&updated)[0].verdict(), Verdict::Valid);
}

#[test]
fn many_fields_can_not_multiply_a_long_name() {
    let kids: Vec<String> = (100..1100).map(|num| format!("{num} 0 R")).collect();
    let name = "n".repeat(1 << 18);
    let with_kids = |entries: &str| {
        let mut base = Base::form();
        base.set(
            RADIO_FIELD,
            &format!("<</FT/Btn/T({name})/V/Off/Kids[{}]>>", kids.join(" ")),
        );
        for num in 100..1100 {
            base.set(num, &format!("<</Parent 16 0 R{entries}>>"));
        }
        base.build()
    };
    assert_eq!(check(&with_kids("")).len(), 0);
    let named = with_kids("/T(a)");
    assert_eq!(limit(&named, CheckLimits::default()), "max_values");
}

#[test]
fn nested_forms_can_not_multiply_the_work() {
    let signed = sign(&Base::contract().build());
    let nested = update(&signed, |u| {
        let mut inner = u.add_stream(&look(250, 26), "0 0 1 1 re f");
        for _ in 0..7 {
            let entries = format!(
                "<</Type/XObject/Subtype/Form/BBox[0 0 250 26]/Resources<</XObject<</X {inner}>>>>>>"
            );
            inner = u.add_stream(&entries, &"/X Do ".repeat(100));
        }
        u.annotate(
            PAGE_1,
            &format!("<</Type/Annot/Subtype/Stamp/Rect[70 90 320 116]/AP<</N {inner}>>>>"),
        );
    });
    let limits = CheckLimits {
        max_values: 1 << 20,
        ..CheckLimits::default()
    };
    assert_eq!(limit(&nested, limits), "max_values");
}

#[test]
fn a_deep_stack_of_graphics_states_counts_as_opaque() {
    let signed = sign(&Base::contract().build());
    let deep = update(&signed, |u| {
        let look = u.add_stream(&look(250, 26), &"q ".repeat(1 << 20));
        u.annotate(
            PAGE_1,
            &format!("<</Type/Annot/Subtype/Stamp/Rect[70 690 320 716]/AP<</N {look}>>>>"),
        );
    });
    let findings = &check(&deep)[0].findings;
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].kind, FindingKind::Overlay);
}

#[test]
fn the_data_of_a_stream_holds_no_update_of_the_file() {
    let ends = "startxref\n0\n%%EOF\n".repeat(300);
    let mut base = Base::contract();
    base.stream(28, "", &ends);
    base.stream(29, "", &format!("endstream\n{ends}"));
    let text = format!("<</Length 31 0 R>>\nstream\n{ends}\nendstream");
    base.set(30, &text);
    base.set(31, &ends.len().to_string());
    let signed = sign(&base.build());
    assert_eq!(check(&signed)[0].verdict(), Verdict::Valid);

    let updated = update(&signed, |u| {
        u.add_stream("<<>>", &ends);
    });
    assert_eq!(check(&updated)[0].verdict(), Verdict::Valid);
    let second = sign_as(&updated, "second", SignatureKind::Approval);
    assert_eq!(check(&second).len(), 2);
}

#[test]
fn a_file_with_too_many_updates_is_an_error() {
    let signed = sign(&Base::contract().build());
    let mut file = signed.clone();
    file.extend("startxref\n0\n%%EOF\n".repeat(300).bytes());
    assert_eq!(limit(&file, CheckLimits::default()), "max_revisions");
}

#[test]
fn text_that_looks_like_a_stream_hides_no_update() {
    for text in ["(1 0 obj <<>>\nstream\n)", "% 1 0 obj <<>> stream\n0"] {
        let mut base = Base::contract();
        base.set(28, text);
        let signed = sign(&base.build());
        let removed = update(&signed, |u| {
            u.stream(28, "<<>>", "");
            u.edit(CATALOG, "<</AcroForm null>>");
            u.edit(PAGE_1, "<</Annots[12 0 R]>>");
        });
        let reports = check(&removed);
        assert_eq!(reports.len(), 1, "{text}");
        assert_eq!(reports[0].verdict(), Verdict::Changed, "{text}");
    }
}

#[test]
fn a_thin_border_on_a_large_page_is_in_the_limits() {
    let signed = sign(&Base::contract().build());
    let border = "<</Type/Annot/Subtype/Square/Rect[0 0 14400 14400]/BS<</W 1>>>>";
    let file = update(&signed, |u| {
        u.annotate(PAGE_1, border);
    });
    assert_eq!(check(&file)[0].verdict(), Verdict::Valid);
}
