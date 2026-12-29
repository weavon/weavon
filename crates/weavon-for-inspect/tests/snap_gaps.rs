//! The four rules that the output of `weavon-snap` 0.3.2 breaks, by the facts that find them.
//!
//! The two files in `data` are the output of `weavon-snap` 0.3.2 for one Markdown file. Each test
//! also has a file without the fault.
#![forbid(unsafe_code)]

use weavon_for_inspect::{
    Check, Element, ExtractedFactSet, FactValue, FileKind, InspectError, Limits, Unit, inspect,
    inspect_docx_parts,
};

type Test = Result<(), Box<dyn std::error::Error>>;

const PDF: &[u8] = include_bytes!("data/weavon-snap.pdf");
const DOCX: &[u8] = include_bytes!("data/weavon-snap.docx");
const WORD: &str = "xmlns:w='http://schemas.openxmlformats.org/wordprocessingml/2006/main'";

const PAGE: [Check; 2] = [Check::PageWidth, Check::PageHeight];
const MARGINS: [Check; 5] = [
    Check::MarginTop,
    Check::MarginBottom,
    Check::MarginLeft,
    Check::MarginRight,
    Check::MarginInside,
];

fn document(bytes: &[u8]) -> Result<ExtractedFactSet, InspectError> {
    inspect(bytes, FileKind::Document, Limits::default())
}

/// The facts of a DOCX file with one paragraph of text. `section` is its section properties.
fn word(section: &str, more: &[(&str, &str)]) -> Result<ExtractedFactSet, InspectError> {
    let main = format!(
        "<w:document {WORD}><w:body><w:p><w:r><w:t>Claim</w:t></w:r></w:p>{section}</w:body></w:document>"
    );
    let parts = [("word/document.xml", main.as_str())];
    let parts = parts.iter().chain(more);
    let parts = parts.map(|(name, xml)| (*name, xml.as_bytes()));
    let facts = inspect_docx_parts(parts, Limits::default())?;
    Ok(ExtractedFactSet::from_docx(&facts, FileKind::Document))
}

fn inches(set: &ExtractedFactSet, check: Check) -> Vec<f64> {
    set.values(check)
        .filter_map(|value| match value {
            FactValue::Measure(value, Unit::Inch) => Some(*value),
            _ => None,
        })
        .collect()
}

/// The families of the body text, with their places.
fn families(set: &ExtractedFactSet) -> Vec<(&FactValue, Option<&str>)> {
    set.facts
        .iter()
        .filter(|fact| fact.check == Check::FontFamily && fact.element == Element::Body)
        .map(|fact| (&fact.value, fact.place.as_deref()))
        .collect()
}

#[test]
fn an_outline_dictionary_counts_as_bookmarks() -> Test {
    let bookmarks = |bytes: &[u8]| -> Result<Option<FactValue>, InspectError> {
        Ok(document(bytes)?.values(Check::Bookmarks).next().cloned())
    };
    assert_eq!(bookmarks(PDF)?, Some(FactValue::Flag(true)));

    let file = |catalog: &str| {
        format!(
            "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R {catalog} >> endobj
2 0 obj << /Type /Pages /Count 1 /Kids [3 0 R] >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 432 648] >> endobj
4 0 obj << /Type /Outlines /Count 0 >> endobj
trailer << /Root 1 0 R >>
%%EOF"
        )
    };
    for (catalog, expected) in [("/Outlines 4 0 R", true), ("", false)] {
        let found = bookmarks(file(catalog).as_bytes())?;
        assert_eq!(found, Some(FactValue::Flag(expected)), "{catalog}");
    }
    Ok(())
}

#[test]
fn a_section_without_a_page_size_or_margins_has_no_measurement() -> Test {
    let snap = document(DOCX)?;
    for check in PAGE.iter().chain(&MARGINS) {
        assert!(snap.values(*check).next().is_none(), "{check}");
        assert!(snap.gap(*check).is_some(), "{check}");
    }

    let size = "<w:pgSz w:w='12240' w:h='15840'/>";
    let margins = "<w:pgMar w:top='1440' w:bottom='1440' w:left='1440' w:right='720' w:gutter='360' w:header='720' w:footer='720'/>";
    let set = word(&format!("<w:sectPr>{size}{margins}</w:sectPr>"), &[])?;
    assert_eq!(inches(&set, Check::PageWidth), [8.5]);
    assert_eq!(inches(&set, Check::PageHeight), [11.0]);
    assert_eq!(inches(&set, Check::MarginTop), [1.0]);
    assert_eq!(inches(&set, Check::MarginBottom), [1.0]);
    // The gutter is a part of the margin at the bound edge.
    assert_eq!(inches(&set, Check::MarginLeft), [1.25]);
    assert_eq!(inches(&set, Check::MarginRight), [0.5]);

    let no_margins = word(&format!("<w:sectPr>{size}</w:sectPr>"), &[])?;
    assert_eq!(inches(&no_margins, Check::PageWidth), [8.5]);
    for check in MARGINS {
        let gap = no_margins.gap(check).ok_or("missing gap")?;
        assert!(gap.contains("w:pgMar"), "{gap}");
    }
    let no_size = word(&format!("<w:sectPr>{margins}</w:sectPr>"), &[])?;
    assert_eq!(inches(&no_size, Check::MarginTop), [1.0]);
    for check in PAGE {
        let gap = no_size.gap(check).ok_or("missing gap")?;
        assert!(gap.contains("w:pgSz"), "{gap}");
    }
    Ok(())
}

#[test]
fn a_typeface_that_only_a_style_names_is_a_font_of_the_file() -> Test {
    let consolas = FactValue::Name("Consolas".to_owned());
    let snap = document(DOCX)?;
    assert!(families(&snap).contains(&(&consolas, Some("word/styles.xml/SourceCode"))));

    let styles = |typeface: &str| {
        format!(
            "<w:styles {WORD}><w:style w:type='paragraph' w:default='1' w:styleId='Normal'><w:name w:val='Normal'/><w:rPr><w:rFonts w:ascii='Aptos SemiBold' w:hAnsi='Aptos SemiBold'/></w:rPr></w:style><w:style w:type='paragraph' w:styleId='Code'><w:name w:val='Code'/><w:rPr><w:rFonts w:ascii='{typeface}' w:hAnsi='{typeface}'/></w:rPr></w:style></w:styles>"
        )
    };
    let aptos = FactValue::Name("Aptos".to_owned());
    let set = word("", &[("word/styles.xml", &styles("Consolas"))])?;
    assert_eq!(
        families(&set),
        [
            (&aptos, Some("word/document.xml")),
            (&consolas, Some("word/styles.xml/Code")),
        ]
    );
    let set = word("", &[("word/styles.xml", &styles("Aptos Light"))])?;
    assert_eq!(families(&set), [(&aptos, Some("word/document.xml"))]);
    Ok(())
}

#[test]
fn only_a_comment_in_the_comment_part_counts() -> Test {
    let flag = |set: &ExtractedFactSet| set.values(Check::Comments).next().cloned();
    assert_eq!(flag(&document(DOCX)?), Some(FactValue::Flag(false)));

    let part = |content: &str| format!("<w:comments {WORD}>{content}</w:comments>");
    let comment = part("<w:comment w:id='0'><w:p><w:r><w:t>Why</w:t></w:r></w:p></w:comment>");
    for (more, expected) in [
        (vec![], false),
        (vec![("word/comments.xml", part(""))], false),
        (vec![("word/comments.xml", comment)], true),
    ] {
        let more: Vec<(&str, &str)> = more
            .iter()
            .map(|(name, xml)| (*name, xml.as_str()))
            .collect();
        assert_eq!(flag(&word("", &more)?), Some(FactValue::Flag(expected)));
    }
    Ok(())
}
