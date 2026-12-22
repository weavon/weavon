//! The fonts of a Word source, with installed synthetic faces in an in-memory
//! host.

use std::sync::Arc;

use weavon_ast::Block;
use weavon_scene::tree::{Slot, TreePath};
use weavon_scene::{
    Attach, DocSettings, Family, LevelDef, ListDef, ListInstance, ListLevel, ListMark, ListRef,
    NonEmpty, ParaFormat, ParaPiece, Paragraph, Run, RunFormat, RunKind, SceneBuilder, SceneDoc,
    Section, SectionKind,
};

use super::css::{
    Run as Setup, Shown, assert_drawn_by, face, glyph_warnings, para, render, run, shown,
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
    let section = Section::new(SectionKind::Word {
        section: Box::default(),
    });
    b.end_section(section).unwrap();
    let scene = b.finish(&doc).scene;
    (doc, scene)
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
