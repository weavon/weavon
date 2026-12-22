//! The fonts of a Word source, with installed synthetic faces in an in-memory
//! host.

use std::sync::Arc;

use weavon_ast::{Block, Inline};
use weavon_scene::tree::{Slot, TreePath};
use weavon_scene::{
    Attach, DocSettings, Family, FontFace, LevelDef, ListDef, ListInstance, ListLevel, ListMark,
    ListRef, NonEmpty, ParaFormat, ParaPiece, Paragraph, Run, RunFormat, RunKind, SceneBuilder,
    SceneDoc, Section, SectionKind,
};

use super::css::{
    Font, Run as Setup, Shown, assert_drawn_by, face, glyph_warnings, inflated, para, render, run,
    shown, text_face,
};
use super::*;

/// A Word list with one item, whose label is only in the scene.
fn list_with_label(label: &str) -> (Pandoc, SceneDoc) {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::BulletList(vec![vec![para("Item")]])],
    };
    let mut b = SceneBuilder::new(Family::Docx, DocSettings::default(), 1 << 24);
    let run = b.run_format(RunFormat::default()).unwrap();
    let format = b.para_format(ParaFormat::default()).unwrap();
    let levels = [(); 9].map(|_| LevelDef::new("".into(), run, format));
    let def = b.list_def(ListDef::new(levels)).unwrap();
    let list = b.list(ListInstance::new(def)).unwrap();
    let mut item = Paragraph::new(format, run);
    let level = ListLevel::new(0).unwrap();
    item.list = Some(ListMark::new(ListRef::new(list, level), label.into()));
    item.runs = vec![Run::new(
        RunKind::Text {
            text: "Item".into(),
        },
        run,
    )];
    let body = b.body();
    let item = b.para(body, item).unwrap();
    let pieces = NonEmpty::one(ParaPiece::new(item, 0..1));
    let path = TreePath::top(0).child(Slot::Item { item: 0 }, 0);
    b.attach(path, Attach::Paras { pieces }).unwrap();
    end_scene(doc, b)
}

fn end_scene(doc: Pandoc, mut b: SceneBuilder) -> (Pandoc, SceneDoc) {
    let section = Section::new(SectionKind::Word {
        section: Box::default(),
    });
    b.end_section(section).unwrap();
    let scene = b.finish(&doc).scene;
    (doc, scene)
}

/// A Word file with one paragraph for each font and its text.
fn paragraphs(meta: &[(&str, &str)], paras: &[(&str, &str)]) -> (Pandoc, SceneDoc) {
    let meta = meta.iter().map(|(name, value)| {
        let value = MetaValue::MetaString((*value).into());
        ((*name).into(), value)
    });
    let doc = Pandoc {
        meta: Meta(meta.collect()),
        blocks: paras.iter().map(|(_, text)| para(text)).collect(),
    };
    let mut b = SceneBuilder::new(Family::Docx, DocSettings::default(), 1 << 24);
    let body = b.body();
    for (index, (font, text)) in (0..).zip(paras) {
        let mut run = RunFormat::default();
        run.fonts.ascii = Some(b.font(FontFace::new((*font).into())).unwrap());
        let run = b.run_format(run).unwrap();
        let format = b.para_format(ParaFormat::default()).unwrap();
        let mut item = Paragraph::new(format, run);
        let text = RunKind::Text {
            text: (*text).into(),
        };
        item.runs = vec![Run::new(text, run)];
        let item = b.para(body, item).unwrap();
        let pieces = NonEmpty::one(ParaPiece::new(item, 0..1));
        b.attach(TreePath::top(index), Attach::Paras { pieces })
            .unwrap();
    }
    end_scene(doc, b)
}

fn substitutions(setup: &Setup) -> Vec<String> {
    let all = setup.context.diagnostics().iter();
    let found = all.filter(|warning| warning.code == "W_FONT_SUBSTITUTED");
    found.map(|warning| warning.message.clone()).collect()
}

/// An installed face with the printable ASCII characters.
fn installed(family: &str, ps_name: &str) -> Font {
    text_face("", family, ps_name, 600)
}

fn render_scene((doc, scene): (Pandoc, SceneDoc), setup: &mut Setup) -> Vec<Shown> {
    setup.context.scene = Some(Arc::new(scene));
    shown(&render(&doc, setup))
}

#[test]
fn a_word_list_label_takes_the_symbol_of_an_installed_font() {
    let arrow = face("➢AV", "Weavon Arrow", "WeavonArrow", 400, false, 700);
    let mut setup = run(&[&arrow], false, &[]);
    let shown = render_scene(list_with_label("➢"), &mut setup);
    assert_drawn_by(&shown, '➢', "WeavonArrow");
    assert_eq!(glyph_warnings(&setup.context), Vec::<String>::new());
}

#[test]
fn a_word_list_label_takes_the_nearest_symbol_when_no_font_has_its_own() {
    let mut setup = run(&[], false, &[]);
    let shown = render_scene(list_with_label("➢"), &mut setup);
    assert_drawn_by(&shown, '►', "Arimo-Regular");
    assert_eq!(glyph_warnings(&setup.context), Vec::<String>::new());
}

#[test]
fn each_word_paragraph_takes_its_font_or_a_font_with_the_same_widths() {
    let cambria = installed("Cambria", "TestCambria");
    let carlito = installed("Carlito", "TestCarlito");
    let mut setup = run(&[&cambria, &carlito], false, &[]);
    let paras = [
        ("Cambria", "Q"),
        ("Cambria, serif", "J"),
        ("Calibri", "Y"),
        ("Verdana", "Z"),
    ];
    let shown = render_scene(paragraphs(&[], &paras), &mut setup);
    assert_drawn_by(&shown, 'Q', "TestCambria");
    assert_drawn_by(&shown, 'J', "TestCambria");
    assert_drawn_by(&shown, 'Y', "TestCarlito");
    assert_drawn_by(&shown, 'Z', "Arimo-Regular");
    assert_eq!(
        substitutions(&setup),
        ["The PDF uses Arimo in place of the font Verdana."]
    );
}

#[test]
fn bold_word_text_takes_the_bold_face_for_each_name_of_its_font() {
    let regular = installed("Verdana", "Verdana-Regular");
    let bold = face("Z", "Verdana", "Verdana-Bold", 700, false, 700);
    for names in [
        ["Verdana-Regular", "Verdana"],
        ["Verdana", "Verdana-Regular"],
    ] {
        let mut setup = run(&[&regular, &bold], false, &[]);
        let (mut doc, scene) = paragraphs(&[], &names.map(|name| (name, "Z")));
        for block in &mut doc.blocks {
            let Block::Para(text) = block else { continue };
            *text = vec![Inline::Strong(std::mem::take(text))];
        }
        let shown = render_scene((doc, scene), &mut setup);
        assert_drawn_by(&shown, 'Z', "Verdana-Bold");
        assert_eq!(substitutions(&setup), Vec::<String>::new());
    }
}

#[test]
fn an_option_or_a_style_sheet_selects_the_font_of_a_word_file() {
    let cambria = installed("Cambria", "TestCambria");
    let chosen = installed("Chosen", "TestChosen");
    let paras = [("Cambria", "Q")];
    let main = [("mainfont", "Chosen")];
    let mut setup = run(&[&cambria, &chosen], false, &[]);
    let shown = render_scene(paragraphs(&main, &paras), &mut setup);
    assert_drawn_by(&shown, 'Q', "TestChosen");
    assert_eq!(
        substitutions(&setup),
        ["The PDF uses Chosen in place of the font Cambria."]
    );
    let css = [("pdf-css", "p { font-family: Chosen; }")];
    let mut setup = run(&[&cambria, &chosen], false, &[]);
    let shown = render_scene(paragraphs(&css, &paras), &mut setup);
    assert_drawn_by(&shown, 'Q', "TestChosen");
}

#[test]
fn a_word_file_in_a_sandbox_uses_the_core_fonts() {
    let calibri = installed("Calibri", "TestCalibri");
    let mut setup = run(&[&calibri], true, &[]);
    let shown = render_scene(paragraphs(&[], &[("Calibri", "Q")]), &mut setup);
    assert_drawn_by(&shown, 'Q', "Arimo-Regular");
}

#[test]
fn only_the_core_font_changes_its_size_for_a_word_font() {
    let han = face("测", "Weavon Han", "WeavonHan", 400, false, 1000);
    let mut setup = run(&[&han], false, &[]);
    let (doc, scene) = paragraphs(&[], &[("Calibri", "Q测")]);
    setup.context.scene = Some(Arc::new(scene));
    let pdf = inflated(&render(&doc, &mut setup));
    let sizes = pdf
        .split(" Tf")
        .filter_map(|part| part.split(' ').next_back());
    let sizes: Vec<_> = sizes.take(2).collect();
    assert_eq!(sizes, ["9.15", "10"], "the letter, then the Han character");
}
