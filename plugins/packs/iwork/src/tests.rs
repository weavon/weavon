#[path = "../tests/fixtures/mod.rs"]
mod fixtures;

use weavon_ast::json::from_json;
use weavon_ast::{Block, Inline};
use weavon_plugin_sdk::{Failure, run_on_bytes};

use fixtures::*;

fn convert(input: &[u8]) -> String {
    let run = run_on_bytes(crate::run, input);
    assert_eq!(run.status, 0, "the plugin fails");
    canonical_outline(&run.output)
}

fn status(input: &[u8]) -> i32 {
    run_on_bytes(crate::run, input).status
}

const UNKNOWN: i32 = Failure::UnknownFormat.status();
const MALFORMED: i32 = Failure::Malformed.status();
const LIMIT: i32 = Failure::Limit.status();

#[test]
fn pages_document_gives_headings_paragraphs_and_the_table_at_its_attachment() {
    assert_eq!(convert(&pages()), PAGES_OUTLINE);
}

#[test]
fn package_in_one_bundle_folder_gives_the_same_document() {
    let mut files: Vec<(String, Vec<u8>)> = pages_files()
        .into_iter()
        .map(|(name, data)| (format!("Report.pages/{name}"), data))
        .collect();
    files.push(("__MACOSX/Report.pages/._preview.jpg".to_owned(), vec![0; 4]));
    let named: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, data)| (name.as_str(), data.as_slice()))
        .collect();
    assert_eq!(convert(&zip(&named)), PAGES_OUTLINE);
}

#[test]
fn keynote_slides_give_sections_with_titles_bodies_and_notes() {
    assert_eq!(convert(&keynote()), KEYNOTE_OUTLINE);
}

#[test]
fn slide_nodes_set_the_order_of_the_slides() {
    let reversed = package(&keynote_files([200, 100]), "");
    assert_eq!(
        convert(&reversed),
        "\
h1#slide-1: Slide 1
para: Closing remarks
h1#slide-2: Welcome
para: First point
para: Second point
div.notes> para: Greet the room."
    );
}

#[test]
fn numbers_sheets_give_headings_and_trimmed_tables() {
    assert_eq!(convert(&numbers()), NUMBERS_OUTLINE);
}

#[test]
fn package_with_no_text_gives_the_preview_notice() {
    assert_eq!(convert(&preview_only()), preview_outline("preview.jpg"));
    let only_image = zip(&[("QuickLook/Preview.jpg", b"\xFF\xD8")]);
    assert_eq!(
        convert(&only_image),
        preview_outline("QuickLook/Preview.jpg")
    );
}

#[test]
fn iwork_09_index_gives_its_paragraphs() {
    assert_eq!(
        convert(&legacy_pages()),
        "para: Minutes of the meeting\npara: Next steps"
    );
    let other_root = zip(&[("index.xml", b"<html><p>x</p></html>")]);
    assert_eq!(status(&other_root), UNKNOWN);
    let deep = format!(
        r#"<sl:document xmlns:sl="http://developer.apple.com/namespaces/sl">{}{}</sl:document>"#,
        "<a>".repeat(200),
        "</a>".repeat(200)
    );
    assert_eq!(status(&zip(&[("index.xml", deep.as_bytes())])), LIMIT);
}

#[test]
fn long_paragraph_continues_in_a_new_paragraph_at_the_inline_cap() {
    let words = vec!["word"; 5_000].join(" ");
    let document = iwa(&[text_storage(10, &words)]);
    let run = run_on_bytes(crate::run, &pages_with_document(&document));
    assert_eq!(run.status, 0);
    let doc = from_json(std::str::from_utf8(&run.output).unwrap_or_default());
    let blocks = doc.map(|doc| doc.blocks).unwrap_or_default();
    let words: Vec<usize> = blocks
        .iter()
        .map(|block| match block {
            Block::Para(inlines) => inlines
                .iter()
                .filter(|inline| matches!(inline, Inline::Str(_)))
                .count(),
            _ => 0,
        })
        .collect();
    assert_eq!(words, [4_096, 904]);
}

#[test]
fn snappy_stream_with_each_element_type_decompresses() {
    let mut elements = vec![0x0C];
    elements.extend_from_slice(b"abcd");
    elements.extend_from_slice(&[0x01, 0x04]);
    elements.extend_from_slice(&[0x13, 2, 0, 0, 0]);
    elements.extend_from_slice(&[0x06, 13, 0]);
    let long = vec![b'z'; 100];
    elements.push(60 << 2);
    elements.push(99);
    elements.extend_from_slice(&long);
    let stream = raw_stream(115, &elements);
    let data = chunks(&[stream]);
    let mut expected = b"abcdabcdcdcdcab".to_vec();
    expected.extend_from_slice(&long);
    assert_eq!(
        crate::snappy::decompress(&data, crate::MAX_IWA_BYTES),
        Ok(expected)
    );
}

#[test]
fn hostile_inputs_end_with_a_status() {
    assert_eq!(status(b""), UNKNOWN);
    assert_eq!(status(b"not a zip archive"), UNKNOWN);
    assert_eq!(
        status(&zip(&[("word/document.xml", b"<w:document/>")])),
        UNKNOWN
    );
    let escape = zip(&[
        ("../Index/Document.iwa", b"\0\0\0\0"),
        ("Index/../Index/Document.iwa", b"\0\0\0\0"),
    ]);
    assert_eq!(status(&escape), UNKNOWN);

    let document = |data: Vec<u8>| status(&pages_with_document(&data));
    assert_eq!(
        document(chunks(&[raw_stream(u64::from(u32::MAX), &[])])),
        LIMIT
    );
    assert_eq!(document(chunks(&[raw_stream(8, &[0x0E, 5, 0])])), MALFORMED);
    assert_eq!(
        document(chunks(&[raw_stream(6, &[0x04, b'a', b'b', 0x0E, 0, 0])])),
        MALFORMED
    );
    assert_eq!(document(chunks(&[raw_stream(4, &[0x0C, b'a'])])), MALFORMED);
    assert_eq!(
        document(chunks(&[raw_stream(1, &[0x0C, 1, 2, 3, 4])])),
        MALFORMED
    );
    assert_eq!(document(chunks(&[vec![0x80]])), MALFORMED);
    assert_eq!(document(chunks(&[snappy(&[0x80])])), MALFORMED);
    assert_eq!(document(vec![1, 1, 0, 0, 0]), MALFORMED);
    assert_eq!(document(vec![0, 9, 0, 0, 1]), MALFORMED);
    assert_eq!(document([0, 1, 0, 0, 0].repeat(4_097)), LIMIT);

    let mut truncated = records(&[text_storage(10, "Text")]);
    truncated.truncate(truncated.len() - 2);
    assert_eq!(document(chunks(&[snappy(&truncated)])), MALFORMED);

    let bomb = vec![0; 9 << 20];
    assert_eq!(status(&zip(&[("Index/Document.iwa", &bomb)])), LIMIT);
}

#[test]
fn decompressed_bytes_of_one_file_stop_at_their_cap() {
    let record = records(&[object(5, 9, Proto::default().bytes(1, &[7; 1_000]), &[])]);
    let file = |data: Vec<u8>| {
        let streams: Vec<Vec<u8>> = data
            .chunks(crate::MAX_CHUNK_BYTES as usize)
            .map(snappy)
            .collect();
        pages_with_document(&chunks(&streams))
    };
    let count = crate::MAX_IWA_BYTES as usize / record.len();
    assert_eq!(status(&file(record.repeat(count))), 0);
    assert_eq!(status(&file(record.repeat(count + 1))), LIMIT);
}

#[test]
fn later_object_with_the_same_identifier_is_dropped() {
    let document = iwa(&[
        text_storage(10, "First"),
        text_storage(11, "Second"),
        text_storage(10, "Again"),
    ]);
    assert_eq!(
        convert(&pages_with_document(&document)),
        "para: First\npara: Second"
    );
}

#[test]
fn objects_stop_at_their_cap() {
    let many: Vec<Object> = (1..=crate::MAX_OBJECTS as u64 + 1)
        .map(|id| object(id, 9, Proto::default(), &[]))
        .collect();
    assert_eq!(status(&pages_with_document(&iwa(&many))), LIMIT);
}

#[test]
fn table_larger_than_the_cell_cap_is_a_limit() {
    let mut far = vec![None; 999];
    far.push(Some(CellValue::Text(1)));
    let tiles = tile(vec![
        tile_row(0, &[Some(CellValue::Text(1))], false),
        tile_row(999, &far, false),
    ]);
    let document = iwa(&[
        object(
            40,
            TABLE_MODEL,
            table_model("Wide", (1_000, 1_000), 50, 60, None),
            &[50, 60],
        ),
        object(50, TILE, tiles, &[]),
        object(60, DATA_LIST, data_list(1, &[(1, "x")]), &[]),
    ]);
    assert_eq!(status(&pages_with_document(&document)), LIMIT);
}
