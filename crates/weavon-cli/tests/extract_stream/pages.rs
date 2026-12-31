use std::fs;
use std::io::{BufRead as _, BufReader};
use std::process::{Command, Stdio};

use serde_json::Value;

use super::Work;
use super::book::{file, objects, pdf};

#[path = "../../../weavon-pages/tests/pages/xml.rs"]
mod xml;

const LOCKED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../weavon-pdf/tests/fixtures/encrypted/rc4-128.pdf"
);

impl Work {
    fn book(pages: usize) -> Self {
        let work = Self::new();
        fs::write(work.0.join("book.pdf"), pdf(pages)).unwrap();
        work
    }

    fn records(&self, args: &[&str]) -> Vec<Value> {
        let output = self.extract(&[&["book.pdf", "--stream"], args].concat());
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {message}");
        assert_eq!(message, "", "{args:?}");
        records(&output.stdout)
    }

    fn drawn(&self, args: &[&str]) {
        let output = self.extract(&[&["book.pdf"], args].concat());
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {message}");
        assert!(output.stdout.is_empty(), "{args:?}");
    }

    fn svg(&self, name: &str) -> Vec<xml::Element> {
        xml::parse(&fs::read_to_string(self.0.join(name)).expect(name))
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

fn records(output: &[u8]) -> Vec<Value> {
    output
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice(line).expect("one JSON object on each line"))
        .collect()
}

fn of_page(records: &[Value], page: u64) -> Vec<&Value> {
    records
        .iter()
        .filter(|record| record["record"] == "block" && record["original_page"] == page)
        .collect()
}

fn page_numbers(records: &[Value]) -> Vec<u64> {
    records
        .iter()
        .filter(|record| record["record"] == "page")
        .map(|record| record["original_page"].as_u64().unwrap())
        .collect()
}

fn text(value: &Value) -> String {
    match value {
        Value::Object(node) => match node.get("t").and_then(Value::as_str) {
            Some("Str") => node["c"].as_str().unwrap().to_owned(),
            Some("Space") => " ".to_owned(),
            Some("Image") => String::new(),
            _ => node.get("c").map(text).unwrap_or_default(),
        },
        Value::Array(items) => items.iter().map(text).collect(),
        _ => String::new(),
    }
}

fn is_furniture(record: &Value) -> bool {
    record["furniture"] == true
}

fn edges(record: &Value) -> [f64; 4] {
    ["l", "t", "r", "b"].map(|edge| record["bbox"][edge].as_f64().expect("a coordinate"))
}

fn turned(pages: usize, degrees: u32) -> Vec<u8> {
    let boxes = "/MediaBox [0 0 612 792]";
    let turn = format!("{boxes} /Rotate {degrees}");
    let objects: Vec<String> = objects(pages)
        .iter()
        .map(|object| object.replace(boxes, &turn))
        .collect();
    file(&objects)
}

#[test]
fn each_kind_of_block_has_its_page_its_box_and_its_locator() {
    let work = Work::book(4);
    let records = work.records(&[]);
    assert_eq!(page_numbers(&records), [1, 2, 3, 4]);
    let mut body = 0;
    for block in of_page(&records, 4) {
        assert_eq!(block["page"], 4);
        assert_eq!(block["coord_origin"], "top-left");
        let expected = if is_furniture(block) {
            "book.pdf#p4".to_owned()
        } else {
            body += 1;
            format!("book.pdf#p4/b{body}")
        };
        assert_eq!(block["locator"], expected);
        let [l, t, r, b] = edges(block);
        assert!(0.0 <= l && l < r && r <= 612.0, "{block}");
        assert!(0.0 <= t && t < b && b <= 792.0, "{block}");
    }
    let found: Vec<(&str, String)> = of_page(&records, 4)
        .iter()
        .map(|block| {
            let kind = block["element_type"].as_str().unwrap();
            (kind, text(&block["block"]))
        })
        .collect();
    let body: String = (0..4)
        .map(|row| format!("Line {row} of the body text of page 4 goes on. "))
        .collect();
    let expected = [
        ("running_header", "Annual report"),
        ("heading", "Chapter 4"),
        ("paragraph", body.trim_end()),
        ("bullet_list", "Pens and paperInk and brushes"),
        ("equation", "E = m + k"),
        ("table", "ItemCountPricePens124.80Ink39.00"),
        ("figure", "Figure 1: The plan of the house."),
        ("running_footer", "4"),
    ];
    let found: Vec<(&str, &str)> = found
        .iter()
        .map(|(kind, words)| (*kind, words.as_str()))
        .collect();
    assert_eq!(found, expected);
    let equation = of_page(&records, 4)[4];
    let [l, t, r, b] = edges(equation);
    assert!(
        l == 250.0 && r < 330.0 && 240.0 < t && b < 275.0,
        "{equation}"
    );
}

#[test]
fn chosen_pages_keep_their_order_and_their_numbers_in_the_file() {
    let work = Work::book(12);
    for (list, expected) in [
        ("2,1", vec![2, 1]),
        ("1,3,5-7", vec![1, 3, 5, 6, 7]),
        ("12,3", vec![12, 3]),
        ("11-", vec![11, 12]),
    ] {
        let records = work.records(&["--pages", list]);
        assert_eq!(page_numbers(&records), expected, "{list}");
        for page in expected {
            let blocks = of_page(&records, page);
            let heading = format!("Chapter {page}");
            assert!(
                blocks.iter().any(|block| text(&block["block"]) == heading),
                "{list}"
            );
            let page_locator = format!("book.pdf#p{page}");
            let place = format!("{page_locator}/b");
            assert!(
                blocks.iter().all(|block| {
                    let found = block["locator"].as_str().unwrap();
                    if is_furniture(block) {
                        found == page_locator
                    } else {
                        found.starts_with(&place)
                    }
                }),
                "{list}"
            );
        }
    }
}

#[test]
fn a_page_list_that_does_not_fit_the_file_is_refused_and_writes_nothing() {
    let work = Work::book(4);
    fs::write(work.0.join("out.ndjson"), "kept").unwrap();
    for list in [
        "5",
        "0",
        "3-2",
        "2,2",
        "1-3,3",
        "x",
        "",
        "-2",
        "1,,2",
        "99999999999999999999",
    ] {
        for rest in [
            &["--stream", "-o", "out.ndjson"][..],
            &["--overlay", "boxes"],
        ] {
            let message = work.refused(&[&["book.pdf", "--pages", list], rest].concat());
            assert!(message.contains("--pages"), "{list}: {message}");
        }
    }
    assert_eq!(work.names(), ["book.pdf", "out.ndjson"]);
    assert_eq!(fs::read(work.0.join("out.ndjson")).unwrap(), b"kept");
}

#[test]
fn an_output_file_gets_the_records_and_never_replaces_the_input() {
    let work = Work::book(2);
    let shown = work.extract(&["book.pdf", "--stream"]).stdout;
    let saved = work.extract(&["book.pdf", "--stream", "-o", "new/out.ndjson"]);
    assert!(saved.status.success() && saved.stdout.is_empty());
    assert_eq!(fs::read(work.0.join("new/out.ndjson")).unwrap(), shown);

    let before = fs::read(work.0.join("book.pdf")).unwrap();
    for output in ["book.pdf", "./book.pdf"] {
        let message = work.refused(&["book.pdf", "--stream", "-o", output]);
        assert!(message.contains("would replace the input"), "{message}");
    }
    for overlay in ["book.pdf", "./book.pdf"] {
        work.refused(&["book.pdf", "--overlay", overlay]);
    }
    assert_eq!(fs::read(work.0.join("book.pdf")).unwrap(), before);
}

#[test]
fn options_that_do_not_go_together_are_refused() {
    let work = Work::book(1);
    for (args, expected) in [
        (
            &["book.pdf", "--pages", "1"][..],
            "with --stream or --overlay",
        ),
        (
            &["book.pdf", "--stream", "--to", "json"],
            "--stream without --to",
        ),
        (
            &["book.pdf", "--stream", "--format=json"],
            "--stream without --format",
        ),
        (
            &["book.pdf", "--stream", "--json", "--format", "markdown"],
            "--stream without --format",
        ),
        (
            &["book.pdf", "--ocr", "cat", "--stream"],
            "--stream without --ocr",
        ),
        (
            &["book.pdf", "--stream", "--envelope"],
            "--stream without --envelope",
        ),
        (
            &["book.pdf", "--overlay", "a", "--clean"],
            "--overlay without --clean",
        ),
        (
            &["book.pdf", "--overlay", "a", "-o", "b"],
            "-o with --stream",
        ),
        (&["book.pdf", "--stream", "--schema", "s.json"], ""),
        (&["-", "--stream"], "the path of a PDF file"),
        (
            &["https://example.com/a.pdf", "--stream"],
            "the path of a PDF file",
        ),
        (
            &["-f", "markdown", "book.pdf", "--stream"],
            "the path of a PDF file",
        ),
        (&["book.pdf", "--overlay", ""], "a folder or a .svg file"),
        (&["book.pdf", "--overlay", "-"], "a folder or a .svg file"),
        (
            &["book.pdf", "--overlay", "out.png"],
            "a folder or a .svg file",
        ),
        (&["book.pdf", "--stream=yes"], "--stream"),
    ] {
        let message = work.refused(args);
        assert!(message.contains(expected), "{args:?}: {message}");
    }
    assert_eq!(work.names(), ["book.pdf"]);
}

#[test]
fn the_json_option_of_the_program_keeps_the_records() {
    let work = Work::book(1);
    let output = work.extract(&["-f", "pdf", "book.pdf", "--stream", "--json"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(page_numbers(&records(&output.stdout)), [1]);
}

#[test]
fn an_encrypted_file_opens_with_its_password() {
    let work = Work::new();
    let locked = work.extract(&[LOCKED, "--stream"]);
    assert_eq!(locked.status.code(), Some(64));
    let message = String::from_utf8_lossy(&locked.stderr);
    assert!(message.contains("--password-env NAME"), "{message}");

    let opened = work
        .command(&[LOCKED, "--stream", "--password-env", "PDF_PASSWORD"])
        .env("PDF_PASSWORD", "user128")
        .output()
        .unwrap();
    assert!(opened.status.success(), "{opened:?}");
    let records = records(&opened.stdout);
    assert!(
        of_page(&records, 1)
            .iter()
            .any(|block| text(&block["block"]).contains("RC4 128 bit text")),
        "{records:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_pipe_a_device_and_a_folder_are_refused_at_once() {
    let work = Work::new();
    let pipe = work.0.join("pipe.pdf");
    nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::S_IRWXU).unwrap();
    for input in ["pipe.pdf", "/dev/zero", "."] {
        let output = work.extract_in_time(&[input, "--stream"]);
        assert_eq!(output.status.code(), Some(1), "{input}");
    }
}

#[test]
fn a_closed_pipe_ends_the_records_and_keeps_the_drawings() {
    let work = Work::book(200);
    for overlay in [&[][..], &["--overlay", "boxes"]] {
        let mut child = work
            .command(&[&["book.pdf", "--stream"], overlay].concat())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut first = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut first)
            .unwrap();
        assert_eq!(page_numbers(&records(first.as_bytes())), [1]);
        let output = child.wait_with_output().unwrap();
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success() && message.is_empty(), "{message}");
    }
    assert_eq!(fs::read_dir(work.0.join("boxes")).unwrap().count(), 200);
}

fn assert_draws(svg: &[xml::Element], page: u64, blocks: &[&Value]) {
    assert_eq!(svg[0].name, "svg");
    assert_eq!(svg[0].attr("data-page"), Some(page.to_string().as_str()));
    let boxes: Vec<&xml::Element> = svg
        .iter()
        .filter(|element| element.name == "rect" && element.attr("data-locator").is_some())
        .collect();
    assert!(!blocks.is_empty());
    assert_eq!(boxes.len(), blocks.len());
    for (order, (drawn, block)) in (1..).zip(boxes.iter().zip(blocks)) {
        assert_eq!(drawn.attr("data-locator"), block["locator"].as_str());
        assert_eq!(drawn.attr("data-order"), Some(order.to_string().as_str()));
        let kind = match block["element_type"].as_str().unwrap() {
            "bullet_list" => "list-item",
            "equation" => "formula",
            "running_header" => "header",
            "running_footer" => "footer",
            same => same,
        };
        assert_eq!(drawn.attr("data-kind"), Some(kind));
        let [l, t, r, b] = edges(block);
        let edges = ["x", "y", "width", "height"].map(|name| drawn.num(name));
        for (edge, expected) in edges.into_iter().zip([l, t, r - l, b - t]) {
            assert!((edge - expected).abs() < 0.02, "{edge} {expected} {block}");
        }
    }
    let badges: Vec<&str> = svg
        .windows(2)
        .filter(|pair| pair[0].name == "circle" && pair[1].name == "text")
        .map(|pair| pair[1].text.as_str())
        .collect();
    let expected: Vec<String> = (1..=blocks.len()).map(|order| order.to_string()).collect();
    assert_eq!(badges, expected);
}

#[test]
fn a_folder_gets_one_drawing_for_each_page_with_the_boxes_of_the_records() {
    let work = Work::book(4);
    let records = work.records(&["--overlay", "boxes"]);
    for page in 1..=4 {
        let svg = work.svg(&format!("boxes/page-{page}.svg"));
        assert_draws(&svg, page, &of_page(&records, page));
    }
    assert_eq!(records, work.records(&[]));

    work.drawn(&["--overlay", "some/other/", "--pages", "3,2"]);
    let records = work.records(&["--pages", "3,2"]);
    for page in [2, 3] {
        let svg = work.svg(&format!("some/other/page-{page}.svg"));
        assert_draws(&svg, page, &of_page(&records, page));
    }
    assert_eq!(fs::read_dir(work.0.join("some/other")).unwrap().count(), 2);
}

#[test]
fn a_page_turn_moves_the_boxes_and_the_drawings_and_keeps_the_blocks() {
    let level = Work::book(4).records(&[]);
    let (width, height) = (612.0, 792.0);
    for degrees in [90, 180, 270] {
        let work = Work::new();
        fs::write(work.0.join("book.pdf"), turned(4, degrees)).unwrap();

        let records = work.records(&["--overlay", "boxes"]);

        for page in 1..=4 {
            let (blocks, expected) = (of_page(&records, page), of_page(&level, page));
            assert_eq!(blocks.len(), expected.len(), "{degrees}");
            for (block, level) in blocks.iter().zip(&expected) {
                assert_eq!(block["element_type"], level["element_type"]);
                assert_eq!(block["block"], level["block"]);
                let [l, t, r, b] = edges(level);
                let shown = match degrees {
                    90 => [height - b, l, height - t, r],
                    180 => [width - r, height - b, width - l, height - t],
                    _ => [t, width - r, b, width - l],
                };
                for (edge, shown) in edges(block).into_iter().zip(shown) {
                    assert!((edge - shown).abs() < 0.02, "{degrees} {block} {level}");
                }
            }
            let svg = work.svg(&format!("boxes/page-{page}.svg"));
            assert_draws(&svg, page, &blocks);
        }
    }
}

#[test]
fn an_svg_path_gets_the_first_page_and_names_the_others_by_their_number() {
    let work = Work::book(5);
    work.drawn(&["--overlay", "one.svg", "--pages", "4"]);
    let records = work.records(&["--pages", "4"]);
    assert_draws(&work.svg("one.svg"), 4, &of_page(&records, 4));

    let records = work.records(&["--overlay", "out.svg", "--pages", "1-3,5"]);
    for (name, page) in [
        ("out.svg", 1),
        ("out-2.svg", 2),
        ("out-3.svg", 3),
        ("out-5.svg", 5),
    ] {
        assert_draws(&work.svg(name), page, &of_page(&records, page));
    }
    assert_eq!(
        work.names(),
        [
            "book.pdf",
            "one.svg",
            "out-2.svg",
            "out-3.svg",
            "out-5.svg",
            "out.svg"
        ]
    );
}

#[test]
fn a_drawing_never_replaces_a_file_that_exists() {
    let work = Work::book(3);
    fs::create_dir(work.0.join("boxes")).unwrap();
    fs::write(work.0.join("boxes/notes.txt"), "mine").unwrap();
    fs::write(work.0.join("boxes/page-3.svg"), "mine").unwrap();
    fs::write(work.0.join("out-2.svg"), "mine").unwrap();
    for (overlay, name) in [("boxes", "page-3.svg"), ("out.svg", "out-2.svg")] {
        for stream in [&[][..], &["--stream"]] {
            let message = work.refused(&[&["book.pdf", "--overlay", overlay], stream].concat());
            assert!(message.contains(name), "{message}");
            assert!(message.contains("exists"), "{message}");
        }
    }
    assert_eq!(work.names(), ["book.pdf", "boxes", "out-2.svg"]);
    assert_eq!(fs::read_dir(work.0.join("boxes")).unwrap().count(), 2);
    assert_eq!(fs::read(work.0.join("boxes/page-3.svg")).unwrap(), b"mine");

    work.drawn(&["--overlay", "boxes", "--pages", "1-2"]);
    assert_eq!(fs::read_dir(work.0.join("boxes")).unwrap().count(), 4);
}

#[cfg(unix)]
#[test]
fn a_drawing_does_not_follow_a_link_to_a_new_file() {
    let work = Work::book(1);
    std::os::unix::fs::symlink("elsewhere", work.0.join("out.svg")).unwrap();
    work.refused(&["book.pdf", "--overlay", "out.svg"]);
    assert!(!work.0.join("elsewhere").exists());
}

#[test]
fn a_locator_in_a_drawing_escapes_the_name_of_the_file() {
    let work = Work::new();
    fs::write(work.0.join("a & b #1.pdf"), pdf(1)).unwrap();
    let output = work.extract(&["a & b #1.pdf", "--stream", "--overlay", "out.svg"]);
    assert!(output.status.success(), "{output:?}");
    let records = records(&output.stdout);
    let blocks = of_page(&records, 1);
    assert_eq!(blocks[0]["locator"], "a & b %231.pdf#p1/b1");
    assert_draws(&work.svg("out.svg"), 1, &blocks);
}

#[test]
fn a_stamp_is_furniture_so_read_opens_each_block_locator() {
    let work = Work::new();
    let weavon = |args: &[&str]| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&work.0)
            .args(args)
            .output()
            .unwrap();
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {message}");
        String::from_utf8(output.stdout).unwrap()
    };
    let body: String = (1..=6)
        .map(|part| {
            format!(
                "# Part {part}\n\nPart {part} {}\n\n",
                "goes on and on ".repeat(30)
            )
        })
        .collect();
    fs::write(work.0.join("doc.md"), body).unwrap();
    weavon(&["doc.md", "-o", "doc.pdf"]);
    let stamp = |input: &str, text: &str, place: &str, page: &str, output: &str| {
        weavon(&[
            "pdf",
            "stamp",
            input,
            "--text",
            text,
            "--position",
            place,
            "--pages",
            page,
            "-o",
            output,
        ]);
    };
    stamp("doc.pdf", "Draft", "header", "1", "one.pdf");
    stamp("one.pdf", "Copy", "center", "2", "two.pdf");
    let records = records(weavon(&["extract", "two.pdf", "--stream"]).as_bytes());
    let words = |text: &str| {
        let words: Vec<&str> = text
            .split_whitespace()
            .filter(|word| !word.trim_start_matches('#').is_empty())
            .collect();
        words.join(" ")
    };
    let mut stamps = Vec::new();
    for page in [1, 2] {
        let blocks = of_page(&records, page);
        assert!(blocks.len() > 2, "page {page}: {blocks:?}");
        for block in blocks {
            let shown = words(&text(&block["block"]));
            if is_furniture(block) {
                stamps.push(shown);
                continue;
            }
            let locator = block["locator"].as_str().unwrap();
            assert_eq!(words(&weavon(&["read", locator])), shown, "{locator}");
        }
    }
    for stamp in ["Draft", "Copy"] {
        assert!(stamps.iter().any(|shown| shown == stamp), "{stamps:?}");
    }
}

#[test]
fn both_readers_follow_unique_phrases_across_page_layouts() {
    let work = Work::new();
    let mut book = objects(6);
    let mut anchors = Vec::new();
    for page in 0..6 {
        let mut content =
            String::from("BT /F1 15 Tf 120 690 Td (Main heading above this page) Tj ET\n");
        for column in 0..if page % 2 == 0 { 2 } else { 1 } {
            for row in 0..4 {
                let title = ["Copper", "Silver", "Iron", "Gold", "Tin", "Zinc"][page];
                let side = ["left", "right"][column];
                let color = ["red", "blue", "green", "white"][row];
                let phrase = format!("{title} follows the {side} {color} route");
                let x = 64 + column * 162;
                let y = 620 - row * 14;
                content.push_str(&format!("BT /F1 10 Tf {x} {y} Td ({phrase}) Tj ET\n"));
                anchors.push(phrase);
            }
        }
        content.push_str("BT /F1 10 Tf 208 40 Td (End of page) Tj ET\n");
        book[6 + 2 * page] = format!(
            "<< /Length {} >>\nstream\n{content}endstream",
            content.len()
        );
    }
    fs::write(work.0.join("book.pdf"), file(&book)).unwrap();
    let score = |text: &str| {
        let mut tails = Vec::new();
        for phrase in &anchors {
            let pos = text
                .find(phrase)
                .unwrap_or_else(|| panic!("Missing {phrase} in {text}"));
            let next = tails.partition_point(|&last| last < pos);
            if next == tails.len() {
                tails.push(pos)
            } else {
                tails[next] = pos
            }
        }
        tails.len()
    };
    let stream = |args: &[&str]| {
        work.records(args)
            .iter()
            .filter(|v| v["record"] == "block")
            .map(|v| text(&v["block"]))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&work.0)
        .args(["book.pdf", "-t", "plain", "--wrap=none"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let plain = String::from_utf8(output.stdout).unwrap();
    assert_eq!(score(&plain), anchors.len(), "{plain}");
    assert_eq!(score(&stream(&[])), anchors.len());
    assert!(score(&stream(&["--pages", "6,5,4,3,2,1"])) <= 8);
}

#[test]
fn stream_keeps_empty_cells_scripts_and_layout_warnings_separate() {
    let work = Work::new();
    let mut book = objects(1);
    let mut content = String::from(
        "BT /F1 10 Tf 72 710 Td (a) Tj /F1 7 Tf 3 Ts (2) Tj
         0 Ts /F1 10 Tf ( H) Tj /F1 7 Tf -2 Ts (2) Tj 0 Ts /F1 10 Tf (O) Tj ET
         BT /F1 10 Tf 72 350 Td (First reading) Tj ET
         BT /F1 10 Tf 77 350 Td (Second reading) Tj ET\n",
    );
    for (y, cells) in [
        (615, ["Part", "Expected", "Actual", "Status"]),
        (600, ["Blue", "15", "", "Unknown"]),
        (585, ["Red", "40", "4", "CRITICAL"]),
        (570, ["Green", "35", "35", "OK"]),
    ] {
        for (x, cell) in [72, 190, 300, 412].into_iter().zip(cells) {
            content.push_str(&format!("BT /F1 10 Tf {x} {y} Td ({cell}) Tj ET\n"));
        }
    }
    book[6] = format!(
        "<< /Length {} >>\nstream\n{content}endstream",
        content.len()
    );
    fs::write(work.0.join("book.pdf"), file(&book)).unwrap();
    let output = work.extract(&["book.pdf", "--stream"]);
    let warning = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{warning}");
    assert!(warning.contains("page 1 near (77, 350)"), "{warning}");
    let data = records(&output.stdout);
    let blocks = of_page(&data, 1);
    let formula = &blocks[0]["block"]["c"];
    assert_eq!(formula[1]["t"], "Superscript", "{formula}");
    assert_eq!(formula[4]["t"], "Subscript", "{formula}");
    let table = blocks
        .iter()
        .find(|b| b["element_type"] == "table")
        .unwrap();
    let rows = &table["block"]["c"][4][0][3];
    let fields = |row: usize| {
        rows[row][1]
            .as_array()
            .unwrap()
            .iter()
            .map(text)
            .collect::<Vec<_>>()
    };
    assert_eq!(fields(0), ["Blue", "15", "", "Unknown"]);
    assert_eq!(fields(1), ["Red", "40", "4", "CRITICAL"]);
}

fn read_both(content: &str) -> (Vec<Value>, Vec<Value>) {
    let work = Work::new();
    let mut book = objects(1);
    book[0] = "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 8 0 R >>".into();
    book[3] = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>".into();
    book[5] = book[5].replace("/MediaBox", "/StructParents 0 /MediaBox");
    book[6] = format!(
        "<< /Length {} >>\nstream\n{content}\nendstream",
        content.len()
    );
    book.push("<< /Type /StructTreeRoot /K 9 0 R >>".into());
    book.push("<< /Type /StructElem /S /P /K 0 /Pg 6 0 R >>".into());
    fs::write(work.0.join("book.pdf"), file(&book)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&work.0)
        .args(["book.pdf", "-t", "json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let doc: Value = serde_json::from_slice(&output.stdout).unwrap();
    let stream = of_page(&work.records(&[]), 1)
        .iter()
        .map(|r| r["block"].clone())
        .collect();
    (doc["blocks"].as_array().unwrap().clone(), stream)
}

#[test]
fn short_headings_stay_above_their_own_columns() {
    let mut content =
        String::from("BT /F2 11 Tf 72 700 Td (1. Intro) Tj 248 0 Td (2. Method) Tj ET\n");
    for y in [678, 665, 652, 639] {
        content.push_str(&format!(
            "BT /F1 10 Tf 72 {y} Td (Left column line with plenty of prose here.) Tj
           248 0 Td (Right column line with plenty of prose here.) Tj ET\n"
        ));
    }
    let (default, stream) = read_both(&content);
    for blocks in [stream, default] {
        let words = blocks.iter().map(text).collect::<Vec<_>>().join(" ");
        assert!(
            words.rfind("Left").unwrap() < words.find("Method").unwrap(),
            "{words}"
        );
        assert!(
            words.find("Intro").unwrap() < words.find("Left").unwrap(),
            "{words}"
        );
        assert!(!blocks.iter().any(|b| b["t"] == "Table"));
    }
}

#[test]
fn same_size_exponents_keep_their_rise() {
    let (default, stream) =
        read_both("BT /F1 12 Tf 72 700 Td (x) Tj ET BT /F1 12 Tf 4 Ts 80 700 Td (2) Tj ET");
    for blocks in [default, stream] {
        assert_eq!(blocks[0]["c"][1]["t"], "Superscript", "{blocks:?}");
        assert_eq!(text(&blocks[0]["c"][1]), "2");
    }
}

#[test]
fn tagged_scripts_stay_together_across_changes_of_font() {
    for (rise, tag) in [(4, "Superscript"), (-3, "Subscript")] {
        let (default, stream) = read_both(&format!("/P <</MCID 0>> BDC BT /F1 12 Tf 72 700 Td (a) Tj
          /F1 8 Tf {rise} Ts (x) Tj /F2 8 Tf (+) Tj /F1 8 Tf (y) Tj 0 Ts /F1 12 Tf ( = z) Tj ET EMC"));
        for blocks in [default, stream] {
            assert_eq!(blocks[0]["c"][1]["t"], tag, "{blocks:?}");
            assert_eq!(text(&blocks[0]["c"][1]), "x+y", "{blocks:?}");
        }
    }
}

#[test]
fn raised_and_lowered_digits_share_the_body_baseline() {
    let (default, stream) = read_both(
        "BT /F1 10 Tf 72 700 Td (x) Tj 4 Ts (2) Tj 0 Ts ( + y) Tj -3 Ts (0) Tj 0 Ts ( = z) Tj ET",
    );
    for blocks in [default, stream] {
        assert_eq!(blocks.len(), 1, "{blocks:?}");
        let items = blocks[0]["c"].as_array().unwrap();
        for (kind, digit) in [("Superscript", "2"), ("Subscript", "0")] {
            assert!(
                items
                    .iter()
                    .any(|item| item["t"] == kind && text(item) == digit),
                "{blocks:?}"
            );
        }
    }
}
