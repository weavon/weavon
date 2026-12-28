use super::*;
use weavon_core::{LogMessage, MediaItem};

#[test]
fn pptx_reports_once_that_an_svg_image_has_no_png_copy() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="9000" height="50"/>"#;
    let image = || {
        Block::Para(vec![Inline::image(
            Attr::default(),
            vec![Inline::Str("diagram".into())],
            Target::new("media/wide.svg", ""),
        )])
    };
    let doc = Pandoc {
        blocks: vec![header(1, "One"), image(), header(1, "Two"), image()],
        ..Pandoc::default()
    };
    let mut context = native();
    context.media.insert(
        "media/wide.svg",
        MediaItem {
            mime_type: "image/svg+xml".into(),
            contents: svg.to_vec(),
        },
    );
    let parts = pptx_parts(&write(&doc, &WriterOptions::default(), &mut context).unwrap());
    assert!(
        parts
            .keys()
            .any(|path| path.starts_with("ppt/media/") && path.ends_with(".svg")),
        "{:?}",
        parts.keys()
    );
    assert!(
        matches!(
            context.log(),
            [LogMessage::CouldNotConvertImage(source, _)] if source == "media/wide.svg"
        ),
        "{:?}",
        context.log()
    );
}
