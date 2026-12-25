use super::*;

fn image(url: &str, version: Version) -> String {
    let doc = Pandoc {
        meta: Default::default(),
        blocks: vec![Block::Para(vec![Inline::image(
            Attr::default(),
            vec![],
            Target::new(url, ""),
        )])],
    };
    let html = write(
        &doc,
        &WriterOptions::default(),
        &mut Context::pure(),
        version,
    )
    .unwrap();
    html.trim_start_matches("<p>")
        .trim_end_matches("</p>")
        .to_owned()
}

#[test]
fn the_type_of_the_extension_picks_the_element() {
    for (url, element) in [
        ("a.png", "img"),
        ("a", "img"),
        ("a.so", "embed"),
        ("a.exe", "embed"),
        ("a.ttf", "embed"),
        ("a.css", "embed"),
        ("a.xyz", "embed"),
        ("a.pdf", "embed"),
        ("a.mp4", "video"),
        ("a.ogg", "audio"),
        ("a.yaml", "img"),
        ("a.heic", "img"),
        ("a.ipynb", "img"),
    ] {
        let html = image(url, Version::Html5);
        assert!(html.starts_with(&format!("<{element} ")), "{url}: {html}");
    }
}

#[test]
fn the_types_without_a_table_lookup_are_images_in_the_table() {
    for extension in inlines::IMAGES_WITHOUT_TABLE_LOOKUP {
        let mime = weavon_archive::mime::by_extension(extension);
        assert!(mime.is_some_and(|mime| mime.starts_with("image/")));
    }
}

#[test]
fn an_epub_image_with_no_description_has_an_empty_alt() {
    assert_eq!(
        image("a.png", Version::Epub3),
        r#"<img src="a.png" alt="" />"#
    );
    assert_eq!(image("a.png", Version::Html5), r#"<img src="a.png" />"#);
    assert_eq!(image("a.so", Version::Epub3), r#"<embed src="a.so" />"#);
}
