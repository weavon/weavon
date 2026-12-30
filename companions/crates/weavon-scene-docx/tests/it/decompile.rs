//! `decompile`: the measured values go into the scene, the shared formats go into
//! the styles, and the text looks as before.

use std::collections::BTreeMap;

use weavon_scene_docx::units::{Color, HalfPoints, HeadingLevel, Rgb, SignedTwips, Twips};
use weavon_scene_docx::*;

use crate::common::*;

/// The format of a run of a PDF, which has all values and no style.
fn pdf_run(font: &str, size: u16) -> RunProps {
    RunProps {
        bold: Some(false),
        italic: Some(false),
        color: Some(Color::Rgb(Rgb(0, 0, 0))),
        ..RunProps::default()
            .with_font(font)
            .with_size(HalfPoints::new(size))
    }
}

fn pdf_line(role: Role, text: &str, run: RunProps, align: Align) -> Block {
    Block::Paragraph(Paragraph {
        role,
        props: ParaProps {
            align: Some(align),
            space_after: Some(Space::Twips(Twips::new(120))),
            space_before: Some(Space::Twips(Twips::MIN)),
            line: Some(LineSpacing::Exact(Twips::new(280))),
            indent_start: Some(SignedTwips::new(0)),
            ..ParaProps::default()
        },
        content: vec![Inline::formatted(text, run)],
        ..Paragraph::default()
    })
}

fn pdf() -> (SceneDoc, SceneFitTable) {
    let body = || pdf_run("ABCDEF+TimesNewRomanPSMT", 23);
    let large = || RunProps {
        bold: Some(true),
        ..pdf_run("ABCDEG+ArialMT", 32)
    };
    let mut scene = scene(vec![
        pdf_line(Role::Body, "Introduction", large(), Align::Start),
        pdf_line(
            Role::Body,
            "The first paragraph of the text.",
            body(),
            Align::Justify,
        ),
        pdf_line(
            Role::Body,
            "The second paragraph is longer than the first one.",
            body(),
            Align::Justify,
        ),
        Block::Table(table(vec![row(vec![cell("a"), cell("b")])], 2)),
        pdf_line(Role::Body, "Results", large(), Align::Start),
        pdf_line(Role::Body, "A centred line.", body(), Align::Center),
    ]);
    // One word of the second paragraph is bold.
    if let Block::Paragraph(paragraph) = &mut scene.sections[0].blocks[2] {
        let bold = RunProps {
            bold: Some(true),
            ..body()
        };
        paragraph.content.push(Inline::formatted("bold", bold));
    }
    let fit = SceneFitTable {
        page_size_twips: Some(PageSize::A4),
        margins_twips: Some(Margins::all(Twips::new(1134))),
        column_widths_twips: BTreeMap::from([(
            BlockIx(3),
            vec![Twips::new(3000), Twips::new(1500)],
        )]),
        // The table is block 3, and the paragraphs of its cells are 4 and 5.
        heading_levels: BTreeMap::from([
            (BlockIx(0), HeadingLevel::new(1)),
            (BlockIx(6), HeadingLevel::new(1)),
        ]),
        font_map: BTreeMap::from([
            ("TimesNewRomanPSMT".to_owned(), "Times New Roman".to_owned()),
            ("ArialMT".to_owned(), "Arial".to_owned()),
        ]),
        ..SceneFitTable::default()
    };
    (scene, fit)
}

/// The effective format of each paragraph and run, as the rules of Word give it.
fn looks(scene: &SceneDoc) -> Vec<(String, ParaProps, RunProps)> {
    let mut found = Vec::new();
    for block in scene.sections.iter().flat_map(|section| &section.blocks) {
        let Block::Paragraph(paragraph) = block else {
            continue;
        };
        let (mut para, base) = scene.styles.look(paragraph.role);
        para.over(&paragraph.props);
        for inline in &paragraph.content {
            let Inline::Run(run) = inline else {
                continue;
            };
            // A value that no layer states has the value that is built into Word.
            let mut look = RunProps::built_in();
            look.over(&base);
            look.over(&run.props);
            let mut shown = ParaProps::built_in();
            shown.over(&para);
            // Only a style of a heading can put its text in the outline.
            shown.outline = None;
            shown.keep_next = None;
            shown.keep_lines = None;
            found.push((run.text.clone(), shown, look));
        }
    }
    found
}

#[test]
fn the_measured_values_are_in_the_document() {
    let (scene, fit) = pdf();
    let scene = decompile(scene, &fit);
    let document = document(&scene);
    let size = document.all("w:pgSz")[0];
    assert_eq!(
        (size.attribute("w:w"), size.attribute("w:h")),
        ("11906", "16838")
    );
    assert_eq!(document.all("w:pgMar")[0].attribute("w:left"), "1134");
    let widths: Vec<&str> = document
        .all("w:gridCol")
        .iter()
        .map(|column| column.attribute("w:w"))
        .collect();
    assert_eq!(widths, ["3000", "1500"]);
    let styles: Vec<&str> = document
        .all("w:pStyle")
        .iter()
        .map(|style| style.val())
        .collect();
    assert_eq!(
        styles.iter().filter(|style| **style == "Heading1").count(),
        2
    );
}

#[test]
fn shared_formats_are_in_the_styles_and_not_in_the_text() {
    let (scene, fit) = pdf();
    let scene = decompile(scene, &fit);
    let (para, run) = scene.styles.look(Role::Body);
    assert_eq!(run.font.as_deref(), Some("Times New Roman"));
    assert_eq!(run.size, Some(HalfPoints::new(23)));
    assert_eq!(para.align, Some(Align::Justify));
    let (_, run) = scene.styles.look(Role::Heading(HeadingLevel::new(1)));
    assert_eq!((run.font.as_deref(), run.bold), (Some("Arial"), Some(true)));

    let paragraphs: Vec<&Paragraph> = scene.sections[0]
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(paragraph) => Some(paragraph),
            Block::Table(_) => None,
        })
        .collect();
    let direct = |at: usize| &paragraphs[at].props;
    assert!(direct(0).is_empty() && direct(1).is_empty() && direct(2).is_empty());
    let centred = ParaProps {
        align: Some(Align::Center),
        ..ParaProps::default()
    };
    assert_eq!(direct(4), &centred, "only the difference is direct");
    let bold = RunProps {
        bold: Some(true),
        ..RunProps::default()
    };
    assert_eq!(paragraphs[2].content[1], Inline::formatted("bold", bold));
    assert_eq!(
        paragraphs[2].content[0],
        Inline::text("The second paragraph is longer than the first one.")
    );
}

#[test]
fn the_text_looks_as_before() {
    let (scene, fit) = pdf();
    let named = SceneFitTable {
        font_map: fit.font_map.clone(),
        heading_levels: fit.heading_levels.clone(),
        ..SceneFitTable::default()
    };
    // The expected format is the direct one, because each PDF run has all values.
    let mut plain = scene.clone();
    for style in &mut plain.styles.styles {
        style.run = RunProps::default();
        style.para = ParaProps::default();
    }
    plain.styles.defaults = Defaults::default();
    let expected = looks(&plain);
    let after = looks(&decompile(scene, &named));
    assert_eq!(expected.len(), after.len());
    for ((text, para, run), (new_text, new_para, new_run)) in expected.iter().zip(&after) {
        assert_eq!(text, new_text);
        assert_eq!(
            (para.align, para.line, para.indent_start),
            (new_para.align, new_para.line, new_para.indent_start),
            "{text}"
        );
        assert_eq!(
            (para.space_before, para.space_after),
            (new_para.space_before, new_para.space_after),
            "{text}"
        );
        assert_eq!(
            (run.bold, run.italic, run.size),
            (new_run.bold, new_run.italic, new_run.size),
            "{text}"
        );
        assert_eq!(run.color, new_run.color, "{text}");
        let font = run.font.as_deref().unwrap().split_once('+').unwrap().1;
        assert_eq!(Some(&fit.font_map[font]), new_run.font.as_ref(), "{text}");
    }
}

#[test]
fn no_font_of_the_usual_styles_stays_in_the_font_table() {
    let (mut scene, fit) = pdf();
    scene.styles = StyleSheet::new(&FontPlan::aptos());
    let result = decompile(scene, &fit);
    assert_eq!(
        result.styles.look(Role::TableText).1.font.as_deref(),
        Some("Times New Roman")
    );
    let fonts = part(&result, "word/fontTable.xml");
    let names: Vec<&str> = fonts
        .children
        .iter()
        .map(|font| font.attribute("w:name"))
        .collect();
    assert_eq!(names, ["Arial", "Courier New", "Times New Roman"]);
}

#[test]
fn a_second_pass_changes_nothing() {
    let (scene, fit) = pdf();
    let once = decompile(scene, &fit);
    assert_eq!(decompile(once.clone(), &fit), once);
}

#[test]
fn a_landscape_section_stays_landscape() {
    let (mut scene, fit) = pdf();
    let mut wide = scene.sections[0].clone();
    wide.props.page = PageSize::LETTER.turned();
    scene.sections.push(wide);
    let scene = decompile(scene, &fit);
    assert_eq!(scene.sections[1].props.page, PageSize::A4.turned());
}

#[test]
fn the_fit_error_does_not_depend_on_the_corner_of_the_page() {
    let page = |edges, origin| PageBox {
        page: 1,
        edges,
        origin,
        page_size: [612.0, 792.0],
    };
    let mut fit = BlockFit {
        block: BlockIx(0),
        locator: "report.pdf#page=1".to_owned(),
        source: page([72.0, 720.0, 300.0, 700.0], CoordOrigin::BottomLeft),
        retypeset: None,
        losses: vec![FitLoss::FontSubstituted],
    };
    assert_eq!(fit.error_pt(), None);
    fit.retypeset = Some(page([72.0, 72.0, 300.0, 92.0], CoordOrigin::TopLeft));
    assert_eq!(fit.error_pt(), Some(0.0));
    fit.retypeset = Some(page([73.5, 72.0, 300.0, 95.0], CoordOrigin::TopLeft));
    assert_eq!(fit.error_pt(), Some(3.0));
    let mut other = page([72.0, 72.0, 300.0, 92.0], CoordOrigin::TopLeft);
    other.page = 2;
    fit.retypeset = Some(other);
    assert_eq!(fit.error_pt(), None, "the block moved to a different page");
}

#[test]
fn invalid_page_geometry_has_no_fit_error() {
    let page = PageBox {
        page: 1,
        edges: [0., 0., 1., 1.],
        origin: CoordOrigin::TopLeft,
        page_size: [100., 100.],
    };
    let mut fit = BlockFit {
        block: BlockIx(0),
        locator: String::new(),
        source: page,
        retypeset: Some(page),
        losses: vec![],
    };
    for invalid in [0., -1., f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        fit.source.page_size[0] = invalid;
        assert_eq!(fit.error_pt(), None, "{invalid}");
    }
    fit.source = page;
    fit.source.edges[0] = f64::NAN;
    assert_eq!(fit.error_pt(), None);
    fit.source.edges[0] = -f64::MAX;
    fit.retypeset = Some(PageBox {
        edges: [f64::MAX; 4],
        ..page
    });
    assert_eq!(fit.error_pt(), None);
}
