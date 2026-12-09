//! Tests of live Word fields (Zotero and Mendeley citations, `REF` and
//! `SEQ`) and of the `x_criticmarkup` round trip through DOCX.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_ast::walk::{Visitor, Walkable};
use weavon_ast::{
    Attr, Block, Caption, Citation, CitationMode, Inline, Meta, MetaValue, Pandoc, Target, Text,
};
use weavon_core::shared::stringify;
use weavon_core::{
    BinaryWriter, CompatMode, Context, Extension, Reader, ReaderOptions, Sources, TrackChanges,
    Writer, WriterOptions,
};

use crate::reader_tests::{Parts, docx};

const GIF: &str = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";

fn words(value: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (index, word) in value.split(' ').enumerate() {
        if index > 0 {
            out.push(Inline::Space);
        }
        if !word.is_empty() {
            out.push(Inline::Str(word.into()));
        }
    }
    out
}

fn native() -> Context {
    Context::pure().with_compat(CompatMode::Native)
}

fn live(blocks: Vec<Block>) -> Pandoc {
    let mut meta = Meta::default();
    meta.insert("docx-live-fields", MetaValue::MetaBool(true));
    Pandoc { meta, blocks }
}

fn write(doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Vec<u8> {
    let mut options = options.clone();
    options.native_features = context.compat_mode().is_native();
    crate::writer::DocxWriter
        .write(doc, &options, context)
        .unwrap()
}

fn write_native(doc: &Pandoc) -> Vec<u8> {
    write(doc, &WriterOptions::default(), &mut native())
}

fn critic_options() -> WriterOptions {
    let mut options = WriterOptions::default();
    options.extensions.enable(Extension::XCriticmarkup);
    options
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).unwrap();
    String::from_utf8(archive.read(name).unwrap().unwrap()).unwrap()
}

fn document_xml(bytes: &[u8]) -> String {
    part(bytes, "word/document.xml")
}

fn read(bytes: &[u8], context: &mut Context, options: &ReaderOptions) -> Pandoc {
    crate::convert::read_docx(bytes, options, context).unwrap()
}

fn read_native(bytes: &[u8], track_changes: TrackChanges) -> Pandoc {
    let mut options = ReaderOptions::default();
    options.track_changes = track_changes;
    read(bytes, &mut native(), &options)
}

/// Returns the instructions of the complex fields in an XML part.
fn instructions(xml: &str) -> Vec<String> {
    xml.split("<w:instrText xml:space=\"preserve\">")
        .skip(1)
        .filter_map(|rest| rest.split("</w:instrText>").next())
        .map(|text| {
            text.replace("&quot;", "\"")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&")
                .trim()
                .to_owned()
        })
        .collect()
}

/// Returns the value of each `name="…"` attribute in an XML part.
fn attribute_values(xml: &str, name: &str) -> Vec<String> {
    let needle = format!("{name}=\"");
    xml.split(&needle)
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .map(str::to_owned)
        .collect()
}

/// Collects each inline of a kind, in document order.
struct Collect<F: FnMut(&Inline) -> bool> {
    keep: F,
    found: Vec<Inline>,
}

impl<F: FnMut(&Inline) -> bool> Visitor for Collect<F> {
    fn inline(&mut self, inline: &Inline) {
        if (self.keep)(inline) {
            self.found.push(inline.clone());
        }
    }
}

fn collect(doc: &Pandoc, keep: impl FnMut(&Inline) -> bool) -> Vec<Inline> {
    let mut collector = Collect {
        keep,
        found: Vec::new(),
    };
    for block in &doc.blocks {
        block.query(&mut collector);
    }
    collector.found
}

fn cites(doc: &Pandoc) -> Vec<(Vec<Citation>, Vec<Inline>)> {
    collect(doc, |inline| matches!(inline, Inline::Cite(_)))
        .into_iter()
        .filter_map(|inline| match inline {
            Inline::Cite(b) => Some(*b),
            _ => None,
        })
        .collect()
}

fn spans(doc: &Pandoc, class: &str) -> Vec<(Attr, Vec<Inline>)> {
    collect(
        doc,
        |inline| matches!(inline, Inline::Span(b) if b.0.has_class(class)),
    )
    .into_iter()
    .filter_map(|inline| match inline {
        Inline::Span(b) => Some(*b),
        _ => None,
    })
    .collect()
}

fn citation(id: &str, prefix: &str, suffix: &str, mode: CitationMode) -> Citation {
    Citation {
        id: id.into(),
        prefix: words(prefix),
        suffix: words(suffix),
        mode,
        note_num: 0,
        hash: 0,
    }
}

fn reference(id: &str, title: &str) -> MetaValue {
    let mut map = std::collections::BTreeMap::new();
    map.insert("id".into(), MetaValue::MetaString(id.into()));
    map.insert("type".into(), MetaValue::MetaString("book".into()));
    map.insert("title".into(), MetaValue::MetaInlines(words(title)));
    MetaValue::MetaMap(map)
}

#[test]
fn zotero_citations_round_trip_through_live_fields() {
    let citations = vec![
        citation(
            "smith",
            "see",
            ", pp. 42-45, and more",
            CitationMode::NormalCitation,
        ),
        citation("jones", "", ", chap. 3", CitationMode::SuppressAuthor),
        citation("lee", "", ", 12", CitationMode::NormalCitation),
        citation("smith", "", "", CitationMode::AuthorInText),
    ];
    let display = words("(see Smith 2020, 42–45, and more; 2019, chap. 3; Lee, 12)");
    let mut doc = live(vec![Block::Para(vec![Inline::cite(
        citations.clone(),
        display.clone(),
    )])]);
    doc.meta.insert(
        "references",
        MetaValue::MetaList(vec![reference("smith", "A Book")]),
    );
    let bytes = write_native(&doc);
    let xml = document_xml(&bytes);
    let fields = instructions(&xml);
    assert_eq!(fields.len(), 1, "{xml}");
    let instruction = &fields[0];
    let json = instruction
        .strip_prefix("ADDIN ZOTERO_ITEM CSL_CITATION ")
        .expect(instruction);
    let tape = weavon_ast::json::parse_value(json, 64).unwrap();
    let root = tape.root();
    assert_eq!(
        root.lookup("citationID")
            .and_then(|id| id.as_str())
            .map(str::len),
        Some(8)
    );
    assert!(
        root.lookup("schema")
            .is_some_and(|value| value.as_str().is_some())
    );
    let properties = root.lookup("properties").unwrap();
    assert_eq!(
        properties.lookup("plainCitation").and_then(|v| v.as_str()),
        Some(stringify(&display).as_str())
    );
    let items: Vec<_> = root.lookup("citationItems").unwrap().items().collect();
    let text = |item: usize, key: &str| {
        items[item]
            .lookup(key)
            .map(|value| value.to_compact_json())
            .unwrap_or_default()
    };
    assert_eq!(text(0, "prefix"), "\"see\"");
    assert_eq!(text(0, "locator"), "\"42-45\"");
    assert_eq!(text(0, "label"), "\"page\"");
    assert_eq!(text(0, "suffix"), "\", and more\"");
    assert!(text(0, "itemData").contains("\"title\":\"A Book\""));
    assert_eq!(text(1, "suppress-author"), "true");
    assert_eq!(text(1, "label"), "\"chapter\"");
    assert_eq!(text(2, "locator"), "\"12\"");
    assert_eq!(text(2, "label"), "");
    assert_eq!(text(3, "author-only"), "true");
    assert_eq!(text(3, "itemData"), text(0, "itemData"));
    // The field shows the citation text until Word updates it.
    assert!(xml.contains("w:fldCharType=\"separate\""));
    assert!(xml.contains("Smith"));

    let back = read_native(&bytes, TrackChanges::AcceptChanges);
    let read = cites(&back);
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].0, citations);
    assert_eq!(read[0].1, display);
    let references = back.meta.get("references").expect("references");
    let MetaValue::MetaList(references) = references else {
        panic!("{references:?}");
    };
    assert_eq!(references.len(), 1);

    // The second round trip gives the same field.
    let again = write_native(&live(back.blocks));
    let again_fields = instructions(&document_xml(&again));
    let strip_data = |field: &str| {
        let tape = weavon_ast::json::parse_value(
            field
                .strip_prefix("ADDIN ZOTERO_ITEM CSL_CITATION ")
                .unwrap(),
            64,
        )
        .unwrap();
        tape.root()
            .lookup("citationItems")
            .unwrap()
            .items()
            .map(|item| {
                item.entries()
                    .filter(|(key, _)| *key != "itemData")
                    .map(|(key, value)| format!("{key}={}", value.to_compact_json()))
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(strip_data(&again_fields[0]), strip_data(instruction));
}

#[test]
fn citations_stay_plain_text_without_live_fields_or_in_compat_mode() {
    let cite = Inline::cite(
        vec![citation("smith", "", "", CitationMode::NormalCitation)],
        words("(Smith 2020)"),
    );
    let plain = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Para(vec![cite.clone()])],
    };
    let xml = document_xml(&write_native(&plain));
    assert!(!xml.contains("ZOTERO"), "{xml}");
    let compat = write(
        &live(vec![Block::Para(vec![cite])]),
        &WriterOptions::default(),
        &mut Context::pure(),
    );
    let xml = document_xml(&compat);
    assert!(!xml.contains("ZOTERO"), "{xml}");
    assert!(!xml.contains("fldChar"), "{xml}");
}

/// A paragraph with one complex field. The instruction is split into the
/// given fragments, each in its own `w:instrText` run.
fn field(label: &str, fragments: &[&str], result: &str) -> String {
    let mut out = format!(
        r#"<w:p><w:r><w:t xml:space="preserve">{label} </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r>"#
    );
    for fragment in fragments {
        let escaped = fragment
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('"', "&quot;");
        out.push_str(&format!(
            r#"<w:r><w:instrText xml:space="preserve">{escaped}</w:instrText></w:r>"#
        ));
    }
    out.push_str(&format!(
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{result}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#
    ));
    out
}

/// Returns the citations of each paragraph, or the paragraph text when it
/// has no citation.
fn paragraph_cites(doc: &Pandoc) -> Vec<Result<Vec<Citation>, String>> {
    doc.blocks
        .iter()
        .map(|block| {
            let Block::Para(inlines) = block else {
                return Err(String::new());
            };
            inlines
                .iter()
                .find_map(|inline| match inline {
                    Inline::Cite(b) => Some(b.0.clone()),
                    _ => None,
                })
                .ok_or_else(|| stringify(inlines).into_string())
        })
        .collect()
}

#[test]
fn native_reader_takes_zotero_and_mendeley_fields_split_over_runs() {
    let body = [
        field(
            "zotero",
            &[
                " ADDIN ZOTERO_ITEM CSL_CITATION {\"citationID\":\"x\",\"citationItems\":[",
                "{\"id\":\"a\",\"prefix\":\"see\",\"locator\":\"5\",\"label\":\"page\"},",
                "{\"id\":7,\"suppress-author\":true}]} ",
            ],
            "(see A, p. 5; 2020)",
        ),
        field(
            "mendeley",
            &[
                "ADDIN CSL_CITATION {\"citationItems\":[{\"itemData\":{\"id\":\"ITEM-1\",\"type\":\"book\",\"title\":\"T\"},\"suppress-author\":1}],\"schema\":\"s\"}",
            ],
            "(2021)",
        ),
        field(
            "broken",
            &["ADDIN ZOTERO_ITEM CSL_CITATION {\"citationItems\":[{\"id\":"],
            "(Broken)",
        ),
        field(
            "deep",
            &[&format!(
                "ADDIN ZOTERO_ITEM CSL_CITATION {}",
                "[".repeat(300) + &"]".repeat(300)
            )],
            "(Deep)",
        ),
        field(
            "large",
            &[
                "ADDIN ZOTERO_ITEM CSL_CITATION {\"citationItems\":[{\"id\":\"",
                &"a".repeat(crate::csl::MAX_INSTRUCTION_BYTES),
                "\"}]}",
            ],
            "(Large)",
        ),
    ]
    .concat();
    let bytes = docx(&body, &Parts::default());
    // Native mode reads citations also without the `citations` extension.
    let doc = read(&bytes, &mut native(), &ReaderOptions::default());
    let found = paragraph_cites(&doc);
    assert_eq!(
        found[0],
        Ok(vec![
            citation("a", "see", ", p. 5", CitationMode::NormalCitation),
            citation("7", "", "", CitationMode::SuppressAuthor),
        ])
    );
    assert_eq!(
        found[1],
        Ok(vec![citation(
            "ITEM-1",
            "",
            "",
            CitationMode::SuppressAuthor
        )])
    );
    assert_eq!(found[2], Err("broken (Broken)".into()));
    assert_eq!(found[3], Err("deep (Deep)".into()));
    assert_eq!(found[4], Err("large (Large)".into()));
    assert!(doc.meta.get("references").is_some());
}

#[test]
fn compat_reader_applies_the_pandoc_3_13_citation_rules() {
    let body = [
        field("lower", &["addin ZOTERO_ITEM CSL_CITATION {\"citationItems\":[{\"id\":\"a\"}]}"], "(X)"),
        field(
            "number",
            &["ADDIN ZOTERO_ITEM CSL_CITATION {\"citationItems\":[{\"id\":\"a\",\"suppress-author\":1}]}"],
            "(X)",
        ),
        field(
            "author",
            &["ADDIN ZOTERO_ITEM CSL_CITATION {\"citationItems\":[{\"id\":\"a\",\"author-only\":true}]}"],
            "(X)",
        ),
        field(
            "locator",
            &["ADDIN ZOTERO_ITEM CSL_CITATION {\"citationItems\":[{\"id\":5.0,\"locator\":5}]}"],
            "(X)",
        ),
        field(
            "empty",
            &["ADDIN ZOTERO_ITEM CSL_CITATION {\"citationItems\":[{\"id\":\"a\",\"locator\":\"\",\"label\":\"page\"}]}"],
            "(X)",
        ),
        field(
            "trailing",
            &["ADDIN ZOTERO_ITEM CSL_CITATION {\"citationItems\":[{\"id\":\"a\"}]} x"],
            "(X)",
        ),
        field(
            "nodata",
            &["ADDIN ZOTERO_ITEM CSL_CITATION {\"citationItems\":[{\"itemData\":{\"id\":\"b\"}}]}"],
            "(X)",
        ),
        field("array", &["ADDIN CSL_CITATION [{\"id\":\"a\"}]"], "(X)"),
        field(
            "none",
            &["ADDIN ZOTERO_ITEM CSL_CITATION {\"citationItems\":[]}"],
            "(X)",
        ),
    ]
    .concat();
    let bytes = docx(&body, &Parts::default());
    let mut options = ReaderOptions::default();
    options.extensions.enable(Extension::Citations);
    let doc = read(&bytes, &mut Context::pure(), &options);
    let found = paragraph_cites(&doc);
    let comma = |rest: &[Inline]| {
        let mut out = vec![Inline::Str(",".into()), Inline::Space];
        out.extend_from_slice(rest);
        out
    };
    let expected = vec![
        Err("lower (X)".into()),
        Err("number (X)".into()),
        Ok(vec![citation("a", "", "", CitationMode::AuthorInText)]),
        Ok(vec![Citation {
            suffix: comma(&[Inline::Str("5".into()), Inline::Space]),
            ..citation("5", "", "", CitationMode::NormalCitation)
        }]),
        Ok(vec![Citation {
            suffix: comma(&[Inline::Str("page".into()), Inline::Space]),
            ..citation("a", "", "", CitationMode::NormalCitation)
        }]),
        Err("trailing (X)".into()),
        Err("nodata (X)".into()),
        Ok(vec![citation("a", "", "", CitationMode::NormalCitation)]),
        Ok(Vec::new()),
    ];
    assert_eq!(found, expected);
    // Without the extension, compat mode keeps the field text.
    let doc = read(&bytes, &mut Context::pure(), &ReaderOptions::default());
    assert!(cites(&doc).is_empty());
}

fn link(text: &str, target: &str) -> Inline {
    Inline::link(
        Attr::default(),
        words(text),
        Target::new(target, Text::default()),
    )
}

fn cross_ref_doc() -> Pandoc {
    let caption = |text: &str| Caption {
        short: None,
        long: vec![Block::Plain(words(text))],
    };
    let table = {
        let row = weavon_ast::Row {
            attr: Attr::default(),
            cells: vec![weavon_ast::Cell {
                attr: Attr::default(),
                align: weavon_ast::Alignment::AlignDefault,
                row_span: 1,
                col_span: 1,
                content: vec![Block::Plain(words("cell"))],
            }],
        };
        weavon_ast::Table {
            attr: Attr::new("tbl:bar", vec![], vec![]),
            caption: caption("Table text"),
            col_specs: vec![weavon_ast::ColSpec {
                align: weavon_ast::Alignment::AlignDefault,
                width: weavon_ast::ColWidth::ColWidthDefault,
            }],
            head: weavon_ast::TableHead {
                attr: Attr::default(),
                rows: Vec::new(),
            },
            bodies: vec![weavon_ast::TableBody {
                attr: Attr::default(),
                row_head_columns: 0,
                head: Vec::new(),
                body: vec![row],
            }],
            foot: weavon_ast::TableFoot {
                attr: Attr::default(),
                rows: Vec::new(),
            },
        }
    };
    live(vec![
        Block::header(1, Attr::new("sec:intro", vec![], vec![]), words("Intro")),
        Block::Para(
            [
                words("See "),
                vec![link("Figure 1", "#fig:foo")],
                words(" and "),
                vec![link("Table 1", "#tbl:bar")],
                words(" in "),
                vec![link("Intro", "#sec:intro")],
                words(" and "),
                vec![link("the start", "#sec:intro")],
            ]
            .concat(),
        ),
        Block::figure(
            Attr::new("fig:foo", vec![], vec![]),
            caption("Figure text"),
            vec![Block::Plain(vec![Inline::image(
                Attr::default(),
                words("Drawing"),
                Target::new(GIF, Text::default()),
            )])],
        ),
        Block::Table(Box::new(table)),
    ])
}

#[test]
fn live_ref_and_seq_fields_round_trip() {
    let bytes = write_native(&cross_ref_doc());
    let xml = document_xml(&bytes);
    let bookmarks = attribute_values(&xml, "w:name");
    let fields = instructions(&xml);
    let refs: Vec<_> = fields.iter().filter(|f| f.starts_with("REF ")).collect();
    assert_eq!(refs.len(), 3, "{fields:?}");
    for field in &refs {
        let mut words = field.split_whitespace();
        assert_eq!(words.next(), Some("REF"));
        let target = words.next().unwrap();
        assert!(
            bookmarks.iter().any(|name| name == target),
            "{target}: {bookmarks:?}"
        );
        assert_eq!(words.next(), Some("\\h"));
    }
    for seq in [r"SEQ Figure \* ARABIC", r"SEQ Table \* ARABIC"] {
        assert!(xml.contains(&format!("w:instr=\"{seq} \"")), "{seq}: {xml}");
    }
    // A link to a heading with other text stays a hyperlink.
    assert_eq!(xml.matches("<w:hyperlink").count(), 1, "{xml}");
    // The field result is the visible label.
    assert!(xml.contains(">Figure 1</w:t>"), "{xml}");

    let back = read_native(&bytes, TrackChanges::AcceptChanges);
    let ref_spans: Vec<_> = spans(&back, "word-field")
        .into_iter()
        .filter(|(attr, _)| {
            attr.get("instruction")
                .is_some_and(|i| i.starts_with("REF "))
        })
        .collect();
    assert_eq!(ref_spans.len(), 3);
    let anchors: Vec<_> = spans(&back, "anchor")
        .into_iter()
        .map(|(attr, _)| attr.id.into_string())
        .collect();
    for (attr, content) in &ref_spans {
        let [Inline::Link(link)] = content.as_slice() else {
            panic!("{content:?}");
        };
        let target = link.2.url.strip_prefix('#').unwrap();
        assert!(attr.get("instruction").unwrap().contains(target));
        assert!(
            anchors.iter().any(|anchor| anchor == target),
            "{target}: {anchors:?}"
        );
    }
    assert_eq!(stringify(&ref_spans[0].1).as_str(), "Figure 1");
    // The caption keeps its text without the label and the separator.
    let captions: Vec<_> = back
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Figure(b) => Some(weavon_core::shared::stringify_blocks(&b.1.long)),
            Block::Table(table) => Some(weavon_core::shared::stringify_blocks(&table.caption.long)),
            _ => None,
        })
        .collect();
    assert_eq!(
        captions.iter().map(Text::as_str).collect::<Vec<_>>(),
        ["Figure text", "Table text"]
    );

    // The second round trip keeps each field with its bookmark.
    let again = write_native(&live(back.blocks));
    let xml = document_xml(&again);
    let bookmarks = attribute_values(&xml, "w:name");
    let fields = instructions(&xml);
    let refs: Vec<_> = fields.iter().filter(|f| f.starts_with("REF ")).collect();
    assert_eq!(refs.len(), 3, "{fields:?}");
    for field in refs {
        let target = field.split_whitespace().nth(1).unwrap();
        assert!(
            bookmarks.iter().any(|name| name == target),
            "{target}: {bookmarks:?}"
        );
    }
    assert_eq!(xml.matches(r"SEQ Figure \* ARABIC").count(), 1, "{xml}");
}

#[test]
fn internal_links_stay_hyperlinks_without_live_fields() {
    let mut doc = cross_ref_doc();
    doc.meta = Meta::default();
    let xml = document_xml(&write_native(&doc));
    assert!(!xml.contains("REF "), "{xml}");
    assert!(!xml.contains("SEQ "), "{xml}");
    assert_eq!(xml.matches("<w:hyperlink").count(), 4, "{xml}");
}

#[test]
fn compat_mode_reads_ref_and_seq_fields_as_pandoc_does() {
    let body = [
        field("ref", &[" REF _Ref1 \\h "], "Figure 1"),
        field("seq", &[" SEQ Figure \\* ARABIC "], "7"),
    ]
    .concat();
    let bytes = docx(&body, &Parts::default());
    let doc = read(&bytes, &mut Context::pure(), &ReaderOptions::default());
    assert!(spans(&doc, "word-field").is_empty());
    let links = collect(&doc, |inline| matches!(inline, Inline::Link(_)));
    assert_eq!(links.len(), 1);
    assert_eq!(
        doc.blocks[1],
        Block::Para(vec![
            Inline::Str("seq".into()),
            Inline::Space,
            Inline::Str("7".into())
        ])
    );
    let doc = read(&bytes, &mut native(), &ReaderOptions::default());
    let fields = spans(&doc, "word-field");
    assert_eq!(fields.len(), 2);
    assert_eq!(
        fields[1].0.get("instruction"),
        Some(r"SEQ Figure \* ARABIC")
    );
}

fn change(class: &str, author: Option<&str>, inlines: Vec<Inline>) -> Inline {
    let mut pairs = Vec::new();
    if let Some(author) = author {
        pairs.push(("author".into(), author.into()));
        pairs.push(("date".into(), "2026-11-30T12:00:00Z".into()));
    }
    Inline::span(Attr::new("", vec![class.into()], pairs), inlines)
}

fn critic_span(class: &str, inlines: Vec<Inline>) -> Inline {
    Inline::span(Attr::new("", vec![class.into()], Vec::new()), inlines)
}

/// The CriticMarkup of `critic_doc`, as the Markdown reader reads it.
const CRITIC_MARKDOWN: &str = "{++added **bold** & [link](https://example.com) `a<b`++} {--gone *it*--} {~~old~>new~~} {==hl & \"q\"==}{>>note <&> \"q\"<<} {>>alone<<} end.\n";

fn critic_doc() -> Pandoc {
    let inserted = [
        words("added "),
        vec![Inline::Strong(vec![Inline::Str("bold".into())])],
        words(" & "),
        vec![link("link", "https://example.com")],
        vec![Inline::Space],
        vec![Inline::code(Attr::default(), "a<b".into())],
    ]
    .concat();
    let quoted = vec![Inline::Quoted(
        weavon_ast::QuoteType::DoubleQuote,
        vec![Inline::Str("q".into())],
    )];
    Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Para(
            [
                vec![critic_span("insertion", inserted), Inline::Space],
                vec![
                    critic_span(
                        "deletion",
                        [
                            words("gone "),
                            vec![Inline::Emph(vec![Inline::Str("it".into())])],
                        ]
                        .concat(),
                    ),
                    Inline::Space,
                ],
                vec![
                    critic_span("deletion", words("old")),
                    critic_span("insertion", words("new")),
                    Inline::Space,
                ],
                vec![
                    critic_span("mark", [words("hl & "), quoted.clone()].concat()),
                    critic_span("comment", [words("note <&> "), quoted].concat()),
                    Inline::Space,
                    critic_span("comment", words("alone")),
                ],
                words(" end."),
            ]
            .concat(),
        )],
    }
}

#[test]
fn criticmarkup_writes_word_revisions_and_ranged_comments() {
    let bytes = write(&critic_doc(), &critic_options(), &mut native());
    let xml = document_xml(&bytes);
    // One insertion element for the runs before the link, one in the link
    // and one after it.
    assert_eq!(xml.matches("<w:ins ").count(), 4, "{xml}");
    assert_eq!(xml.matches("<w:del ").count(), 2, "{xml}");
    assert!(xml.contains("<w:delText xml:space=\"preserve\">old</w:delText></w:r></w:del><w:ins "));
    assert!(xml.contains("<w:delText xml:space=\"preserve\">it</w:delText>"));
    assert!(xml.contains("a&lt;b"));
    // The highlight is the range of the first comment.
    let start = xml.find("<w:commentRangeStart w:id=").unwrap();
    let highlight = xml.find("<w:highlight w:val=\"yellow\" />").unwrap();
    let end = xml.find("<w:commentRangeEnd w:id=").unwrap();
    assert!(start < highlight && highlight < end, "{xml}");
    assert_eq!(xml.matches("<w:commentReference ").count(), 2);
    let comments = part(&bytes, "word/comments.xml");
    assert_eq!(comments.matches("<w:comment ").count(), 2, "{comments}");
    assert!(comments.contains("note &lt;&amp;&gt;"), "{comments}");
    assert!(comments.contains("alone"), "{comments}");
}

#[test]
fn criticmarkup_survives_a_docx_round_trip() {
    let bytes = write(&critic_doc(), &critic_options(), &mut native());
    let all = read_native(&bytes, TrackChanges::AllChanges);
    let Block::Para(inlines) = &all.blocks[0] else {
        panic!("{:?}", all.blocks);
    };
    // The parts of the insertion join into one span, with the link inside.
    let Inline::Span(insertion) = &inlines[0] else {
        panic!("{inlines:?}");
    };
    assert!(insertion.0.has_class("insertion"));
    assert_eq!(insertion.0.get("author"), Some("unknown"));
    assert_eq!(stringify(&insertion.1).as_str(), "added bold & link a<b");
    assert!(
        insertion
            .1
            .iter()
            .any(|inline| matches!(inline, Inline::Link(_)))
    );
    assert!(
        insertion
            .1
            .iter()
            .any(|inline| matches!(inline, Inline::Strong(_)))
    );
    let deletions: Vec<_> = spans(&all, "deletion")
        .into_iter()
        .map(|(_, content)| stringify(&content).into_string())
        .collect();
    assert_eq!(deletions, ["gone it", "old"]);
    let starts = spans(&all, "comment-start");
    let ends = spans(&all, "comment-end");
    assert_eq!(starts.len(), 2);
    assert_eq!(ends.len(), 2);
    assert_eq!(
        stringify(&starts[0].1).as_str(),
        "note <&> \u{201c}q\u{201d}"
    );
    assert_eq!(stringify(&starts[1].1).as_str(), "alone");
    let marks: Vec<_> = spans(&all, "mark")
        .into_iter()
        .map(|(_, content)| stringify(&content).into_string())
        .collect();
    assert_eq!(marks, ["hl & \u{201c}q\u{201d}"]);

    // The same document again gives the same revisions and comments.
    let again = write(&all, &critic_options(), &mut native());
    let first = document_xml(&bytes);
    let second = document_xml(&again);
    for tag in [
        "<w:ins ",
        "<w:del ",
        "<w:commentRangeStart ",
        "<w:commentReference ",
    ] {
        assert_eq!(
            first.matches(tag).count(),
            second.matches(tag).count(),
            "{tag}: {second}"
        );
    }

    let text = |doc: &Pandoc| {
        weavon_core::shared::stringify_blocks(&doc.blocks)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let accepted = read_native(&bytes, TrackChanges::AcceptChanges);
    assert_eq!(
        text(&accepted),
        "added bold & link a<b new hl & \u{201c}q\u{201d} end."
    );
    assert!(spans(&accepted, "comment-start").is_empty());
    let rejected = read_native(&bytes, TrackChanges::RejectChanges);
    assert_eq!(text(&rejected), "gone it old hl & \u{201c}q\u{201d} end.");
}

#[test]
fn authors_and_dates_survive_a_docx_round_trip() {
    let comment = |class: &str, id: &str, text: &str| {
        let mut pairs = vec![("comment-id".into(), id.into())];
        if class == "comment-start" {
            pairs.push(("author".into(), "Grace".into()));
            pairs.push(("date".into(), "2026-12-01T08:30:00Z".into()));
        }
        Inline::span(Attr::new("", vec![class.into()], pairs), words(text))
    };
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![
            Block::Para(vec![
                change("insertion", Some("Ada"), words("new & <text>")),
                Inline::Space,
                change("deletion", Some("Ada"), words("old \"text\"")),
                change("insertion", Some("Ada"), words("next")),
                Inline::Space,
                comment("comment-start", "1", "first"),
                Inline::Str("a".into()),
                comment("comment-start", "2", "second"),
                Inline::Str("b".into()),
                comment("comment-end", "1", ""),
                Inline::Str("c".into()),
                comment("comment-end", "2", ""),
            ]),
            Block::div(
                Attr::new(
                    "",
                    vec!["insertion".into()],
                    vec![("author".into(), "Ada".into())],
                ),
                vec![Block::Para(words("one")), Block::Para(words("two"))],
            ),
        ],
    };
    let bytes = write_native(&doc);
    let xml = document_xml(&bytes);
    assert!(
        xml.contains("w:author=\"Ada\" w:date=\"2026-11-30T12:00:00Z\""),
        "{xml}"
    );
    assert!(xml.contains("new &amp; &lt;text&gt;"), "{xml}");
    // Each paragraph of the inserted div has an inserted mark.
    assert_eq!(xml.matches("<w:rPr><w:ins ").count(), 2, "{xml}");
    let comments = part(&bytes, "word/comments.xml");
    assert_eq!(
        comments
            .matches("w:author=\"Grace\" w:date=\"2026-12-01T08:30:00Z\"")
            .count(),
        2,
        "{comments}"
    );

    let back = read_native(&bytes, TrackChanges::AllChanges);
    for (attr, _) in spans(&back, "insertion")
        .into_iter()
        .chain(spans(&back, "deletion"))
    {
        assert_eq!(attr.get("author"), Some("Ada"));
    }
    let dated: Vec<_> = spans(&back, "insertion")
        .into_iter()
        .filter_map(|(attr, content)| {
            attr.get("date")
                .map(|date| (date.to_owned(), stringify(&content).into_string()))
        })
        .collect();
    assert!(dated.contains(&("2026-11-30T12:00:00Z".into(), "new & <text>".into())));
    // The overlapping comments keep their order of marks.
    let marks: Vec<String> = collect(&back, |inline| {
        matches!(inline, Inline::Span(b)
            if b.0.has_class("comment-start") || b.0.has_class("comment-end"))
    })
    .into_iter()
    .filter_map(|inline| match inline {
        Inline::Span(b) => Some(format!("{}:{}", b.0.classes[0], stringify(&b.1))),
        _ => None,
    })
    .collect();
    assert_eq!(
        marks,
        [
            "comment-start:first",
            "comment-start:second",
            "comment-end:",
            "comment-end:"
        ]
    );
    for (attr, _) in spans(&back, "comment-start") {
        assert_eq!(attr.get("author"), Some("Grace"));
        assert_eq!(attr.get("date"), Some("2026-12-01T08:30:00Z"));
    }
    // The multi-paragraph insertion reads back as two inserted paragraphs.
    let inserted: Vec<_> = spans(&back, "insertion")
        .into_iter()
        .map(|(_, content)| stringify(&content).into_string())
        .collect();
    assert!(inserted.contains(&"one".to_owned()), "{inserted:?}");
    assert!(inserted.contains(&"two".to_owned()), "{inserted:?}");
    assert_eq!(spans(&back, "paragraph-insertion").len(), 2);

    // A second write keeps the authors and the dates.
    let again = document_xml(&write_native(&back));
    assert_eq!(
        again
            .matches("w:author=\"Ada\" w:date=\"2026-11-30T12:00:00Z\"")
            .count(),
        xml.matches("w:author=\"Ada\" w:date=\"2026-11-30T12:00:00Z\"")
            .count(),
        "{again}"
    );
}

/// An insertion or deletion element with one run.
fn revision(tag: &str, id: u8, author: &str, date: &str, text: &str) -> String {
    let date = if date.is_empty() {
        String::new()
    } else {
        format!(" w:date=\"{date}\"")
    };
    let element = if tag == "del" { "delText" } else { "t" };
    format!(
        r#"<w:{tag} w:id="{id}" w:author="{author}"{date}><w:r><w:{element} xml:space="preserve">{text}</w:{element}></w:r></w:{tag}>"#
    )
}

#[test]
fn compat_reader_joins_change_parts_as_pandoc_does() {
    let ins = |id, author, text| revision("ins", id, author, "", text);
    let paragraphs = [
        [ins(1, "A", "one "), ins(2, "A", "two")].concat(),
        [
            revision("ins", 1, "A", "2020-01-01T00:00:00Z", "one "),
            ins(2, "A", "two"),
        ]
        .concat(),
        [ins(1, "A", "one "), ins(2, "B", "two")].concat(),
        [
            revision("del", 1, "A", "", "one "),
            revision("del", 2, "A", "", "two"),
        ]
        .concat(),
        format!(
            r#"<w:hyperlink w:anchor="x"><w:r><w:t xml:space="preserve">plain </w:t></w:r>{}</w:hyperlink>"#,
            ins(1, "A", "ins")
        ),
        format!(
            r#"<w:hyperlink w:anchor="x">{}</w:hyperlink>{}"#,
            ins(1, "A", "ins"),
            ins(2, "A", " after")
        ),
        format!(
            r#"{}<w:bookmarkStart w:id="9" w:name="bm"/><w:bookmarkEnd w:id="9"/>{}"#,
            ins(1, "A", "x"),
            ins(2, "A", "y")
        ),
    ];
    let body: String = paragraphs
        .iter()
        .map(|content| format!("<w:p>{content}</w:p>"))
        .collect();
    let bytes = docx(&body, &Parts::default());
    let mut options = ReaderOptions::default();
    options.track_changes = TrackChanges::AllChanges;
    let doc = read(&bytes, &mut Context::pure(), &options);
    let Some(Writer::Text(writer)) = weavon_markdown_writer::writer("markdown") else {
        panic!("Expected a text writer");
    };
    let mut writer_options = WriterOptions::default();
    writer_options.extensions = weavon_core::default_extensions("markdown");
    writer_options.wrap_text = weavon_core::WrapOption::WrapNone;
    let markdown = writer
        .write(&doc, &writer_options, &mut Context::pure())
        .unwrap();
    // The oracle output of <!-- facts:history-start -->Pandoc 3.13<!-- facts:history-end --> for the same document.
    assert_eq!(
        markdown.as_str(),
        concat!(
            "[one two]{.insertion author=\"A\"}\n\n",
            "[one ]{.insertion author=\"A\" date=\"2020-01-01T00:00:00Z\"}[two]{.insertion author=\"A\"}\n\n",
            "[one ]{.insertion author=\"A\"}[two]{.insertion author=\"B\"}\n\n",
            "[one two]{.deletion author=\"A\"}\n\n",
            "[plain [ins]{.insertion author=\"A\"}](#x)\n\n",
            "[[ins](#x) after]{.insertion author=\"A\"}\n\n",
            "[x]{.insertion author=\"A\"}[y]{.insertion author=\"A\"}\n",
        )
    );
}

fn markdown_reader() -> Reader {
    weavon_markdown::reader("markdown").unwrap()
}

fn read_markdown(text: &str) -> Pandoc {
    let Reader::Text(reader) = markdown_reader() else {
        panic!("Expected a text reader");
    };
    let mut options = ReaderOptions::default();
    options.extensions = weavon_core::default_extensions("markdown");
    options.extensions.enable(Extension::XCriticmarkup);
    reader
        .read(&Sources::from_text(text), &options, &mut native())
        .unwrap()
}

fn write_markdown(doc: &Pandoc) -> String {
    let Some(Writer::Text(writer)) = weavon_markdown_writer::writer("markdown") else {
        panic!("Expected a text writer");
    };
    let mut options = WriterOptions::default();
    options.extensions = weavon_core::default_extensions("markdown");
    options.extensions.enable(Extension::XCriticmarkup);
    options.wrap_text = weavon_core::WrapOption::WrapNone;
    writer
        .write(doc, &options, &mut native())
        .unwrap()
        .into_string()
}

#[test]
fn criticmarkup_markdown_round_trips_through_docx() {
    let doc = read_markdown(CRITIC_MARKDOWN);
    let bytes = write(&doc, &critic_options(), &mut native());
    let back = read_native(&bytes, TrackChanges::AllChanges);
    let markdown = write_markdown(&back);
    assert_eq!(
        markdown,
        "{++added **bold** & [link](https://example.com) `a<b`++} {--gone *it*--} {~~old~>new~~} {==hl & \"q\"==}{>>note \\<&\\> \"q\"<<} {>>alone<<} end.\n"
    );
    // The Markdown of the round trip gives the same DOCX revisions.
    let again = write(&read_markdown(&markdown), &critic_options(), &mut native());
    assert_eq!(
        document_xml(&again).matches("<w:ins ").count(),
        document_xml(&bytes).matches("<w:ins ").count()
    );
}

#[test]
fn citations_markdown_round_trips_through_docx() {
    let source = "---\ndocx-live-fields: true\n---\n\nSee [see @smith, pp. 42-45, and more] and @smith [-@jones; @lee, 12].\n";
    let doc = read_markdown(source);
    let bytes = write_native(&doc);
    let back = read_native(&bytes, TrackChanges::AcceptChanges);
    let markdown = write_markdown(&Pandoc {
        meta: Meta::default(),
        blocks: back.blocks,
    });
    assert_eq!(
        markdown,
        "See [see @smith, pp. 42-45, and more] and @smith [-@jones; @lee, 12].\n"
    );
}

#[test]
fn criticmarkup_comments_in_native_docx_do_not_leak_and_round_trip() {
    let source = "Body {==highlighted text==}{>>ranged private note<<} and {>>standalone private note<<} end.\n";
    let doc = read_markdown(source);
    let bytes = write_native(&doc);
    let xml = document_xml(&bytes);
    let comments = part(&bytes, "word/comments.xml");
    assert!(!xml.contains("ranged private note"), "{xml}");
    assert!(!xml.contains("standalone private note"), "{xml}");
    assert_eq!(xml.matches("<w:commentRangeStart ").count(), 2, "{xml}");
    assert_eq!(xml.matches("<w:commentRangeEnd ").count(), 2, "{xml}");
    assert_eq!(xml.matches("<w:commentReference ").count(), 2, "{xml}");
    assert!(comments.contains("ranged private note"), "{comments}");
    assert!(comments.contains("standalone private note"), "{comments}");

    let accepted = read_native(&bytes, TrackChanges::AcceptChanges);
    let accepted_text = weavon_core::shared::stringify_blocks(&accepted.blocks);
    assert!(
        accepted_text.contains("highlighted text"),
        "{accepted_text}"
    );
    assert!(
        !accepted_text.contains("ranged private note"),
        "{accepted_text}"
    );
    assert!(
        !accepted_text.contains("standalone private note"),
        "{accepted_text}"
    );

    let all = read_native(&bytes, TrackChanges::AllChanges);
    let md = write_markdown(&all);
    assert_eq!(
        md,
        "Body {==highlighted text==}{>>ranged private note<<} and {>>standalone private note<<} end.\n"
    );

    let again = write_native(&read_markdown(&md));
    let again_xml = document_xml(&again);
    let again_comments = part(&again, "word/comments.xml");
    assert!(!again_xml.contains("ranged private note"), "{again_xml}");
    assert!(
        !again_xml.contains("standalone private note"),
        "{again_xml}"
    );
    assert_eq!(
        again_xml.matches("<w:commentReference ").count(),
        2,
        "{again_xml}"
    );
    assert!(
        again_comments.contains("ranged private note"),
        "{again_comments}"
    );
    assert!(
        again_comments.contains("standalone private note"),
        "{again_comments}"
    );
}

#[test]
fn live_fields_with_number_sections_covers_all_four_crossref_types_and_narrative_zotero() {
    let mut doc = cross_ref_doc();
    doc.blocks.push(Block::Para(vec![Inline::span(
        Attr::new("eq:energy", vec![], vec![]),
        vec![Inline::Math(
            weavon_ast::MathType::DisplayMath,
            "E = mc^2\\qquad(1)".into(),
        )],
    )]));
    doc.blocks.push(Block::Para(vec![
        link("sec.\u{a0}1", "#sec:intro"),
        Inline::Space,
        link("eq.\u{a0}1", "#eq:energy"),
        Inline::Space,
        Inline::cite(
            vec![citation("knuth1984", "", "", CitationMode::AuthorInText)],
            words("Knuth (1984)"),
        ),
    ]));
    let Block::Para(ref mut para) = doc.blocks[1] else {
        panic!("expected para");
    };
    for inline in para.iter_mut() {
        if let Inline::Link(b) = inline
            && b.2.url == "#sec:intro"
            && stringify(&b.1) == "Intro"
        {
            b.1 = vec![Inline::Str("sec.\u{a0}1".into())];
        }
    }
    let Block::Para(ref mut last_para) = doc.blocks[5] else {
        panic!("expected para");
    };
    last_para.drain(0..2);

    let mut options = WriterOptions::default();
    options.number_sections = true;
    let bytes = write(&doc, &options, &mut native());
    let xml = document_xml(&bytes);
    let bookmarks = attribute_values(&xml, "w:name");
    let fields = instructions(&xml);
    let refs: Vec<_> = fields.iter().filter(|f| f.starts_with("REF ")).collect();
    assert_eq!(
        refs.len(),
        4,
        "expected 4 REF fields (fig/tbl/sec/eq): {refs:?}\n{xml}"
    );
    for field in &refs {
        let target = field.split_whitespace().nth(1).unwrap();
        assert!(
            bookmarks.iter().any(|name| name == target),
            "missing bookmark {target} in {bookmarks:?}"
        );
    }
    assert_eq!(xml.matches("<w:hyperlink").count(), 1, "{xml}");
    assert!(xml.contains(">sec.\u{a0}1</w:t>"), "{xml}");
    assert!(xml.contains(">eq.\u{a0}1</w:t>"), "{xml}");
    let sec_ref = refs[2];
    assert!(
        sec_ref.ends_with("\\r \\h"),
        "numbered section REF should use \\r switch: {sec_ref} (all: {refs:?})"
    );
    let eq_target = refs[3].split_whitespace().nth(1).unwrap();
    let eq_start = xml
        .find(&format!("w:name=\"{eq_target}\""))
        .unwrap_or_else(|| panic!("missing equation bookmark {eq_target} in {xml}"));
    let eq_after = &xml[eq_start..];
    let eq_end = eq_after
        .find("<w:bookmarkEnd")
        .expect("missing bookmarkEnd");
    let eq_bookmarked = &eq_after[..eq_end];
    assert!(
        eq_bookmarked.contains(">(1)</w:t>"),
        "equation bookmark should cover the equation number: {eq_bookmarked}"
    );
    assert!(
        !eq_bookmarked.contains("<m:oMathPara"),
        "equation bookmark should not wrap the display math body: {eq_bookmarked}"
    );

    let zotero = fields
        .iter()
        .find(|f| f.starts_with("ADDIN ZOTERO_ITEM CSL_CITATION "))
        .expect("missing Zotero field");
    assert!(
        zotero.contains("\"plainCitation\":\"Knuth (1984)\""),
        "{zotero}"
    );
    assert!(zotero.contains("\"author-only\":true"), "{zotero}");
}

#[test]
fn criticmarkup_comment_hyperlinks_emit_comments_rels() {
    let source = "Body {>>See [docs](https://example.com/guide) for details<<} end.\n";
    let doc = read_markdown(source);
    let bytes = write_native(&doc);
    let comments = part(&bytes, "word/comments.xml");
    let rel_id_start = comments
        .find("r:id=\"")
        .expect("expected hyperlink r:id in word/comments.xml")
        + "r:id=\"".len();
    let rel_id_end = comments[rel_id_start..].find('"').unwrap() + rel_id_start;
    let rel_id = &comments[rel_id_start..rel_id_end];
    let comment_rels = part(&bytes, "word/_rels/comments.xml.rels");
    assert!(
        comment_rels.contains(&format!("Id=\"{rel_id}\"")),
        "missing {rel_id} in comments.xml.rels: {comment_rels}"
    );
    assert!(
        comment_rels.contains("Target=\"https://example.com/guide\""),
        "{comment_rels}"
    );
    let all = read_native(&bytes, TrackChanges::AllChanges);
    let md = write_markdown(&all);
    assert!(md.contains("https://example.com/guide"), "{md}");
}

#[test]
fn compat_docx_output_has_no_native_fields_or_revisions() {
    let mut doc = cross_ref_doc();
    doc.blocks.extend(critic_doc().blocks);
    doc.blocks.push(Block::Para(vec![Inline::cite(
        vec![citation("smith", "", "", CitationMode::NormalCitation)],
        words("(Smith)"),
    )]));
    let compat = write(&doc, &WriterOptions::default(), &mut Context::pure());
    let xml = document_xml(&compat);
    // Compat mode writes the change spans as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does, and the
    // comment spans stay text.
    for marker in ["ZOTERO", "REF ", "SEQ ", "commentRangeStart"] {
        assert!(!xml.contains(marker), "{marker}: {xml}");
    }
    // The compat output does not depend on the native metadata switch.
    let mut plain = doc.clone();
    plain.meta = Meta::default();
    let without = write(&plain, &WriterOptions::default(), &mut Context::pure());
    assert_eq!(document_xml(&without), xml);
}

const CAPTION_STYLES: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Caption"><w:name w:val="caption"/></w:style>"#;

/// Returns the name of each bookmark and the XML between its start and
/// its end.
fn bookmark_ranges(xml: &str) -> Vec<(String, String)> {
    xml.split("<w:bookmarkStart ")
        .skip(1)
        .map(|piece| {
            let id = attribute_values(piece, "w:id").remove(0);
            let name = attribute_values(piece, "w:name").remove(0);
            let end = format!("<w:bookmarkEnd w:id=\"{id}\"");
            let inner = piece.split(end.as_str()).next().unwrap_or_default();
            (name, inner.to_owned())
        })
        .collect()
}

/// Checks that the bookmark of each `REF` field contains a `SEQ` field
/// and its label, so that Word shows the label when it updates the field.
fn assert_refs_show_labels(xml: &str, count: usize) {
    let ranges = bookmark_ranges(xml);
    let names: Vec<_> = ranges.iter().map(|(name, _)| name.as_str()).collect();
    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "{names:?}");
    let refs: Vec<_> = instructions(xml)
        .into_iter()
        .filter(|field| field.starts_with("REF "))
        .collect();
    assert_eq!(refs.len(), count, "{xml}");
    for field in refs {
        let target = field.split_whitespace().nth(1).unwrap().to_owned();
        let range = ranges
            .iter()
            .find(|(name, _)| *name == target)
            .map(|(_, range)| range.as_str())
            .unwrap_or_else(|| panic!("{target}: {names:?}"));
        assert!(range.contains("SEQ "), "{target}: {range}");
        assert!(range.contains("Table"), "{target}: {range}");
    }
}

#[test]
fn ref_fields_keep_the_word_caption_label_bookmark() {
    let table = r#"<w:tbl><w:tblGrid><w:gridCol w:w="1000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let caption = |content: String| {
        format!(r#"<w:p><w:pPr><w:pStyle w:val="Caption"/></w:pPr>{content}</w:p>"#)
    };
    let run = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let complex = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> SEQ Table \* ARABIC </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>2</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let body = [
        field("see", &[" REF _Ref1 \\h "], "Table 1"),
        field("and", &[" REF \"_Ref2\" \\h "], "Table 2"),
        table.to_owned(),
        caption(format!(
            r#"<w:bookmarkStart w:id="1" w:name="_Ref1"/>{}<w:fldSimple w:instr=" SEQ Table \* ARABIC "><w:r><w:t>1</w:t></w:r></w:fldSimple><w:bookmarkEnd w:id="1"/>{}"#,
            run("Table "),
            run(": First")
        )),
        table.to_owned(),
        caption(format!(
            r#"<w:bookmarkStart w:id="2" w:name="_Ref2"/>{}{complex}<w:bookmarkEnd w:id="2"/>{}"#,
            run("Table "),
            run(": Second")
        )),
    ]
    .concat();
    let parts = Parts {
        styles: CAPTION_STYLES,
        ..Parts::default()
    };
    let bytes = docx(&body, &parts);
    let doc = read_native(&bytes, TrackChanges::AcceptChanges);
    // With and without live fields, each `REF` field shows a label.
    for doc in [live(doc.blocks.clone()), doc.clone()] {
        let xml = document_xml(&write_native(&doc));
        assert_refs_show_labels(&xml, 2);
        assert_eq!(xml.matches("SEQ Table").count(), 2, "{xml}");
        // The second round trip keeps the label bookmarks.
        let back = read_native(&write_native(&doc), TrackChanges::AcceptChanges);
        let xml = document_xml(&write_native(&Pandoc {
            meta: doc.meta.clone(),
            blocks: back.blocks,
        }));
        assert_refs_show_labels(&xml, 2);
    }
}

#[test]
fn caption_bookmarks_do_not_take_the_name_of_another_element() {
    let caption = |text: &str| Caption {
        short: None,
        long: vec![Block::Plain(words(text))],
    };
    let doc = live(vec![
        Block::header(1, Attr::new("ref_sales", vec![], vec![]), words("Sales")),
        Block::Para(
            [
                vec![link("Figure 1", "#sales")],
                words(" and "),
                vec![link("Sales", "#ref_sales")],
            ]
            .concat(),
        ),
        Block::figure(
            Attr::new("sales", vec![], vec![]),
            caption("Sales chart"),
            vec![Block::Plain(vec![Inline::image(
                Attr::default(),
                words("Chart"),
                Target::new(GIF, Text::default()),
            )])],
        ),
    ]);
    let xml = document_xml(&write_native(&doc));
    let ranges = bookmark_ranges(&xml);
    let names: Vec<_> = ranges.iter().map(|(name, _)| name.clone()).collect();
    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "{names:?}");
    let refs: Vec<_> = instructions(&xml)
        .into_iter()
        .filter(|field| field.starts_with("REF "))
        .collect();
    assert_eq!(refs.len(), 2, "{xml}");
    let range = |target: &str| {
        ranges
            .iter()
            .find(|(name, _)| name == target)
            .map(|(_, range)| range.clone())
            .unwrap_or_else(|| panic!("{target}: {names:?}"))
    };
    let figure = refs[0].split_whitespace().nth(1).unwrap();
    assert!(range(figure).contains("SEQ Figure"), "{xml}");
    let heading = refs[1].split_whitespace().nth(1).unwrap();
    assert_ne!(figure, heading);
    assert!(!range(heading).contains("SEQ"), "{xml}");
    assert!(range(heading).contains("Sales"), "{xml}");
}

#[test]
fn native_numbering_does_not_add_a_second_seq_field() {
    let seq = Inline::span(
        Attr::new(
            "",
            vec!["word-field".into()],
            vec![("instruction".into(), r"SEQ Figure \* ARABIC".into())],
        ),
        vec![Inline::Str("1".into())],
    );
    let caption = Caption {
        short: None,
        long: vec![Block::Plain(
            [words("Figure "), vec![seq], words(": Text")].concat(),
        )],
    };
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::figure(
            Attr::new("fig", vec![], vec![]),
            caption,
            vec![Block::Plain(vec![Inline::image(
                Attr::default(),
                words("Chart"),
                Target::new(GIF, Text::default()),
            )])],
        )],
    };
    let mut options = WriterOptions::default();
    options.extensions.enable(Extension::NativeNumbering);
    for doc in [doc.clone(), live(doc.blocks.clone())] {
        let xml = document_xml(&write(&doc, &options, &mut native()));
        assert_eq!(xml.matches("SEQ Figure").count(), 1, "{xml}");
    }
}

/// Checks that each part of each field is in a `w:ins` or `w:del` element.
fn assert_fields_in_changes(xml: &str) {
    let mut depth = 0usize;
    let mut rest = xml;
    while let Some(at) = rest.find('<') {
        rest = &rest[at..];
        if rest.starts_with("<w:ins ") || rest.starts_with("<w:del ") {
            depth += 1;
        } else if rest.starts_with("</w:ins>") || rest.starts_with("</w:del>") {
            depth -= 1;
        } else if rest.starts_with("<w:fldChar") || rest.starts_with("<w:instrText") {
            assert!(depth > 0, "{xml}");
        }
        rest = &rest[1..];
    }
}

#[test]
fn tracked_changes_hold_the_whole_live_field() {
    let cite = |id: &str| {
        Inline::cite(
            vec![citation(id, "", "", CitationMode::NormalCitation)],
            words("(Smith 2020)"),
        )
    };
    let doc = live(vec![Block::Para(vec![
        change("insertion", Some("Ada"), vec![cite("smith")]),
        Inline::Space,
        change(
            "deletion",
            Some("Ada"),
            vec![Inline::Str("old".into()), Inline::Space, cite("jones")],
        ),
    ])]);
    let xml = document_xml(&write_native(&doc));
    assert_fields_in_changes(&xml);
    let deletion = xml.split("<w:del ").nth(1).unwrap();
    let deletion = deletion.split("</w:del>").next().unwrap();
    assert!(deletion.contains("<w:delInstrText"), "{deletion}");
    assert!(!deletion.contains("<w:instrText"), "{deletion}");
    assert_eq!(deletion.matches("w:fldCharType=").count(), 3, "{deletion}");
    let insertion = xml.split("<w:ins ").nth(1).unwrap();
    let insertion = insertion.split("</w:ins>").next().unwrap();
    assert_eq!(
        insertion.matches("w:fldCharType=").count(),
        3,
        "{insertion}"
    );
    // Accepting the changes keeps the inserted citation only.
    let accepted = read_native(&write_native(&doc), TrackChanges::AcceptChanges);
    let found = cites(&accepted);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0[0].id.as_str(), "smith");
    let rejected = read_native(&write_native(&doc), TrackChanges::RejectChanges);
    let found = cites(&rejected);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0[0].id.as_str(), "jones");
}

#[test]
fn zotero_uris_survive_a_round_trip() {
    let instruction = r#" ADDIN ZOTERO_ITEM CSL_CITATION {"citationID":"x","citationItems":[{"id":3,"uris":["http://zotero.org/users/9/items/ABCD"],"itemData":{"id":3,"type":"book","title":"T"}},{"id":"b","itemData":{"id":"b","type":"book","title":"U"}}]} "#;
    let bytes = docx(&field("cite", &[instruction], "(A; B)"), &Parts::default());
    let doc = read_native(&bytes, TrackChanges::AcceptChanges);
    let xml = document_xml(&write_native(&live(doc.blocks.clone())));
    // Without the references, each item has a local URI.
    let uris = |xml: &str| -> Vec<Vec<String>> {
        let field = instructions(xml).remove(0);
        crate::csl::parse(&field, 64, crate::csl::Rules::Native)
            .unwrap()
            .into_iter()
            .map(|item| item.uris)
            .collect()
    };
    assert_eq!(
        uris(&xml),
        [
            vec!["http://zotero.org/users/local/weavon/items/3".to_owned()],
            vec!["http://zotero.org/users/local/weavon/items/b".to_owned()],
        ]
    );
    let mut with_meta = live(doc.blocks);
    with_meta
        .meta
        .insert("references", doc.meta.get("references").unwrap().clone());
    let xml = document_xml(&write_native(&with_meta));
    assert_eq!(
        uris(&xml),
        [
            vec!["http://zotero.org/users/9/items/ABCD".to_owned()],
            vec!["http://zotero.org/users/local/weavon/items/b".to_owned()],
        ]
    );
    // The URIs are not CSL variables: `itemData` has no `uris`.
    let field = instructions(&xml).remove(0);
    let items = crate::csl::parse(&field, 64, crate::csl::Rules::Native).unwrap();
    assert!(!items[0].item_data.as_deref().unwrap().contains("uris"));
}

#[test]
fn quoted_ref_targets_match_their_bookmark() {
    let anchor = Inline::span(Attr::new("_Ref9", vec!["anchor".into()], vec![]), vec![]);
    let field = Inline::span(
        Attr::new(
            "",
            vec!["word-field".into()],
            vec![("instruction".into(), r#"PAGEREF "_Ref9" \h"#.into())],
        ),
        vec![Inline::Str("3".into())],
    );
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Para(vec![anchor, Inline::Str("x".into()), field])],
    };
    let xml = document_xml(&write_native(&doc));
    let bookmarks = attribute_values(&xml, "w:name");
    let fields = instructions(&xml);
    assert_eq!(fields.len(), 1, "{xml}");
    let target = fields[0].split_whitespace().nth(1).unwrap();
    assert!(!target.contains('"'), "{target}");
    assert!(
        bookmarks.iter().any(|name| name == target),
        "{target}: {bookmarks:?}"
    );
}

#[test]
fn a_too_large_field_instruction_keeps_its_result() {
    let large = "x".repeat(crate::csl::MAX_INSTRUCTION_BYTES);
    let body = field("ref", &[" REF _Ref1 \\h ", &large], "Figure 1");
    let doc = read_native(&docx(&body, &Parts::default()), TrackChanges::AcceptChanges);
    assert!(spans(&doc, "word-field").is_empty());
    assert_eq!(paragraph_cites(&doc), [Err("ref Figure 1".into())]);
}

#[test]
fn literal_criticmarkup_text_in_word_stays_text() {
    let body = [
        r#"<w:p><w:r><w:t>{++text++} and {==x==}</w:t></w:r></w:p>"#,
        r#"<w:p><w:ins w:id="1" w:author="Ada"><w:r><w:t>a++}b</w:t></w:r></w:ins></w:p>"#,
    ]
    .concat();
    let doc = read_native(&docx(&body, &Parts::default()), TrackChanges::AllChanges);
    let markdown = write_markdown(&doc);
    let back = read_markdown(&markdown);
    assert_eq!(back.blocks[0], doc.blocks[0], "{markdown}");
    // CriticMarkup has no author, so only the text of the change stays.
    let inserted: Vec<_> = spans(&back, "insertion")
        .into_iter()
        .map(|(_, content)| content)
        .collect();
    assert_eq!(inserted, [vec![Inline::Str("a++}b".into())]], "{markdown}");
}

#[test]
fn compound_page_locators_round_trip() {
    let source = "---\ndocx-live-fields: true\n---\n\nSee [@smith, pp. 42, 45] and [@lee, pp. 42\u{2013}45, 50, and more].\n";
    let bytes = write_native(&read_markdown(source));
    let fields = instructions(&document_xml(&bytes));
    let locators: Vec<_> = fields
        .iter()
        .map(|field| {
            let items = crate::csl::parse(field, 64, crate::csl::Rules::Native).unwrap();
            (items[0].locator.clone(), items[0].suffix.clone())
        })
        .collect();
    assert_eq!(
        locators,
        [
            (Some("42, 45".to_owned()), None),
            (
                Some("42\u{2013}45, 50".to_owned()),
                Some(", and more".to_owned())
            ),
        ]
    );
    let back = read_native(&bytes, TrackChanges::AcceptChanges);
    let markdown = write_markdown(&Pandoc {
        meta: Meta::default(),
        blocks: back.blocks,
    });
    assert_eq!(
        markdown,
        "See [@smith, pp. 42, 45] and [@lee, pp. 42--45, 50, and more].\n"
    );
}

#[test]
fn display_math_inside_list_item_omits_list_indent() {
    let doc = read_markdown("1. Item\n\n   $$x$$\n\n   Second.\n");
    let bytes = write_native(&doc);
    let xml = document_xml(&bytes);
    assert!(
        xml.contains(r#"<w:p><w:pPr><w:pStyle w:val="BodyText" /></w:pPr><m:oMathPara>"#),
        "display math in list item should not carry list indent: {xml}"
    );
    assert!(
        xml.contains(r#"<w:ind w:left="720" w:firstLine="0" /></w:pPr><w:r><w:t xml:space="preserve">Second.</w:t></w:r>"#),
        "following continuation paragraph should still carry list indent: {xml}"
    );
}
