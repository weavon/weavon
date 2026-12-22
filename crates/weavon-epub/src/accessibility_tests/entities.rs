use super::*;

const PAGES: [&str; 5] = [
    "OPS/p0.xhtml",
    "OPS/p1.xhtml",
    "OPS/p2.xhtml",
    "OPS/p3.xhtml",
    "OPS/p4.xhtml",
];

fn nested_entities(levels: usize) -> String {
    let mut subset = "<!DOCTYPE html [<!ENTITY lol0 \"lol\">".to_owned();
    for level in 1..=levels {
        let references = format!("&lol{};", level - 1).repeat(10);
        subset += &format!("<!ENTITY lol{level} \"{references}\">");
    }
    subset + "]>"
}

fn with_entities(count: usize, levels: usize, html: &str) -> Files {
    let mut items = String::new();
    let mut spine = String::new();
    let mut book = epub3();
    for name in &PAGES[..count] {
        let id = &name[4..6];
        items += &format!(
            "<item id=\"{id}\" href=\"{id}.xhtml\" media-type=\"application/xhtml+xml\"/>"
        );
        spine += &format!("<itemref idref=\"{id}\"/>");
        let text = page("").replace("<p>Text.</p>", html);
        book.0.push((name, nested_entities(levels) + &text));
    }
    book.edit(PACKAGE, "</manifest>", &(items + "</manifest>"))
        .edit(PACKAGE, "</spine>", &(spine + "</spine>"))
}

fn check_within(book: &Files, max_input_size: u64) -> weavon_core::Result<Vec<Finding>> {
    let mut context = Context::pure();
    context.limits.max_input_size = max_input_size;
    check(&book.zip(), &mut context)
}

#[test]
fn epub_a11y_stops_at_the_entity_limit_of_a_page() {
    let error = check_within(&with_entities(5, 7, "<p>&lol7;</p>"), 512 << 10).unwrap_err();
    assert!(error.to_string().contains("OPS/p0.xhtml"), "{error}");
    assert!(error.to_string().contains("entity expansion"), "{error}");
}

#[test]
fn epub_a11y_stops_at_the_entity_limit_of_a_book() {
    let html = "<p>&lol6;</p>";
    assert_eq!(
        check_within(&with_entities(1, 6, html), 40 << 20),
        Ok(vec![])
    );
    let error = check_within(&with_entities(5, 6, html), 40 << 20).unwrap_err();
    assert!(error.to_string().contains("OPS/p4.xhtml"), "{error}");
    assert!(error.to_string().contains("entity expansion"), "{error}");
}

#[test]
fn epub_a11y_counts_the_entities_of_each_file() {
    let references = 10 * "&lol0;".len() as u64;
    let text = "lol".len() as u64;
    let entity = (1 + 10 + 100 + 1_000) * references + 10_000 * text;
    let page = with_entities(
        2,
        4,
        "<p title=\"&lol4;\">&lol4;<b title='x'/><!-- &lol4; --><![CDATA[&lol4;]]> &amp;&#65;&eacute;</p>",
    );
    assert_eq!(check_within(&page, 4 * entity), Ok(vec![]));
    assert!(check_within(&page, 4 * entity - 1).is_err());

    let markup = with_entities(1, 4, "&row;").edit(
        PAGES[0],
        "]>",
        "<!-- <!ENTITY row \"\"> --><!ENTITY % row \"\">\
         <!ENTITY row '<p title=\"&lol4;\">&lol4;</p>'><!ENTITY row \"\">]>",
    );
    let row = "<p title=\"&lol4;\">&lol4;</p>".len() as u64;
    assert_eq!(check_within(&markup, 2 * entity + row), Ok(vec![]));
    assert!(check_within(&markup, 2 * entity + row - 1).is_err());

    let broken = with_entities(3, 4, "<p>&lol4;</p><br>");
    assert_eq!(check_within(&broken, 3 * entity).unwrap().len(), 3);
    let error = check_within(&broken, 3 * entity - 1).unwrap_err();
    assert!(error.to_string().contains("OPS/p2.xhtml"), "{error}");

    let mut package = with_entities(1, 4, "<p>&lol4;</p>").edit(PACKAGE, ">Book<", ">&lol4;<");
    package.0[1].1.insert_str(0, &nested_entities(4));
    assert_eq!(check_within(&package, 2 * entity), Ok(vec![]));
    assert!(check_within(&package, 2 * entity - 1).is_err());
}

#[test]
fn epub_a11y_reads_entities_that_never_end() {
    let mut chain =
        "<!DOCTYPE html [<!ENTITY self \"&self;\"><!ENTITY amp \"&#38;#38;\">".to_owned();
    for level in 0..20_000 {
        chain += &format!("<!ENTITY n{level} \"&n{};\">", level + 1);
    }
    chain += "]><html";
    for html in ["<p><br></p>&n0;", "<p>&self;</p>", "<p title=\"&self;\"/>"] {
        let book = epub3().page(html).edit(PAGE, "<html", &chain);
        assert_eq!(book.ids(), ["epub-a11y-unreadable-file"], "{html}");
    }
    let amp = epub3().page("<p>&amp;</p>").edit(PAGE, "<html", &chain);
    assert_eq!(amp.findings(), []);
}

#[test]
fn epub_a11y_refuses_an_external_entity_in_native_mode() {
    let book = epub3().page("<p>&x;</p>").edit(
        PAGE,
        "<html",
        "<!DOCTYPE html [<!ENTITY x SYSTEM \"x.txt\">]><html",
    );
    assert_eq!(book.ids(), ["epub-a11y-unreadable-file"]);
    let mut native = Context::pure().with_compat(CompatMode::Native);
    let error = check(&book.zip(), &mut native).unwrap_err();
    assert!(error.to_string().contains("external entity &x;"), "{error}");
}
