//! Checks that the txt2tags writer marks a header with one `=` per level on
//! each side, past level 5 too, and with none for a level below 1.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_light::writer("t2t").ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

fn header(level: i64) -> Block {
    Block::header(level, Attr::default(), vec![Inline::Str("a".into())])
}

#[test]
fn t2t_writer_repeats_header_markers_past_level_five_like_pandoc() -> TestResult {
    for level in [6_usize, 7, 9, 12, 20] {
        let markers = "=".repeat(level);
        let expected = format!("{markers} a {markers}\n");
        assert_eq!(write(vec![header(i64::try_from(level)?)])?, expected);
    }
    assert_eq!(
        write(vec![Block::BulletList(vec![vec![header(6)]])])?,
        "- ====== a ======\n"
    );
    Ok(())
}

#[test]
fn t2t_writer_drops_header_markers_below_level_one_like_pandoc() -> TestResult {
    assert_eq!(write(vec![header(0)])?, " a \n");
    assert_eq!(write(vec![header(-1)])?, " a \n");
    Ok(())
}

#[test]
fn t2t_writer_keeps_headers_up_to_level_five() -> TestResult {
    assert_eq!(write(vec![header(1)])?, "= a =\n");
    assert_eq!(write(vec![header(5)])?, "===== a =====\n");
    Ok(())
}
