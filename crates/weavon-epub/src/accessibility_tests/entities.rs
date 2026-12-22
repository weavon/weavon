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

fn entity_bytes() -> u64 {
    let references = 10 * "&lol0;".len() as u64;
    let text = "lol".len() as u64;
    (1 + 10 + 100 + 1_000) * references + 10_000 * text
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
    let entity = entity_bytes();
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

#[test]
fn epub_a11y_counts_no_entity_after_an_xml_error() {
    let mut book = with_entities(3, 4, "<p>&lol4;</p>");
    for (index, html) in [
        "<p><br></p>&lol4;",
        "<p>&none;&lol4;</p>",
        "<p>&lol4;</p><br></p>&lol4;",
    ]
    .into_iter()
    .enumerate()
    {
        book = book.edit(PAGES[index], "<p>&lol4;</p>", html);
    }
    let entity = entity_bytes();
    assert_eq!(check_within(&book, entity).unwrap().len(), 3);
    assert!(check_within(&book, entity - 1).is_err());
}

fn read(book: &Files, mode: CompatMode, max_input_size: u64) -> weavon_core::Result<Pandoc> {
    let Some(weavon_core::Reader::Binary(reader)) = crate::reader("epub") else {
        panic!("EPUB reader missing");
    };
    let mut context = Context::pure().with_compat(mode);
    context.limits.max_input_size = max_input_size;
    reader.read(
        &book.zip(),
        &weavon_core::ReaderOptions::default(),
        &mut context,
    )
}

#[test]
fn native_epub_stops_at_the_entity_limit_of_a_book() {
    for (book, limit, chapter) in [
        (with_entities(5, 8, "<p>&lol8;</p>"), 512 << 10, PAGES[0]),
        (with_entities(5, 8, "<p>&lol8;</p>"), 40 << 20, PAGES[0]),
        (with_entities(5, 6, "<p>&lol6;</p>"), 40 << 20, PAGES[4]),
        (
            with_entities(5, 4, "<br><p>&nbsp;<br>&lol4;"),
            5 * entity_bytes() - 1,
            PAGES[4],
        ),
    ] {
        let error = read(&book, CompatMode::Native, limit).unwrap_err();
        assert!(error.to_string().contains(chapter), "{error}");
        assert!(error.to_string().contains("entity expansion"), "{error}");
        assert!(read(&book, CompatMode::Pandoc3_14, limit).is_ok());
    }
    let book = with_entities(5, 4, "<br><p>&nbsp;<br>&lol4;");
    assert!(read(&book, CompatMode::Native, 5 * entity_bytes()).is_ok());
}

#[test]
fn native_epub_refuses_each_use_of_an_external_entity() {
    let subset = "[<!ENTITY x SYSTEM \"x.txt\"><!ENTITY in '<b>&x;</b>'>]";
    let doctype = format!("<!DOCTYPE html {subset}>");
    let public = "<!DOCTYPE html [<!ENTITY x PUBLIC '-//X' 'x.txt'><!ENTITY x 'y'>]>";
    let parameter = "<!DOCTYPE html [<!ENTITY % x SYSTEM 'x.txt'> %x; ]>";
    let many_breaks = "<br>".repeat(300) + "&x;";
    for (prologue, html, name) in [
        (&*doctype, "<p>&x;</p>", "&x;"),
        (
            &*format!("<!-- <!DOCTYPE --> {doctype}"),
            "<p>&x;</p>",
            "&x;",
        ),
        (
            &*format!("<!-- <!DOCTYPE html [] --><?a <!DOCTYPE ?>{doctype}"),
            "<p>&x;</p>",
            "&x;",
        ),
        (&*format!("<!doctype html {subset}>"), "<p>&x;</p>", "&x;"),
        (&*doctype, "<p>&nbsp;&none;&x;</p>", "&x;"),
        (&*doctype, "<p>one<br>&x;", "&x;"),
        (&*doctype, &*many_breaks, "&x;"),
        (&*doctype, "<p title=\"&x;\">x</p>", "&x;"),
        (&*doctype, "<p>&in;</p>", "&x;"),
        (public, "<p>&x;</p>", "&x;"),
        (parameter, "<p>x</p>", "%x;"),
    ] {
        let book = epub3()
            .page(html)
            .edit(PAGE, "<html", &format!("{prologue}<html"));
        let error = read(&book, CompatMode::Native, 1 << 20).map(|_| (prologue, html));
        let error = error.unwrap_err().to_string();
        let expected = format!("external entity {name} (system identifier \"x.txt\")");
        assert!(error.contains(&expected), "{prologue} {html}: {error}");
        assert!(read(&book, CompatMode::Pandoc3_14, 1 << 20).is_ok());
    }
}

#[test]
fn native_epub_reads_a_chapter_that_uses_no_external_entity() {
    let declared = "<!DOCTYPE html [<!ENTITY x SYSTEM \"x.txt\"><!ENTITY % y SYSTEM \"y.txt\">]>";
    let breaks = "<p>one<br>&nbsp;two<p>three".to_owned() + &"<br>".repeat(300);
    for (prologue, html) in [
        ("<!DOCTYPE html [<!ENTITY a \"A\">]>", &*breaks),
        (declared, &*breaks),
        (
            declared,
            "<p>one<!-- &x; --><![CDATA[&x;]]> 5 %y; &amp;x;</p>",
        ),
        (
            "<!DOCTYPE html [<!ENTITY x 'y'><!ENTITY x SYSTEM 'x.txt'>]>",
            "<p>one&x;</p>",
        ),
        (
            "<!DOCTYPE html [<!ENTITY x SYSTEMX 'x.txt'>]>",
            "<p>one&x;</p>",
        ),
        (
            "<!-- <!DOCTYPE html [<!ENTITY x SYSTEM 'x.txt'>]> -->",
            "<p>one&x;</p>",
        ),
    ] {
        let book = epub3()
            .page(html)
            .edit(PAGE, "<html", &format!("{prologue}<html"));
        let doc =
            read(&book, CompatMode::Native, 1 << 20).map_err(|error| format!("{html}: {error}"));
        assert!(
            format!("{:?}", doc.unwrap().blocks).contains("one"),
            "{html}"
        );
    }
    let deep = "<blockquote>".repeat(300) + "x" + &"</blockquote>".repeat(300);
    let book = epub3()
        .page(&deep)
        .edit(PAGE, "<html", &format!("{declared}<html"));
    let error = read(&book, CompatMode::Native, 1 << 20).unwrap_err();
    assert!(error.to_string().contains("nested too deeply"), "{error}");
}
