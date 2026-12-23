use weavon_plugin_sdk::Failure;

use super::doc::{self, Doc, para, sprm};
use super::ppt::{self, Presentation, Slide, Text};
use super::xls::{self, WORKSHEET, record};
use super::{MIN_STREAM, cfb, close_longest_chain, le16, le32};

const SUCCESS: i32 = 0;
const MALFORMED: i32 = Failure::Malformed.status();
const LIMIT: i32 = Failure::Limit.status();

pub(crate) type Case = (&'static str, Vec<u8>, i32);

pub(crate) fn cases() -> Vec<Case> {
    [container_cases(), xls_cases(), ppt_cases(), doc_cases()].concat()
}

pub(crate) fn complete_files() -> [Vec<u8>; 3] {
    [
        xls::workbook(),
        ppt::presentation().ppt(),
        doc::document().doc(),
    ]
}

fn container_cases() -> Vec<Case> {
    let mut cases: Vec<Case> = complete_files()
        .into_iter()
        .map(|mut file| {
            close_longest_chain(&mut file);
            ("a sector chain that is a cycle", file, MALFORMED)
        })
        .collect();
    let mut file = xls::workbook();
    let right = 1024 + 128 + 72;
    file[right..right + 4].copy_from_slice(&1_u32.to_le_bytes());
    cases.push(("a directory entry that is its own sibling", file, MALFORMED));
    cases
}

fn one_sheet(globals: &[Vec<u8>], records: Vec<Vec<u8>>) -> Vec<u8> {
    xls::xls(xls::stream(globals, &[("S", WORKSHEET, records)]))
}

fn xls_cases() -> Vec<Case> {
    let string = |count: u16, flags: u8, bytes: &[u8]| {
        [
            xls::sst_head(1),
            le16(&[count]),
            vec![flags],
            bytes.to_vec(),
        ]
        .concat()
    };
    let with_strings = |records: &[Vec<u8>]| {
        let globals = [&[xls::xf(0)][..], records].concat();
        one_sheet(&globals, vec![xls::shared(0, 0, 0)])
    };
    let sst = |body: &[u8]| record(xls::SST, body);
    let more = |body: &[u8]| record(xls::CONTINUE, body);
    let mut long_count = xls::sst(&["a"]);
    long_count.splice(4..12, [0xFF; 8]);

    let diagonal = |rows: u16| {
        let cells = (0..rows).map(|row| xls::number(row * 8, row % 256, 0, 1.0));
        one_sheet(&[xls::xf(0)], cells.collect())
    };
    let mut without_end = xls::stream(&[], &[("S", WORKSHEET, vec![xls::label(0, 0, "a")])]);
    without_end.truncate(without_end.len() - 4);
    let mut far_sheet = xls::stream(&[], &[("S", WORKSHEET, Vec::new())]);
    let entry = far_sheet.len() - (20 + 4) - 4 - (4 + 6 + 3);
    far_sheet[entry + 4..entry + 8].fill(0xFF);
    vec![
        (
            "a string that continues in no record",
            with_strings(&[sst(&string(5, 0, b"abc"))]),
            MALFORMED,
        ),
        (
            "a continued string that ends too early",
            with_strings(&[sst(&string(5, 0, b"abc")), more(&[0, b'd'])]),
            MALFORMED,
        ),
        (
            "a character that is in two records",
            with_strings(&[sst(&string(2, 1, &[b'a', 0, b'b'])), more(&[1, 0])]),
            MALFORMED,
        ),
        (
            "a continued string with no flags",
            with_strings(&[sst(&string(5, 0, b"abc")), more(&[]), more(&[])]),
            MALFORMED,
        ),
        (
            "a long chain of records with one character each",
            with_strings(&[
                sst(&string(10_000, 0, b"")),
                more(&[0, b'a']).repeat(10_000),
            ]),
            SUCCESS,
        ),
        (
            "a string of 65535 characters with no text",
            with_strings(&[sst(&string(0xFFFF, 1, &[]))]),
            MALFORMED,
        ),
        (
            "a count of strings that is too large",
            with_strings(&[long_count]),
            SUCCESS,
        ),
        (
            "a phonetic text that is too long",
            with_strings(&[sst(&[string(1, 4, &[0xFF; 4]), vec![b'a']].concat())]),
            MALFORMED,
        ),
        (
            "a shared string that does not exist",
            one_sheet(&[xls::sst(&["a"])], vec![xls::shared(0, 0, 9)]),
            MALFORMED,
        ),
        ("a grid with too many places", diagonal(4_097), LIMIT),
        (
            "too many merged ranges",
            one_sheet(
                &[],
                vec![xls::merges(&[[0, 0xFFFF, 0, 0xFF]; 1_000]).repeat(70)],
            ),
            LIMIT,
        ),
        ("a sheet with no end", xls::xls(without_end), MALFORMED),
        ("a sheet after the end", xls::xls(far_sheet), MALFORMED),
    ]
}

fn ppt_cases() -> Vec<Case> {
    let with_shapes = |shapes: Vec<Vec<u8>>| Presentation {
        slides: vec![Slide {
            shapes,
            ..Slide::default()
        }],
        ..Presentation::default()
    };
    let nested = |depth: usize| {
        let text = ppt::shape(&Text::new(ppt::OTHER, "deep"));
        with_shapes(vec![(1..depth).fold(text, |shape, _| ppt::group(&[shape]))]).ppt()
    };
    let one = |text: Text| with_shapes(vec![ppt::shape(&text)]).ppt();

    let presentation = ppt::presentation();
    let edited = |change: &dyn Fn(&mut Vec<u8>, u32) -> u32| {
        let (mut stream, edit) = presentation.stream();
        let edit = change(&mut stream, edit);
        ppt::ppt(stream, &ppt::current_user(edit, 0xE391_C05F))
    };
    let set = |stream: &mut Vec<u8>, at: usize, value: u32| {
        stream.splice(at..at + 4, value.to_le_bytes());
    };
    let own_previous = edited(&|stream, edit| {
        set(stream, edit as usize + 8 + 8, edit);
        edit
    });
    let far_edit = edited(&|_, _| u32::MAX);
    let far_directory = edited(&|stream, edit| {
        set(stream, edit as usize + 8 + 12, u32::MAX - 3);
        edit
    });
    let long_directory = edited(&|stream, edit| {
        let directory = stream.len() as u32;
        stream.extend(le16(&[0, 0x1772]));
        stream.extend(le32(&[4, 0xFFF0_0001]));
        set(stream, edit as usize + 8 + 12, directory);
        edit
    });
    let repeated = {
        let mut slides = vec![Slide::default(); 40];
        let text = Text::new(ppt::OTHER, &"text ".repeat(2_000));
        slides[0].shapes.push(ppt::shape(&text));
        let presentation = Presentation {
            slides,
            ..Presentation::default()
        };
        let (mut stream, edit) = presentation.stream();
        let offsets: Vec<(u32, u32)> = (4..43).map(|id| (id, first_slide(&stream))).collect();
        let edit = ppt::edit(&mut stream, edit, &offsets);
        ppt::ppt(stream, &ppt::current_user(edit, 0xE391_C05F))
    };
    vec![
        ("groups in groups to the cap", nested(32), SUCCESS),
        ("groups in groups above the cap", nested(100), LIMIT),
        (
            "a style run that is longer than its text",
            one(Text::new(ppt::OTHER, "short").styled(&[
                ppt::paragraphs(u32::MAX, 0, None),
                ppt::characters(u32::MAX, ppt::BOLD),
            ])),
            SUCCESS,
        ),
        (
            "a link after the end of its text",
            one(Text::new(ppt::OTHER, "short").link(u32::MAX, 3, 7)),
            SUCCESS,
        ),
        ("an edit that comes before itself", own_previous, MALFORMED),
        ("an edit after the end", far_edit, MALFORMED),
        ("a directory after the end", far_directory, MALFORMED),
        ("a directory that ends too early", long_directory, MALFORMED),
        ("slides that share one container", repeated, MALFORMED),
    ]
}

fn first_slide(stream: &[u8]) -> u32 {
    const HEADER: [u8; 4] = [0x0F, 0, 0xEE, 0x03];
    let found = stream.windows(4).position(|bytes| bytes == HEADER);
    found.unwrap_or_default() as u32
}

fn doc_cases() -> Vec<Case> {
    let text = |text: &str| Doc::new(vec![para(text)]).streams();
    let with_clx = |positions: &[u32], pieces: &[(u32, u16)]| {
        let mut streams = text("Some text of a paragraph");
        streams.set_clx(&doc::clx(positions, pieces));
        streams
    };
    let narrow = 1 << 30 | (MIN_STREAM * 2) as u32;
    let with_len = |mut streams: doc::Streams, len: u32| {
        streams.word.splice(0x4C..0x50, len.to_le_bytes());
        streams.doc()
    };
    let raw_clx = |clx: &[u8]| {
        let mut streams = text("Some text of a paragraph");
        streams.set_clx(clx);
        streams.doc()
    };

    let empty_pieces = {
        let mut positions = vec![0; 100_000];
        positions.push(25);
        with_clx(&positions, &vec![(narrow, 0); 100_000]).doc()
    };
    let shared_text = {
        let line = "x".repeat(50_000);
        let mut streams = text(&line);
        let count = 400;
        let positions: Vec<u32> = (0..=count).map(|number| number * 50_000).collect();
        streams.set_clx(&doc::clx(&positions, &vec![(narrow, 0); count as usize]));
        with_len(streams, count * 50_000)
    };

    let nested_tables = |depth: u32| {
        let mark = para("deep")
            .sprm(doc::IN_TABLE, &[1])
            .sprm(doc::TABLE_DEPTH, &depth.to_le_bytes())
            .sprm(doc::INNER_CELL, &[1]);
        Doc::new(vec![mark, para("after")]).doc()
    };
    let nested_fields = |depth: usize| {
        let special = [sprm(doc::SPECIAL, &[1])];
        let main = para("").run(&"\u{13}".repeat(depth), &special);
        Doc::new(vec![main.run("inside", &[])]).doc()
    };
    let wide_rows = {
        let edges: Vec<i16> = (0..=250).collect();
        let sprms = [
            sprm(doc::IN_TABLE, &[1]),
            sprm(doc::ROW_END, &[1]),
            sprm(
                doc::TABLE_DEFINITION,
                &doc::table_definition(&edges, &[0; 250]),
            ),
        ];
        let sprms = sprms.concat();
        let row = para("").sprm(doc::MORE_SPRMS, &[0; 4]).mark('\u{7}');
        let document = Doc {
            data: [le16(&[sprms.len() as u16]), sprms].concat(),
            ..Doc::new(vec![row; 4_200])
        };
        document.doc()
    };
    let paragraph_after = |code: u16, operand: &[u8]| {
        Doc::new(vec![para("text").sprm(code, operand), para("after")]).doc()
    };
    let own_base = {
        const BASE: usize = MIN_STREAM + 20 + 4;
        let mut streams = Doc::new(vec![para("text").style(doc::HEADING_1)]).streams();
        streams.table.splice(BASE..BASE + 2, le16(&[1]));
        streams.doc()
    };
    vec![
        ("a style that is its own base", own_base, SUCCESS),
        ("a piece table with no text", raw_clx(&[]), MALFORMED),
        (
            "a piece table that is too long",
            raw_clx(&[2, 0xFF, 0xFF, 0xFF, 0x7F, 0, 0]),
            MALFORMED,
        ),
        (
            "a formatting block that is too long",
            raw_clx(&[1, 0xFF, 0x7F, 0, 0]),
            MALFORMED,
        ),
        ("one hundred thousand empty pieces", empty_pieces, SUCCESS),
        ("pieces that share their text", shared_text, LIMIT),
        (
            "a piece after the end of the stream",
            with_clx(&[0, 25], &[(1 << 30 | 0x3FFF_FFFE, 0)]).doc(),
            MALFORMED,
        ),
        (
            "a piece that ends before its start",
            with_clx(&[0, 10, 5, 25], &[(narrow, 0); 3]).doc(),
            MALFORMED,
        ),
        (
            "a text that is longer than its pieces",
            with_len(text("short"), 1_000_000),
            MALFORMED,
        ),
        (
            "lengths with a sum above 32 bits",
            {
                let mut streams = text("short");
                streams.word.splice(0x4C..0x54, [0xFF; 8]);
                streams.doc()
            },
            MALFORMED,
        ),
        ("tables in tables to the cap", nested_tables(16), SUCCESS),
        ("tables in tables above the cap", nested_tables(17), LIMIT),
        (
            "a table depth of the largest number",
            nested_tables(i32::MAX as u32),
            LIMIT,
        ),
        ("fields in fields to the cap", nested_fields(256), SUCCESS),
        ("fields in fields above the cap", nested_fields(257), LIMIT),
        ("rows with too many cells", wide_rows, LIMIT),
        (
            "a style that does not exist",
            Doc::new(vec![para("text").style(0xFFFE)]).doc(),
            SUCCESS,
        ),
        (
            "a list that does not exist",
            Doc::new(vec![para("text").list(0x7000, 0xFF)]).doc(),
            SUCCESS,
        ),
        (
            "properties after the end of the data",
            paragraph_after(doc::MORE_SPRMS, &[0xFF; 4]),
            SUCCESS,
        ),
        (
            "a property that is longer than its list",
            paragraph_after(doc::TABLE_DEFINITION, &[0xFF, 0xFF, 1]),
            SUCCESS,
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

fn change(bytes: &mut [u8], first: usize, numbers: &mut Numbers) {
    const VALUES: [u32; 8] = [0, 1, 2, 0x7F, 0xFF, 0x7FFF_FFFF, 0x8000_0000, u32::MAX];
    for _ in 0..=numbers.below(4) {
        let at = first + numbers.below(bytes.len() - first);
        let value = match VALUES.get(numbers.below(12)) {
            Some(value) => *value,
            None => numbers.below(1 << 16) as u32,
        };
        let width = [1, 2, 4][numbers.below(3)].min(bytes.len() - at);
        bytes[at..at + width].copy_from_slice(&value.to_le_bytes()[..width]);
    }
}

type Rebuild = Box<dyn Fn(Vec<u8>) -> Vec<u8>>;

pub(crate) fn streams() -> Vec<(&'static str, Vec<u8>, Rebuild)> {
    let (slides, edit) = ppt::presentation().stream();
    let user = ppt::current_user(edit, 0xE391_C05F);
    let word = || doc::document().streams();
    let summary = super::summary().1;
    vec![
        ("Workbook", xls::workbook_stream(), Box::new(xls::xls)),
        (
            "PowerPoint Document",
            slides,
            Box::new(move |stream| ppt::ppt(stream, &user)),
        ),
        (
            "WordDocument",
            word().word,
            Box::new(move |word_stream| {
                let mut streams = word();
                streams.word = word_stream;
                streams.doc()
            }),
        ),
        (
            "1Table",
            word().table,
            Box::new(move |table| {
                let mut streams = word();
                streams.table = table;
                streams.doc()
            }),
        ),
        (
            "Data",
            word().data,
            Box::new(move |data| {
                let mut streams = word();
                streams.data = data;
                streams.doc()
            }),
        ),
        (
            "SummaryInformation",
            summary,
            Box::new(|summary| {
                let stream = xls::stream(&[], &[]);
                cfb(&[("Workbook", stream), (super::SUMMARY, summary)])
            }),
        ),
    ]
}

pub(crate) fn changed_files(count: usize) -> impl Iterator<Item = (String, Vec<u8>)> {
    let streams = streams().into_iter().flat_map(move |(name, stream, file)| {
        let mut numbers = Numbers::new(0x9E37_79B9_7F4A_7C15);
        let first = if stream.len() > MIN_STREAM && name != "WordDocument" {
            MIN_STREAM
        } else {
            0
        };
        (0..count).map(move |number| {
            let mut stream = stream.clone();
            change(&mut stream, first, &mut numbers);
            (format!("{name} {number}"), file(stream))
        })
    });
    let containers = complete_files().into_iter().enumerate();
    let containers = containers.flat_map(move |(format, file)| {
        let mut numbers = Numbers::new(0xD1B5_4A32_D192_ED03);
        (0..count).map(move |number| {
            let mut file = file.clone();
            change(&mut file[..4 * 512], 0, &mut numbers);
            (format!("container {format} {number}"), file)
        })
    });
    streams.chain(containers)
}
