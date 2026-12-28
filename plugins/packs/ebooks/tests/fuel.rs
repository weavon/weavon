//! Long and damaged books in hosts with little fuel.

mod fixtures;

use weavon_plugin_kit::testing::{
    check_each_fuel, check_no_host_error, damaged_files, module, repeat_part,
};

use fixtures::{Header, palmdb};

const PACK: &str = "weavon-plugin-ebooks";

/// The start of a file, the part that the file has many times, and its end.
const LONG: [(&str, [&str; 3]); 12] = [
    (
        "paragraphs",
        ["<html><body>", "<p>a b</p>", "</body></html>"],
    ),
    (
        "empty paragraphs",
        ["<html><body>", "<p>", "</body></html>"],
    ),
    (
        "attributes",
        ["<html><body>", r#"<p a="1" b="2" c="3">"#, "</body></html>"],
    ),
    (
        "links",
        [
            "<html><body>",
            r#"<a href="http://a/">b</a>"#,
            "</body></html>",
        ],
    ),
    (
        "character references",
        ["<html><body><p>", "&lt;", "</p></body></html>"],
    ),
    (
        "wide characters",
        [
            "<html><body><p>",
            "\u{44F}\u{20AC}\u{65E5}",
            "</p></body></html>",
        ],
    ),
    (
        "digits of a link",
        ["<html><body><a filepos=", "0", ">b</a></body></html>"],
    ),
    (
        "letters after an ampersand",
        ["<html><body><p>&", "a", "</p></body></html>"],
    ),
    (
        "letters of an attribute",
        [r#"<html><body><a href=""#, "a", r#"">b</a></body></html>"#],
    ),
    (
        "spaces in a tag",
        ["<html><body><p", "\t", ">b</p></body></html>"],
    ),
    (
        "spaces of a listing",
        ["<html><body><pre>a", "\u{A0}", "</pre></body></html>"],
    ),
    (
        "words between two names",
        ["<html><body><p>&nosuch;", "a ", "&alpha;</p></body></html>"],
    ),
];

/// The same parts of the page of an XPS document.
const LONG_PAGES: [(&str, [&str; 3]); 2] = [
    (
        "distances",
        [
            r#"<Glyphs OriginX="9" OriginY="9" FontRenderingEmSize="9" UnicodeString="abc" Indices=""#,
            ",60;",
            r#""/>"#,
        ],
    ),
    (
        "names",
        [
            "",
            r#"<Glyphs Name="G#" OriginX="9" OriginY="9" FontRenderingEmSize="9" UnicodeString="a"/>"#,
            "",
        ],
    ),
];

/// An XPS document whose page has `content`.
fn xps(content: &[u8]) -> Vec<u8> {
    let mut files = fixtures::xps_files(false);
    for (_, page) in files
        .iter_mut()
        .filter(|(name, _)| name.ends_with(".fpage"))
    {
        let start = br#"<FixedPage xmlns="http://schemas.microsoft.com/xps/2005/06">"#;
        *page = [start, content, b"</FixedPage>"].concat();
    }
    fixtures::zip_owned(&files)
}

/// A Mobipocket book with the text `html` and no compression.
fn book(html: &[u8]) -> Vec<u8> {
    let texts: Vec<Vec<u8>> = html.chunks(4_096).map(<[u8]>::to_vec).collect();
    let mut header = Header::new(6);
    header.compression = 1;
    header.text_length = html.len() as u32;
    header.record_count = texts.len() as u16;
    header.first_non_book = texts.len() as u32 + 1;
    header.full_name = "N".to_owned();
    let records = [vec![header.record()], texts].concat();
    palmdb("N", b"BOOKMOBI", &records)
}

#[test]
fn books_with_one_part_many_times_end_with_a_status_in_each_limit() {
    let files = LONG.into_iter().flat_map(|(name, parts)| {
        [60_000, 600_000].map(|len| {
            (
                format!("{name}, {len} bytes"),
                book(&repeat_part(parts, len)),
            )
        })
    });
    let pages = LONG_PAGES.into_iter().flat_map(|(name, parts)| {
        [60_000, 300_000].map(|len| {
            (
                format!("{name}, {len} bytes"),
                xps(&repeat_part(parts, len)),
            )
        })
    });
    let info = repeat_part(
        ["<ComicInfo><Writer>", "a, ", "</Writer></ComicInfo>"],
        600_000,
    );
    let comic = fixtures::zip_owned(&fixtures::comic_files(&info));
    let comic = [("writers of a comic".to_owned(), comic)];
    let files: Vec<_> = files.chain(pages).chain(comic).collect();
    check_no_host_error(module(PACK), &files);
}

#[test]
fn damaged_books_end_with_a_status_at_each_fuel() {
    let files = [
        (
            "a Kindle book",
            fixtures::kf8_book(fixtures::Packing::PalmDoc),
        ),
        ("a comic", fixtures::comic()),
        ("a script", fixtures::FDX.as_bytes().to_vec()),
        ("an XPS document", fixtures::xps(false)),
    ];
    let files = files.into_iter();
    let files = files.flat_map(|(name, file)| damaged_files(name, &file));
    check_each_fuel(module(PACK), &files.collect::<Vec<_>>());
}

#[test]
fn books_with_nested_marks_end_with_a_status_at_each_depth() {
    /// The start of a text, and the mark that opens many times.
    const MARKS: [(&str, &str); 7] = [
        ("", r#"<a href="http://a/">"#),
        ("<code>", r#"<a href="http://a/">"#),
        ("", "<b>"),
        ("", "<blockquote>"),
        ("", "<ul><li>"),
        ("", "<ol><li>"),
        ("", r#"<blockquote><a href="http://a/">"#),
    ];
    let files = MARKS.into_iter().flat_map(|(start, mark)| {
        (70..=130).map(move |depth| {
            let html = format!("<html><body>{start}{}a", mark.repeat(depth));
            (format!("{start} {depth} of {mark}"), book(html.as_bytes()))
        })
    });
    let pages = (70..=130).map(|depth| {
        let start = r#"<Canvas RenderTransform="1,0,0,1,0,0">"#.repeat(depth);
        let page = start + &"</Canvas>".repeat(depth);
        (format!("{depth} of a canvas"), xps(page.as_bytes()))
    });
    let files: Vec<_> = files.chain(pages).collect();
    check_no_host_error(module(PACK), &files);
}

/// The text has the first bytes of long characters and not their other bytes.
#[test]
fn a_book_with_wrong_characters_ends_with_a_status_at_each_fuel() {
    let html = [b"<p>", [0xC2; 160_000].as_slice(), b"</p>"].concat();
    check_each_fuel(
        module(PACK),
        &[("wrong characters".to_owned(), book(&html))],
    );
}
