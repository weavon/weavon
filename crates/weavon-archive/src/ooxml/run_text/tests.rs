use super::*;
use crate::xml::{XmlLimits, XmlOptions, parse};

const NAMESPACES: &str = concat!(
    r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
    r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
    r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing""#,
);

fn part(body: &str) -> String {
    format!("<root {NAMESPACES}>{body}</root>")
}

fn run_text(part: &str, dialect: Dialect) -> RunText {
    extract_run_text(part.as_bytes(), 0..part.len(), dialect).unwrap()
}

/// Replaces `old` with `new` in the part with `body`. Checks that the new
/// part parses, and returns its body and its logical text.
fn replace(
    body: &str,
    dialect: Dialect,
    old: &str,
    new: &str,
    all: bool,
) -> Result<(String, String), ReplaceError> {
    let source = part(body);
    let plan = run_text(&source, dialect).plan_replace(source.as_bytes(), old, new, all)?;
    let edited = String::from_utf8(plan.splices.apply(source.as_bytes()).unwrap()).unwrap();
    parse(&edited, &XmlLimits::default(), XmlOptions::default()).unwrap();
    let text = run_text(&edited, dialect).text().to_owned();
    let inner = edited
        .strip_prefix(&part("").replace("</root>", ""))
        .and_then(|rest| rest.strip_suffix("</root>"))
        .unwrap()
        .to_owned();
    Ok((inner, text))
}

fn word(body: &str, old: &str, new: &str) -> (String, String) {
    replace(body, Dialect::Word, old, new, false).unwrap()
}

#[test]
fn text_split_across_three_runs_is_one_match() {
    let body = concat!(
        "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Hel</w:t></w:r>",
        "<w:r><w:t>lo Wo</w:t></w:r><w:r><w:t>rld!</w:t></w:r></w:p>",
    );
    let source = part(body);
    let text = run_text(&source, Dialect::Word);
    assert_eq!(text.text(), "Hello World!");
    let slices: Vec<_> = text
        .pieces()
        .iter()
        .map(|piece| {
            (
                &source[piece.xml_bytes.clone()],
                &text.text()[piece.text.clone()],
                &source[piece.run_bytes.clone()],
            )
        })
        .collect();
    assert_eq!(
        slices,
        [
            (
                "Hel",
                "Hel",
                "<w:r><w:rPr><w:b/></w:rPr><w:t>Hel</w:t></w:r>"
            ),
            ("lo Wo", "lo Wo", "<w:r><w:t>lo Wo</w:t></w:r>"),
            ("rld!", "rld!", "<w:r><w:t>rld!</w:t></w:r>"),
        ]
    );
    assert_eq!(
        word(body, "Hello World", "Bye"),
        (
            "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Bye</w:t></w:r><w:r><w:t>!</w:t></w:r></w:p>"
                .into(),
            "Bye!".into()
        )
    );
    assert_eq!(
        word(body, "llo W", "p, w"),
        (
            concat!(
                "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Hep, w</w:t></w:r>",
                "<w:r><w:t>o</w:t></w:r><w:r><w:t>rld!</w:t></w:r></w:p>",
            )
            .into(),
            "Hep, world!".into()
        )
    );
}

#[test]
fn references_decode_and_the_bytes_around_an_edit_stay() {
    let body = "<w:p><w:r><w:t>Tom &amp; Jerry &lt;3 &#x41;&#66;&quot;&apos;</w:t></w:r></w:p>";
    assert_eq!(
        run_text(&part(body), Dialect::Word).text(),
        "Tom & Jerry <3 AB\"'"
    );
    assert_eq!(
        word(body, "& Jerry", "& <Spike>"),
        (
            "<w:p><w:r><w:t>Tom &amp; &lt;Spike&gt; &lt;3 &#x41;&#66;&quot;&apos;</w:t></w:r></w:p>"
                .into(),
            "Tom & <Spike> <3 AB\"'".into()
        )
    );
    assert_eq!(
        word(body, "AB", "ab").0,
        "<w:p><w:r><w:t>Tom &amp; Jerry &lt;3 ab&quot;&apos;</w:t></w:r></w:p>"
    );
}

#[test]
fn leading_or_trailing_spaces_get_xml_space_preserve() {
    let body = "<w:p><w:r><w:t>Hello</w:t></w:r><w:r><w:t>World</w:t></w:r></w:p>";
    assert_eq!(
        word(body, "Hello", "Hello ").0,
        concat!(
            r#"<w:p><w:r><w:t xml:space="preserve">Hello </w:t></w:r>"#,
            "<w:r><w:t>World</w:t></w:r></w:p>",
        )
    );
    let trimmed = "<w:p><w:r><w:t>foo bar</w:t></w:r></w:p>";
    assert_eq!(
        word(trimmed, "foo", ""),
        (
            r#"<w:p><w:r><w:t xml:space="preserve"> bar</w:t></w:r></w:p>"#.into(),
            " bar".into()
        )
    );
    let default = r#"<w:p><w:r><w:t xml:space="default">a b</w:t></w:r></w:p>"#;
    assert_eq!(
        word(default, "b", "").0,
        r#"<w:p><w:r><w:t xml:space="preserve">a </w:t></w:r></w:p>"#
    );
    let preserved = r#"<w:p><w:r><w:t xml:space="preserve">a b</w:t></w:r></w:p>"#;
    assert_eq!(
        word(preserved, "a", "").0,
        r#"<w:p><w:r><w:t xml:space="preserve"> b</w:t></w:r></w:p>"#
    );
}

#[test]
fn tabs_and_breaks_are_characters_of_the_match() {
    let body = "<w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t><w:br/><w:t>c</w:t></w:r></w:p>";
    assert_eq!(run_text(&part(body), Dialect::Word).text(), "a\tb\nc");
    assert_eq!(
        word(body, "\tb\n", " - "),
        (
            concat!(
                "<w:p><w:r><w:t>a</w:t>",
                r#"<w:t xml:space="preserve"> - </w:t><w:t></w:t><w:t>c</w:t></w:r></w:p>"#,
            )
            .into(),
            "a - c".into()
        )
    );
    assert_eq!(
        word(body, "b\nc", "").0,
        "<w:p><w:r><w:t>a</w:t><w:tab/><w:t></w:t><w:t></w:t></w:r></w:p>"
    );
}

#[test]
fn deleted_text_and_field_instructions_are_not_text() {
    let body = concat!(
        "<w:p><w:r><w:t>keep </w:t></w:r>",
        r#"<w:del w:id="1" w:author="A"><w:r><w:delText>gone</w:delText></w:r></w:del>"#,
        r#"<w:ins w:id="2" w:author="A"><w:r><w:t>new</w:t></w:r></w:ins>"#,
        "<w:r><w:instrText> PAGE </w:instrText></w:r></w:p>",
    );
    assert_eq!(run_text(&part(body), Dialect::Word).text(), "keep new");
    for old in ["gone", "PAGE"] {
        assert_eq!(
            replace(body, Dialect::Word, old, "x", false),
            Err(ReplaceError::NoMatch)
        );
    }
    assert_eq!(
        word(body, "keep new", "kept"),
        (
            concat!(
                "<w:p><w:r><w:t>kept</w:t></w:r>",
                r#"<w:del w:id="1" w:author="A"><w:r><w:delText>gone</w:delText></w:r></w:del>"#,
                r#"<w:ins w:id="2" w:author="A"></w:ins>"#,
                "<w:r><w:instrText> PAGE </w:instrText></w:r></w:p>",
            )
            .into(),
            "kept".into()
        )
    );
}

#[test]
fn a_run_with_other_content_stays_when_its_text_goes() {
    let body = concat!(
        "<w:p><w:r><w:t>Logo</w:t><w:drawing><wp:inline/></w:drawing></w:r>",
        r#"<w:r><w:t>Note</w:t><w:footnoteReference w:id="1"/></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="begin"/><w:t>F</w:t></w:r>"#,
        r#"<w:r><w:t>C</w:t><w:commentReference w:id="0"/></w:r>"#,
        "<w:r><w:rPr><w:i/></w:rPr><w:t>end</w:t></w:r></w:p>",
    );
    assert_eq!(
        word(body, "LogoNoteFCend", ""),
        (
            concat!(
                "<w:p><w:r><w:t></w:t><w:drawing><wp:inline/></w:drawing></w:r>",
                r#"<w:r><w:t></w:t><w:footnoteReference w:id="1"/></w:r>"#,
                r#"<w:r><w:fldChar w:fldCharType="begin"/><w:t></w:t></w:r>"#,
                r#"<w:r><w:t></w:t><w:commentReference w:id="0"/></w:r></w:p>"#,
            )
            .into(),
            String::new()
        )
    );
}

#[test]
fn one_match_is_required_unless_all_is_set() {
    let body = "<w:p><w:r><w:t>a-a</w:t></w:r><w:r><w:t>-a</w:t></w:r></w:p>";
    assert_eq!(
        replace(body, Dialect::Word, "b", "c", false),
        Err(ReplaceError::NoMatch)
    );
    assert_eq!(
        replace(body, Dialect::Word, "b", "c", true),
        Err(ReplaceError::NoMatch)
    );
    assert_eq!(
        replace(body, Dialect::Word, "a", "bb", false),
        Err(ReplaceError::ManyMatches {
            count: 3,
            offsets: vec![0, 2, 4]
        })
    );
    assert_eq!(
        replace(body, Dialect::Word, "a", "bb", true).unwrap(),
        (
            "<w:p><w:r><w:t>bb-bb</w:t></w:r><w:r><w:t>-bb</w:t></w:r></w:p>".into(),
            "bb-bb-bb".into()
        )
    );
    assert_eq!(
        replace(body, Dialect::Word, "", "x", true),
        Err(ReplaceError::EmptyOld)
    );
    assert_eq!(
        replace(body, Dialect::Word, "a", "ok\u{1}", false),
        Err(ReplaceError::InvalidChar { offset: 2 })
    );
}

#[test]
fn a_match_does_not_cross_a_paragraph_or_a_text_box() {
    let body = concat!(
        "<w:p><w:r><w:t>the</w:t></w:r></w:p><w:p><w:r><w:t>re</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>Before</w:t></w:r><w:r><w:drawing><w:txbxContent>",
        "<w:p><w:r><w:t>Box</w:t></w:r></w:p></w:txbxContent></w:drawing></w:r>",
        "<w:r><w:t>After</w:t></w:r></w:p>",
    );
    assert_eq!(
        run_text(&part(body), Dialect::Word).text(),
        "the\nre\nBefore\nBox\nAfter"
    );
    for old in ["the\nre", "Before\nBox", "Box\nAfter", "BeforeAfter"] {
        assert_eq!(
            replace(body, Dialect::Word, old, "x", true),
            Err(ReplaceError::NoMatch),
            "{old}"
        );
    }
    assert_eq!(
        replace(body, Dialect::Word, "Box", "Crate", false)
            .unwrap()
            .1,
        "the\nre\nBefore\nCrate\nAfter"
    );
}

#[test]
fn drawingml_runs_and_breaks() {
    let body = concat!(
        r#"<a:p><a:r><a:rPr lang="en-US"/><a:t>Quarterly </a:t></a:r>"#,
        r#"<a:r><a:rPr b="1"/><a:t>Results</a:t></a:r><a:br><a:rPr/></a:br>"#,
        r#"<a:r><a:t>2025</a:t></a:r><a:fld id="1" type="slidenum"><a:t>3</a:t></a:fld></a:p>"#,
    );
    assert_eq!(
        run_text(&part(body), Dialect::Drawing).text(),
        "Quarterly Results\n2025"
    );
    assert_eq!(
        replace(body, Dialect::Drawing, "Results\n2025", "Plan", false).unwrap(),
        (
            concat!(
                r#"<a:p><a:r><a:rPr lang="en-US"/><a:t>Quarterly </a:t></a:r>"#,
                r#"<a:r><a:rPr b="1"/><a:t>Plan</a:t></a:r>"#,
                r#"<a:fld id="1" type="slidenum"><a:t>3</a:t></a:fld></a:p>"#,
            )
            .into(),
            "Quarterly Plan".into()
        )
    );
    assert_eq!(
        replace(body, Dialect::Drawing, "\n", " next ", false)
            .unwrap()
            .0,
        concat!(
            r#"<a:p><a:r><a:rPr lang="en-US"/><a:t>Quarterly </a:t></a:r>"#,
            r#"<a:r><a:rPr b="1"/><a:t>Results</a:t></a:r><a:r><a:t> next </a:t></a:r>"#,
            r#"<a:r><a:t>2025</a:t></a:r><a:fld id="1" type="slidenum"><a:t>3</a:t></a:fld></a:p>"#,
        )
    );
}

#[test]
fn text_with_markup_inside_is_written_again() {
    let body = "<w:p><w:r><w:t>ab<!-- note -->c<![CDATA[d<e]]>f</w:t></w:r></w:p>";
    assert_eq!(run_text(&part(body), Dialect::Word).text(), "abcd<ef");
    assert_eq!(
        word(body, "bc", "X"),
        (
            "<w:p><w:r><w:t>aXd&lt;ef</w:t></w:r></w:p>".into(),
            "aXd<ef".into()
        )
    );
}

#[test]
fn a_scope_limits_the_text_and_the_edits() {
    let first = "<w:p><w:r><w:t>same</w:t></w:r></w:p>";
    let source = part(&format!("{first}{first}"));
    let start = source.find(first).unwrap() + first.len();
    let scope = start..start + first.len();
    let text = extract_run_text(source.as_bytes(), scope, Dialect::Word).unwrap();
    assert_eq!(text.text(), "same");
    let plan = text
        .plan_replace(source.as_bytes(), "same", "other", false)
        .unwrap();
    let edited = plan.splices.apply(source.as_bytes()).unwrap();
    assert_eq!(
        String::from_utf8(edited).unwrap(),
        part(&format!("{first}<w:p><w:r><w:t>other</w:t></w:r></w:p>"))
    );
    let changed = source.replacen("same", "SAME", 2);
    assert_eq!(
        text.plan_replace(changed.as_bytes(), "same", "x", false),
        Err(ReplaceError::PartChanged)
    );
}

#[test]
fn a_scope_that_is_not_well_formed_is_an_error() {
    let scope_error =
        |part: &[u8], scope: Range<usize>| extract_run_text(part, scope, Dialect::Word).err();
    assert_eq!(
        scope_error(b"<w:t/>", 2..9),
        Some(RunTextError::Scope {
            scope: 2..9,
            len: 6
        })
    );
    for (part, offset) in [
        (&b"<w:p><w:r></w:p>"[..], 10),
        (b"</w:p>", 0),
        (b"<w:p><w:r>", 5),
        (b"<w:r><w:t>a&nbsp;b</w:t></w:r>", 11),
        (b"<w:r><w:t>AT&T</w:t></w:r>", 12),
        (b"<w:r><w:t>\xff</w:t></w:r>", 10),
    ] {
        assert!(
            matches!(
                scope_error(part, 0..part.len()),
                Some(RunTextError::Syntax { offset: at, .. }) if at == offset
            ),
            "{:?}",
            String::from_utf8_lossy(part)
        );
    }
}
