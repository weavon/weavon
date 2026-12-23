use weavon_plugin_kit::testing::{EmptyBlock, zip_with_blocks};
use weavon_plugin_sdk::Failure;

use super::hwp::{self, COMPRESSED, Para, Tree, cell, para, table_properties};
use super::jtd::{self, RECORD};
use super::ofd::{self, Content, text};
use super::{Property, cfb, close_longest_chain, le16, property_set, share_stream};

const SUCCESS: i32 = 0;
const MALFORMED: i32 = Failure::Malformed.status();
const LIMIT: i32 = Failure::Limit.status();
const ENCRYPTED: i32 = Failure::Encrypted.status();

pub(crate) type Case = (&'static str, Vec<u8>, i32);

pub(crate) fn cases() -> Vec<Case> {
    [container_cases(), hwp_cases(), jtd_cases(), ofd_cases()].concat()
}

pub(crate) fn complete_files() -> [Vec<u8>; 3] {
    [hwp::document(), ofd::invoice(), jtd::document()]
}

fn container_cases() -> Vec<Case> {
    let mut cases: Vec<Case> = [hwp::document(), jtd::document()]
        .into_iter()
        .map(|mut file| {
            close_longest_chain(&mut file);
            ("a sector chain that is a cycle", file, MALFORMED)
        })
        .collect();
    let with_streams = |count: usize, name_len: usize| {
        let names: Vec<String> = (0..count)
            .map(|number| format!("{number:0name_len$}"))
            .collect();
        let mut streams = vec![("DocumentText", jtd::store(&[jtd::text_stream(&[], &[])]))];
        streams.extend(names.iter().map(|name| (name.as_str(), Vec::new())));
        cfb(&streams)
    };
    cases.extend([
        (
            "a compound file with some streams",
            with_streams(500, 8),
            SUCCESS,
        ),
        (
            "a compound file with 6,000 streams",
            with_streams(6_000, 6),
            LIMIT,
        ),
        (
            "a compound file with 8,200 streams",
            with_streams(8_200, 6),
            LIMIT,
        ),
        (
            "a compound file with 1,000 long names",
            with_streams(1_000, 31),
            LIMIT,
        ),
    ]);
    cases
}

fn hwp_cases() -> Vec<Case> {
    let info = || hwp::deflate(&hwp::info());
    let with_section = |section: Vec<u8>| hwp::file(COMPRESSED, info(), section, Vec::new());
    let plain_section = |section: Vec<u8>| hwp::file(0, hwp::info(), section, Vec::new());
    let with_flags = |flags: u32| {
        hwp::file(
            flags,
            info(),
            hwp::deflate(&hwp::section(&[para("text")])),
            Vec::new(),
        )
    };
    let nested = |depth: usize| {
        let inner = (0..depth).fold(para("deep"), |inner, _| para("").text_box(vec![inner]));
        hwp::hwp(&[inner])
    };
    let table = |rows: u16, columns: u16, cells: Vec<Vec<Tree>>| {
        let mut table = vec![table_properties(rows, columns, false)];
        table.extend(cells.concat());
        hwp::hwp(&[para("").table(table)])
    };
    let one_cell = |place: [u16; 4]| table(2, 2, vec![cell(place, vec![para("a")])]);
    let equation = |script: String| hwp::hwp(&[para("").equation(&script)]);
    let long_section = || hwp::deflate(&hwp::skipped_record(50 << 20));
    let sections = |lens: &[usize]| {
        let sections = lens
            .iter()
            .map(|&len| hwp::deflate(&hwp::skipped_record(len)));
        hwp::with_sections(COMPRESSED, &sections.collect::<Vec<_>>())
    };
    let section_cap = (1 << 20) - hwp::info().len() - 8;
    let shared = |flags: u32, section: Vec<u8>| {
        let mut sections = vec![vec![0]; 20];
        sections[0] = section;
        let mut file = hwp::with_sections(flags, &sections);
        share_stream(&mut file, "Section");
        file
    };
    let dense_section = || {
        let mut section = hwp::skipped_record(6 << 20);
        let mut numbers = Numbers::new(0x9E37_79B9_7F4A_7C15);
        section[8..32 << 10].fill_with(|| numbers.below(256) as u8);
        hwp::deflate(&section)
    };
    let long_sections = |count: usize| {
        let mut section = hwp::skipped_record(1 << 20);
        let mut numbers = Numbers::new(0xDEAD_BEEF_CAFE_BAB1);
        section[8..6 << 10].fill_with(|| numbers.below(256) as u8);
        hwp::with_sections(COMPRESSED, &vec![hwp::deflate(&section); count])
    };
    let empty_blocks = |block: EmptyBlock, count: usize| with_section(block.repeat(count));
    let small_records =
        |tag: u16, count: usize| hwp::deflate(&hwp::record(tag, 0, &[]).repeat(count));
    let empty_text = [
        hwp::record(hwp::PARA_HEADER, 0, &[]),
        hwp::record(hwp::PARA_TEXT, 1, &le16(&[0])),
    ];
    let distributed = |len: usize| {
        let key = hwp::record(hwp::DISTRIBUTE_DOC_DATA, 0, &[0; 256]);
        let section = [key, vec![0; len]].concat();
        cfb(&[
            ("FileHeader", hwp::file_header(hwp::DISTRIBUTION)),
            ("DocInfo", hwp::info()),
            ("ViewText/Section0", section),
        ])
    };
    let long_equations = |token: &str| {
        let script = token.repeat(30_000);
        hwp::hwp(&[&script; 4].map(|script| para("").equation(script)))
    };
    let compressed = hwp::deflate(&hwp::section(&[para(&"text ".repeat(500))]));
    let mut long_record = hwp::section(&[para("text")]);
    long_record.extend([0x42, 0, 0xF0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
    vec![
        (
            "a password",
            with_flags(COMPRESSED | hwp::PASSWORD),
            ENCRYPTED,
        ),
        (
            "rights management",
            with_flags(COMPRESSED | 1 << 4),
            ENCRYPTED,
        ),
        (
            "a distribution document with no key",
            with_flags(COMPRESSED | hwp::DISTRIBUTION),
            MALFORMED,
        ),
        (
            "a document with no section",
            cfb(&[
                ("FileHeader", hwp::file_header(0)),
                ("DocInfo", hwp::info()),
            ]),
            MALFORMED,
        ),
        (
            "compressed data that ends too early",
            with_section(compressed[..compressed.len() / 2].to_vec()),
            MALFORMED,
        ),
        (
            "a stream that is not compressed data",
            with_section(vec![0xFF; 64]),
            MALFORMED,
        ),
        (
            "a stream that is longer than the cap",
            with_section(hwp::deflate(&vec![0; (64 << 20) + 1])),
            LIMIT,
        ),
        (
            "sections that are together longer than the cap",
            hwp::file(
                COMPRESSED,
                info(),
                long_section(),
                vec![
                    ("BodyText/Section1", long_section()),
                    ("BodyText/Section2", long_section()),
                ],
            ),
            LIMIT,
        ),
        (
            "a section that is as long as its cap",
            sections(&[section_cap]),
            SUCCESS,
        ),
        (
            "a section that is a little longer than its cap",
            sections(&[section_cap + 1]),
            LIMIT,
        ),
        (
            "a section after a section that is longer than its cap",
            sections(&[section_cap + 1, 2 << 20]),
            LIMIT,
        ),
        (
            "many sections after a section that is longer than its cap",
            sections(&[&[section_cap + 1, 2 << 20][..], &[7 << 20; 20]].concat()),
            LIMIT,
        ),
        (
            "sections that share one stream",
            shared(COMPRESSED, dense_section()),
            LIMIT,
        ),
        ("16 long sections with no text", long_sections(16), LIMIT),
        ("32 long sections with no text", long_sections(32), LIMIT),
        (
            "some stored blocks with no data",
            empty_blocks(EmptyBlock::Stored, 100),
            SUCCESS,
        ),
        (
            "200,000 stored blocks with no data",
            empty_blocks(EmptyBlock::Stored, 200_000),
            LIMIT,
        ),
        (
            "fixed blocks with no data",
            empty_blocks(EmptyBlock::Fixed, 25_000),
            LIMIT,
        ),
        (
            "dynamic blocks with no data",
            empty_blocks(EmptyBlock::Dynamic, 1_000),
            LIMIT,
        ),
        (
            "sections with one dynamic block and no data",
            hwp::with_sections(COMPRESSED, &vec![EmptyBlock::Dynamic.repeat(1); 400]),
            LIMIT,
        ),
        (
            "records with no data",
            with_section(small_records(hwp::PARA_TEXT, 200_000)),
            LIMIT,
        ),
        (
            "numberings with no data",
            hwp::file(
                COMPRESSED,
                small_records(hwp::NUMBERING, 200_000),
                hwp::deflate(&hwp::section(&[])),
                Vec::new(),
            ),
            LIMIT,
        ),
        (
            "paragraphs with no letter",
            with_section(hwp::deflate(&empty_text.concat().repeat(60_000))),
            LIMIT,
        ),
        (
            "a paragraph with only control characters",
            with_section(hwp::deflate(&hwp::section(&[
                para("").units(&vec![0; 500_000])
            ]))),
            LIMIT,
        ),
        (
            "sections with no compression that share one stream",
            shared(0, hwp::skipped_record(100_000)),
            LIMIT,
        ),
        (
            "a record that is too long",
            plain_section(long_record),
            MALFORMED,
        ),
        (
            "half of a record header",
            plain_section(vec![0x42, 0]),
            MALFORMED,
        ),
        (
            "a paragraph with no text",
            plain_section(vec![0x42, 0, 0, 0]),
            SUCCESS,
        ),
        ("text boxes in each other to the cap", nested(16), SUCCESS),
        ("text boxes in each other above the cap", nested(17), LIMIT),
        (
            "a table with too many places",
            table(0xFFFF, 0xFFFF, Vec::new()),
            LIMIT,
        ),
        (
            "a table with 90,000 empty places",
            table(300, 300, Vec::new()),
            LIMIT,
        ),
        (
            "a table with 10,000 empty places",
            table(100, 100, Vec::new()),
            SUCCESS,
        ),
        (
            "a cell after the end of its table",
            one_cell([9, 9, 1, 1]),
            SUCCESS,
        ),
        (
            "a cell after the end of its row, below a header",
            hwp::table_with_a_cell_outside(),
            SUCCESS,
        ),
        (
            "a cell that is too wide",
            one_cell([1, 0, 0xFFFF, 0xFFFF]),
            SUCCESS,
        ),
        ("a cell with no width", one_cell([0, 0, 0, 0]), SUCCESS),
        (
            "two cells at one place",
            table(1, 1, vec![cell([0, 0, 1, 1], vec![para("a")]); 2]),
            SUCCESS,
        ),
        (
            "a control character at the end of the text",
            hwp::hwp(&[para("text").units(&[11])]),
            SUCCESS,
        ),
        (
            "a control with no record",
            hwp::hwp(&[Para::default().units(&[11, 0, 0, 0, 0, 0, 0, 11])]),
            SUCCESS,
        ),
        (
            "half of a surrogate pair",
            hwp::hwp(&[para("a").units(&[0xD83D, u16::from(b'b')])]),
            SUCCESS,
        ),
        (
            "shapes that do not exist",
            hwp::hwp(&[para("a").run("b", u32::MAX).shaped(u16::MAX).styled(255)]),
            SUCCESS,
        ),
        (
            "a distribution document with a section that is too long",
            distributed(200 << 10),
            LIMIT,
        ),
        (
            "a paragraph with only ideographic spaces",
            hwp::hwp(&[para("").units(&vec![0x3000; 300_000])]),
            LIMIT,
        ),
        ("equations with many letters", long_equations("a "), LIMIT),
        (
            "equations with only empty texts",
            long_equations("\"\""),
            LIMIT,
        ),
        (
            "an equation in too many braces",
            equation("{".repeat(5_000)),
            SUCCESS,
        ),
        (
            "an equation with signs in too many signs",
            equation("not ".repeat(4_000)),
            SUCCESS,
        ),
        (
            "an equation with a long column and many columns",
            equation(format!(
                "matrix {{col{{{}}}{}}}",
                "a#".repeat(2_000),
                "col{}".repeat(1_000)
            )),
            LIMIT,
        ),
        (
            "an equation with fractions in too many fractions",
            equation(format!("a{}", " over b".repeat(8_000))),
            LIMIT,
        ),
    ]
}

fn jtd_cases() -> Vec<Case> {
    let with_store = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut store = jtd::store(&[jtd::text_stream(&jtd::text("text\n"), &[])]);
        change(&mut store);
        jtd::file(store)
    };
    let with_streams = |streams: &[Vec<u8>]| jtd::file(jtd::store(streams));
    let pieces = |pieces: &[(usize, usize)]| {
        let body = jtd::text_stream(&jtd::text(&"x".repeat(1_000)), &[]);
        with_streams(&[jtd::piece_list(pieces), body])
    };
    let mixed_streams = |streams: usize, pieces: usize| {
        let mut all = vec![Vec::new(); streams];
        all[0] = jtd::piece_list(&vec![(0, 1); pieces]);
        let mut store = jtd::store(&all);
        let entries = store.len() - (streams - 2) * 20;
        let mut numbers = Numbers::new(0x9E37_79B9_7F4A_7C15);
        for entry in store[entries..].as_chunks_mut::<20>().0 {
            let number = 2 + numbers.below(1 << 30) as u32;
            entry[..4].copy_from_slice(&number.to_be_bytes());
        }
        jtd::file(store)
    };
    let wide = |text: &str| {
        let mut wide = jtd::top_line(20);
        for line in 0..20 {
            let posts: Vec<u16> = (0..60).map(|post| 1 + post * 11 + line % 2 * 5).collect();
            wide.extend(jtd::ruled_line(&posts, &[text; 59], true));
        }
        wide
    };
    vec![
        (
            "a store that ends too early",
            with_store(&|store| store.truncate(30)),
            MALFORMED,
        ),
        (
            "a store with too many streams",
            with_store(&|store| store[8..12].fill(0xFF)),
            LIMIT,
        ),
        (
            "a store with fewer streams than its count",
            with_store(&|store| store[11] = 2),
            MALFORMED,
        ),
        (
            "a store with no block size",
            with_store(&|store| store[12..16].fill(0)),
            MALFORMED,
        ),
        (
            "a block after the end of the store",
            with_store(&|store| {
                let last = store.len() - 4;
                store[last..].fill(0x7F);
            }),
            MALFORMED,
        ),
        (
            "a text that is longer than its stream",
            with_store(&|store| store[28..32].fill(0x7F)),
            MALFORMED,
        ),
        (
            "a store with another text",
            with_streams(&[vec![0; 64]]),
            MALFORMED,
        ),
        ("a piece that does not exist", pieces(&[(1, 9)]), MALFORMED),
        (
            "pieces that share their text",
            pieces(&[(1_000, 1); 4_000]),
            LIMIT,
        ),
        (
            "pieces with no text that share their styles",
            with_streams(&[
                jtd::piece_list(&[(0, 1); 2_000]),
                jtd::text_stream(&[], &jtd::change(jtd::BOLD).repeat(500)),
            ]),
            LIMIT,
        ),
        (
            "pieces with no text that share a long stream",
            with_streams(&[
                jtd::piece_list(&[(0, 1); 4_000]),
                jtd::text_stream(&[], &jtd::keep(0).repeat(400)),
            ]),
            LIMIT,
        ),
        (
            "pieces that name the last of many empty streams",
            with_streams(
                &[
                    vec![jtd::piece_list(&[(0, 19_999); 15_000])],
                    vec![Vec::new(); 19_999],
                ]
                .concat(),
            ),
            LIMIT,
        ),
        (
            "a stream that is longer than the blocks of its store",
            with_store(&|store| {
                store.truncate(20);
                store[12..16].copy_from_slice(&(1_u32 << 30).to_be_bytes());
                store[16..20].fill(0);
                store.extend([0, 0, 1 << 30, 1, 0, 0].map(u32::to_be_bytes).concat());
            }),
            MALFORMED,
        ),
        (
            "pieces that share an empty stream with many blocks",
            {
                let long = vec![0; 1 << 18];
                let mut store = jtd::store(&[jtd::piece_list(&[(0, 1); 4_000]), long]);
                let entry = store.len() - (20 + (1 << 18) / 64 * 4);
                store[entry + 8..entry + 12].fill(0);
                jtd::file(store)
            },
            SUCCESS,
        ),
        (
            "pieces that share a stream with blocks that are too short",
            jtd::file(jtd::store_of_blocks(
                1,
                &[jtd::piece_list(&[(0, 1); 20]), vec![0; 100_000]],
            )),
            MALFORMED,
        ),
        (
            "pieces above the cap that share one empty stream",
            with_streams(&[jtd::piece_list(&[(0, 1); 4_097]), Vec::new()]),
            LIMIT,
        ),
        (
            "empty streams in a mixed order and pieces to the cap",
            mixed_streams(4_096, 4_096),
            SUCCESS,
        ),
        (
            "empty streams in a mixed order above the cap",
            mixed_streams(4_097, 1),
            LIMIT,
        ),
        (
            "a text with too many styles",
            with_streams(&[jtd::text_stream(
                &[],
                &jtd::change(jtd::BOLD).repeat(66_000),
            )]),
            LIMIT,
        ),
        (
            "4,096 pieces that share 200 events with no style",
            with_streams(&[
                jtd::piece_list(&[(0, 1); 4_096]),
                jtd::text_stream(&[], &jtd::keep(0).repeat(200)),
                vec![0; 1 << 20],
            ]),
            LIMIT,
        ),
        (
            "a text with too many events with no style",
            with_streams(&[jtd::text_stream(&[], &jtd::keep(0).repeat(400_000))]),
            LIMIT,
        ),
        (
            "a style with too many properties",
            with_streams(&[jtd::text_stream(
                &[],
                &[&[0xFE][..], &[1, 0].repeat(700_000), &[0xFF, 0]].concat(),
            )]),
            LIMIT,
        ),
        (
            "a text with only control characters",
            jtd::jtd(&vec![0; 300_000]),
            LIMIT,
        ),
        (
            "a text with only paragraph ends",
            jtd::jtd(&vec![jtd::PARAGRAPH_END; 100_000]),
            LIMIT,
        ),
        (
            "a record that ends too early",
            jtd::jtd(&[RECORD, 0x10, 20, 0, 0]),
            MALFORMED,
        ),
        (
            "a record with another length at its end",
            jtd::jtd(&[RECORD, 0x10, 7, 8, 0, 0x10, 0x1F]),
            MALFORMED,
        ),
        (
            "a record with no length",
            jtd::jtd(&[RECORD, 0x10, 0, 0, 0, 0, 0, 0, 0]),
            MALFORMED,
        ),
        (
            "rules that are longer than their record",
            jtd::jtd(
                &[
                    jtd::record(0x10, &[0, 0x8F, 0xFFFF, 1, 2]),
                    jtd::text("text\n"),
                ]
                .concat(),
            ),
            SUCCESS,
        ),
        (
            "rules with the longest distances",
            jtd::jtd(&jtd::line_header(&[0xFFFF; 200])),
            SUCCESS,
        ),
        (
            "a ruled area with too many rules",
            jtd::jtd(&wide("a")),
            SUCCESS,
        ),
        (
            "too many ruled areas with no text",
            jtd::jtd(&[wide(""), jtd::text("a\n")].concat().repeat(10)),
            LIMIT,
        ),
        (
            "many rules with the longest distances",
            jtd::jtd(&jtd::line_header(&[0xFFFF; 200]).repeat(1_000)),
            SUCCESS,
        ),
        (
            "a summary with only commas",
            {
                let commas = property_set(&[(5, Property::Bytes(&[b','; 500_000]))]);
                let text = jtd::store(&[jtd::text_stream(&[], &[])]);
                cfb(&[("DocumentText", text), ("\u{5}SummaryInformation", commas)])
            },
            LIMIT,
        ),
    ]
}

fn ofd_cases() -> Vec<Case> {
    let without = |path: &str| {
        let mut files = ofd::invoice_files();
        files.retain(|(name, _)| *name != path);
        ofd::zip(&files)
    };
    let with = |path: &'static str, xml: &str| {
        let mut files = ofd::invoice_files();
        files.retain(|(name, _)| *name != path);
        files.push((path, xml.into()));
        ofd::zip(&files)
    };
    let one_page = |xml: &str| ofd::ofd(&[Content::default().raw(xml)]);
    let code = |attributes: &str| {
        one_page(&format!(
            r#"<ofd:TextObject ID="1" Boundary="1 1 9 9" Size="3"><ofd:TextCode X="0" Y="3" {attributes}>text</ofd:TextCode></ofd:TextObject>"#
        ))
    };
    let path = |data: &str| {
        one_page(&format!(
            r#"<ofd:PathObject ID="1" Boundary="0 0 9 9"><ofd:AbbreviatedData>{data}</ofd:AbbreviatedData></ofd:PathObject>"#
        ))
    };
    let long_text = |boundary: &str, distances: &str, text: &str| {
        one_page(&format!(
            r#"<ofd:TextObject ID="1" Boundary="{boundary}" Size="3"><ofd:TextCode X="0" Y="3" DeltaX="{distances}">{text}</ofd:TextCode></ofd:TextObject>"#
        ))
    };
    let blocks = |depth: usize| {
        one_page(&format!(
            "{}{}",
            "<ofd:PageBlock>".repeat(depth),
            "</ofd:PageBlock>".repeat(depth)
        ))
    };
    let tagged = |texts: usize, text_len: usize, references: usize| {
        let text = format!(
            r#"<ofd:TextCode X="0" Y="3">{}</ofd:TextCode>"#,
            "a".repeat(text_len)
        );
        let page = format!(
            r#"<ofd:TextObject ID="51" Boundary="1 1 9 9" Size="3">{}</ofd:TextObject>"#,
            text.repeat(texts)
        );
        let reference = r#"<ofd:ObjectRef PageRef="100">51</ofd:ObjectRef>"#;
        let tag = format!("<Invoice>{}</Invoice>", reference.repeat(references));
        let mut files = ofd::invoice_files();
        for (path, xml) in &mut files {
            match *path {
                "Doc_0/Pages/Page_0/Content.xml" => *xml = Content::default().raw(&page).page(""),
                "Doc_0/Tags/Invoice.xml" => tag.clone_into(xml),
                _ => {}
            }
        }
        ofd::zip(&files)
    };
    let with_entries = |entries: usize, pages: usize| {
        let names: Vec<String> = (0..entries).map(|number| number.to_string()).collect();
        let mut files = vec![
            (ofd::ROOT, ofd::root(ofd::DOC_ID)),
            ("Doc_0/Document.xml", ofd::document_xml("", pages, "")),
        ];
        files.extend(names.iter().map(|name| (name.as_str(), String::new())));
        ofd::zip(&files)
    };
    let with_files = |folder: &str, pages: usize, files: usize, block: EmptyBlock| {
        let page = |at| format!(r#"<Page ID="{at}" BaseLoc="{at}"/>"#);
        let list: String = (0..pages).map(page).collect();
        let root = format!("<OFD><DocBody><DocRoot>{folder}D</DocRoot></DocBody></OFD>");
        let document = format!("<Document><Pages>{list}</Pages></Document>");
        let mut parts = vec![
            (ofd::ROOT.into(), root.into()),
            (format!("{folder}D").into(), document.into()),
        ];
        parts.extend((0..files).map(|at| (format!("{folder}{at}").into(), Vec::new())));
        zip_with_blocks(&parts, block)
    };
    let long_folder = "a/".repeat(15_000);
    let long_names = |byte: u8| {
        let root = (ofd::ROOT.into(), ofd::root(ofd::DOC_ID).into());
        let names = (0..60).map(|at| [vec![byte; 60_000], vec![b'0' + at]].concat());
        let files: Vec<_> = [root]
            .into_iter()
            .chain(names.map(|name| (name, Vec::new())))
            .collect();
        zip_with_blocks(&files, EmptyBlock::Stored)
    };
    let short_names = |count: usize| {
        let root = (ofd::ROOT.into(), ofd::root(ofd::DOC_ID).into());
        let names = (0..count).map(|at| [&[0xE1; 4][..], format!("{at:06}").as_bytes()].concat());
        let files = [root]
            .into_iter()
            .chain(names.map(|name| (name, Vec::new())));
        zip_with_blocks(&files.collect::<Vec<_>>(), EmptyBlock::Stored)
    };
    let largest_size = || {
        // The ZIP64 field with a size.
        const EXTRA: [u8; 4] = [1, 0, 8, 0];
        const END_LEN: usize = 22;
        let root = (ofd::ROOT.into(), ofd::root(ofd::DOC_ID).into());
        let mut zip = zip_with_blocks(&[root], EmptyBlock::Stored);
        let end = zip.len() - END_LEN;
        let header = end - ofd::ROOT.len() - 46;
        zip[header + 24..header + 28].fill(0xFF);
        zip[header + 30] = 12;
        zip[end + 12] += 12;
        zip.splice(end..end, [&EXTRA[..], &[0xFF; 8]].concat());
        zip
    };
    let grid = |lines: usize, posts: usize| {
        let (width, height) = (5.0 + posts as f32, 5.0 + lines as f32);
        let lines = (0..lines).map(|line| 5.0 + line as f32);
        let posts = (0..posts).map(|post| 5.0 + post as f32);
        let lines = lines.map(|at| [5.0, at, width, at]);
        let all = lines.chain(posts.map(|at| [at, 5.0, at, height]));
        let content = Content::default().lines(&all.collect::<Vec<_>>());
        content.text(&[text(20.0, 20.0, 3.0, "text")])
    };
    vec![
        (
            "a missing document",
            without("Doc_0/Document.xml"),
            MALFORMED,
        ),
        (
            "a missing page",
            without("Doc_0/Pages/Page_0/Content.xml"),
            SUCCESS,
        ),
        (
            "a missing template",
            without("Doc_0/Tpls/Tpl_0/Content.xml"),
            SUCCESS,
        ),
        (
            "a root that is not XML",
            with(ofd::ROOT, "<ofd:OFD"),
            MALFORMED,
        ),
        (
            "a root with another name",
            with(ofd::ROOT, "<x/>"),
            MALFORMED,
        ),
        (
            "a root with no document",
            with(ofd::ROOT, "<OFD/>"),
            MALFORMED,
        ),
        (
            "a root that names itself as the document",
            with(
                ofd::ROOT,
                "<OFD><DocBody><DocRoot>OFD.xml</DocRoot></DocBody></OFD>",
            ),
            SUCCESS,
        ),
        (
            "a page that is not XML",
            with("Doc_0/Pages/Page_0/Content.xml", "<ofd:Page>"),
            SUCCESS,
        ),
        (
            "distances with too many repeats",
            code(r#"DeltaX="g 99999999999 3""#),
            SUCCESS,
        ),
        (
            "distances that are not numbers",
            code(r#"DeltaX="g x 3 NaN inf""#),
            SUCCESS,
        ),
        (
            "a text far from the page",
            code(r#"DeltaX="1e38 1e38 1e38""#),
            SUCCESS,
        ),
        (
            "a matrix with no size",
            one_page(
                r#"<ofd:TextObject ID="1" Boundary="1 1 9 9" CTM="0 0 0 0 0 0" Size="3"><ofd:TextCode X="0" Y="3">text</ofd:TextCode></ofd:TextObject>"#,
            ),
            SUCCESS,
        ),
        (
            "a path that ends too early",
            one_page(
                r#"<ofd:PathObject ID="1" Boundary="0 0 9 9"><ofd:AbbreviatedData>M 1 1 L 9</ofd:AbbreviatedData></ofd:PathObject>"#,
            ),
            SUCCESS,
        ),
        (
            "a page with no object",
            ofd::ofd(&[Content::default()]),
            SUCCESS,
        ),
        (
            "a grid with too many places",
            ofd::ofd(&[grid(200, 200)]),
            SUCCESS,
        ),
        (
            "too many grids with too many places",
            ofd::ofd(&[(); 10].map(|()| grid(200, 200))),
            LIMIT,
        ),
        (
            "a grid with one text and many places",
            ofd::ofd(&[grid(480, 30)]),
            LIMIT,
        ),
        ("elements in too many elements", blocks(60), LIMIT),
        (
            "a tag that repeats a long text",
            tagged(1, 4_000, 2_000),
            LIMIT,
        ),
        ("a tag with too many texts", tagged(500, 1, 500), LIMIT),
        (
            "a page with too much white space",
            one_page(&" ".repeat(900_000)),
            LIMIT,
        ),
        (
            "a page with too many elements",
            one_page(&"<a/>".repeat(100_000)),
            LIMIT,
        ),
        (
            "a path with too many points",
            path(&"M 1.1 2.2 L 3.3 4.4 ".repeat(15_000)),
            LIMIT,
        ),
        (
            "too many paths with no point",
            one_page(&r#"<ofd:PathObject Boundary="0 0 9 9"/>"#.repeat(20_000)),
            LIMIT,
        ),
        (
            "a rectangle with too many numbers",
            long_text(&"1.5 ".repeat(40_000), "", "a"),
            SUCCESS,
        ),
        (
            "distances that no letter uses",
            long_text("0 0 9 9", &"g 0 1 ".repeat(40_000), "a"),
            LIMIT,
        ),
        (
            "a text with only spaces and their distances",
            long_text("0 0 9 9", &"1 ".repeat(60_000), &" ".repeat(60_000)),
            LIMIT,
        ),
        (
            "a text with only references to a space",
            long_text("0 0 9 9", "", &"&#x20;".repeat(60_000)),
            LIMIT,
        ),
        (
            "references that no element shows",
            one_page(&"&#x20;".repeat(60_000)),
            LIMIT,
        ),
        (
            "comments with no text",
            one_page(&"<!---->".repeat(60_000)),
            LIMIT,
        ),
        (
            "an archive with short names of code page 437",
            short_names(4_000),
            LIMIT,
        ),
        ("an archive with 8,000 files", with_entries(8_000, 1), LIMIT),
        (
            "missing pages in an archive with many files",
            with_entries(2_000, 2_000),
            LIMIT,
        ),
        (
            "300 empty pages in 300 files",
            with_files("Doc_0/Pages/", 300, 300, EmptyBlock::Stored),
            SUCCESS,
        ),
        (
            "400 pages with a dynamic block with no data",
            with_files("Doc_0/Pages/", 400, 400, EmptyBlock::Dynamic),
            LIMIT,
        ),
        (
            "200 pages in a folder with a long path",
            with_files(&long_folder, 200, 0, EmptyBlock::Stored),
            LIMIT,
        ),
        ("a file with the largest size", largest_size(), LIMIT),
        ("an archive with long names", long_names(b'a'), LIMIT),
        (
            "an archive with long names of code page 437",
            long_names(0xE1),
            LIMIT,
        ),
    ]
}

pub(crate) struct Numbers(u64);

impl Numbers {
    pub(crate) fn new(seed: u64) -> Self {
        Numbers(seed | 1)
    }

    pub(crate) fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % end as u64) as usize
    }
}

fn change(bytes: &mut [u8], numbers: &mut Numbers) {
    const VALUES: [u32; 8] = [0, 1, 2, 0x7F, 0xFF, 0x7FFF_FFFF, 0x8000_0000, u32::MAX];
    for _ in 0..=numbers.below(4) {
        let at = numbers.below(bytes.len());
        let value = match VALUES.get(numbers.below(12)) {
            Some(value) => *value,
            None => numbers.below(1 << 16) as u32,
        };
        let width = [1, 2, 4][numbers.below(3)].min(bytes.len() - at);
        bytes[at..at + width].copy_from_slice(&value.to_le_bytes()[..width]);
    }
}

type Rebuild = Box<dyn Fn(Vec<u8>) -> Vec<u8>>;

pub(crate) fn parts() -> Vec<(String, Vec<u8>, Rebuild)> {
    let section = || hwp::section(&hwp::document_text());
    let mut parts: Vec<(String, Vec<u8>, Rebuild)> = vec![
        (
            "DocInfo".into(),
            hwp::info(),
            Box::new(move |info| hwp::file(0, info, section(), Vec::new())),
        ),
        (
            "Section0".into(),
            section(),
            Box::new(|section| hwp::file(0, hwp::info(), section, vec![hwp::summary()])),
        ),
        (
            "HwpSummaryInformation".into(),
            hwp::summary().1,
            Box::new(|summary| {
                let summary = vec![(hwp::summary().0, summary)];
                hwp::file(0, hwp::info(), hwp::section(&[para("a")]), summary)
            }),
        ),
        (
            "DocumentText".into(),
            jtd::document_store(),
            Box::new(jtd::file),
        ),
    ];
    for (path, xml) in ofd::invoice_files() {
        parts.push((
            path.into(),
            xml.into_bytes(),
            Box::new(move |xml| {
                let mut files = ofd::invoice_files();
                for file in &mut files {
                    if file.0 == path {
                        file.1 = String::from_utf8_lossy(&xml).into_owned();
                    }
                }
                ofd::zip(&files)
            }),
        ));
    }
    parts
}

pub(crate) fn changed_files(count: usize) -> impl Iterator<Item = (String, Vec<u8>)> {
    let parts = parts().into_iter().flat_map(move |(name, part, file)| {
        let mut numbers = Numbers::new(0x9E37_79B9_7F4A_7C15);
        (0..count).map(move |number| {
            let mut part = part.clone();
            change(&mut part, &mut numbers);
            (format!("{name} {number}"), file(part))
        })
    });
    let files = complete_files().into_iter().enumerate();
    let files = files.flat_map(move |(format, file)| {
        let mut numbers = Numbers::new(0xD1B5_4A32_D192_ED03);
        (0..count).map(move |number| {
            let mut file = file.clone();
            change(&mut file, &mut numbers);
            (format!("file {format} {number}"), file)
        })
    });
    parts.chain(files)
}
