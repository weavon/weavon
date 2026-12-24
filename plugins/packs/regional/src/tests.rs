#[path = "../tests/fixtures/mod.rs"]
mod fixtures;

use weavon_plugin_kit::testing::canonical_outline;
use weavon_plugin_sdk::{Failure, run_on_bytes};

use fixtures::hwp::{self, COMPRESSED, DISTRIBUTION, Para, cell, para, table_properties};
use fixtures::jtd::{ruled_line, top_line};
use fixtures::ofd::{self, Content, text};
use fixtures::{Property, cfb, damage, jtd, property_set};

const UNKNOWN: i32 = Failure::UnknownFormat.status();

fn status(input: &[u8]) -> i32 {
    run_on_bytes(crate::run, input).status
}

fn convert(input: &[u8]) -> String {
    let run = run_on_bytes(crate::run, input);
    assert_eq!(run.status, 0, "the plugin fails");
    canonical_outline(&run.output)
}

fn blocks(input: &[u8]) -> String {
    let outline = convert(input);
    let blocks = outline.lines().filter(|line| !line.starts_with("meta "));
    blocks.collect::<Vec<_>>().join("\n")
}

fn meta(input: &[u8], field: &str) -> Option<String> {
    let prefix = format!("meta {field}: ");
    let outline = convert(input);
    let mut lines = outline.lines();
    lines.find_map(|line| line.strip_prefix(&prefix).map(str::to_owned))
}

#[test]
fn hwp_document_keeps_its_structure() {
    assert_eq!(convert(&hwp::document()), hwp::DOCUMENT_OUTLINE);
}

#[test]
fn table_keeps_its_caption_and_its_spans() {
    let run = run_on_bytes(crate::run, &hwp::document());
    let json = String::from_utf8_lossy(&run.output).into_owned();
    let caption =
        r#"[null,[{"t":"Para","c":[{"t":"Str","c":"표"},{"t":"Space"},{"t":"Str","c":"1"}]}]]"#;
    let wide_cell =
        r#"[["",[],[]],{"t":"AlignDefault"},2,1,[{"t":"Plain","c":[{"t":"Str","c":"사과"}]}]]"#;
    for part in [caption, wide_cell, r#"{"t":"LowerAlpha"},{"t":"OneParen"}"#] {
        assert!(json.contains(part), "{part} is not in {json}");
    }
}

#[test]
fn hwp_document_can_have_no_compression() {
    let section = hwp::section(&hwp::document_text());
    let file = hwp::file(0, hwp::info(), section, vec![hwp::summary()]);
    assert_eq!(convert(&file), hwp::DOCUMENT_OUTLINE);
}

#[test]
fn distribution_document_needs_no_password() {
    let section = hwp::deflate(&hwp::section(&hwp::document_text()));
    let file = hwp::file(
        COMPRESSED | DISTRIBUTION,
        hwp::deflate(&hwp::info()),
        hwp::distribute(&section),
        vec![hwp::summary()],
    );
    assert_eq!(convert(&file), hwp::DOCUMENT_OUTLINE);
}

#[test]
fn hwp_document_shows_each_section() {
    let section = |text: &str| hwp::deflate(&hwp::section(&[para(text)]));
    let second = vec![("BodyText/Section1", section("둘"))];
    let info = hwp::deflate(&hwp::info());
    let file = hwp::file(COMPRESSED, info, section("하나"), second);
    assert_eq!(blocks(&file), "para: 하나\npara: 둘");
}

#[test]
fn numbers_continue_after_other_text() {
    let item = |text: &str| para(text).shaped(hwp::NUMBER_1);
    let sub = |text: &str| para(text).shaped(hwp::NUMBER_2);
    let text = [
        item("a"),
        sub("b"),
        para("c"),
        sub("d"),
        item("e"),
        sub("f"),
    ];
    assert_eq!(
        blocks(&hwp::hwp(&text)),
        "3. plain: a\n3. 1. plain: b\npara: c\n2. plain: d\n4. plain: e\n4. 1. plain: f"
    );
}

#[test]
fn text_of_a_paragraph_keeps_its_special_characters() {
    let text = para("a").units(&[10]).run("b", 0).units(&[24]).run("c", 0);
    let text = text.units(&[9, 0, 0, 0, 0, 0, 0, 9]).run("d", 0);
    let text = text.units(&[30]).run("e", 0).units(&[31]).run("f", 0);
    let emoji = para("").run("\u{1F600}", 0);
    assert_eq!(
        blocks(&hwp::hwp(&[text, emoji])),
        "para: a<br>b-c d\u{A0}e f\npara: \u{1F600}"
    );
}

#[test]
fn page_number_has_no_text() {
    const PAGE: u32 = 0;
    let text = para("쪽").auto_number(PAGE, 4);
    assert_eq!(blocks(&hwp::hwp(&[text])), "para: 쪽");
}

#[test]
fn link_to_a_place_in_the_document_is_text() {
    let text = para("").link("?#bookmark;1;0;0;", "여기");
    assert_eq!(blocks(&hwp::hwp(&[text])), "para: 여기");
}

#[test]
fn table_in_a_cell_stays_in_the_cell() {
    let one = |text: Para| {
        [
            vec![table_properties(1, 1, false)],
            cell([0, 0, 1, 1], vec![text]),
        ]
        .concat()
    };
    let inner = para("앞").table(one(para("안")));
    let outer = para("").table(one(inner));
    assert_eq!(blocks(&hwp::hwp(&[outer])), "td: para: 앞 td: 안");
}

#[test]
fn cell_outside_its_table_has_no_place() {
    let file = hwp::table_with_a_cell_outside();
    assert_eq!(blocks(&file), "th: a | b\nth: c\ntd: d | e");
    let json = String::from_utf8_lossy(&run_on_bytes(crate::run, &file).output).into_owned();
    let cells = |spans: &str| {
        json.matches(&format!(r#""AlignDefault"}},{spans},["#))
            .count()
    };
    assert_eq!((cells("1,1"), cells("2,1")), (4, 1), "{json}");
}

fn equation(script: &str) -> String {
    let outline = blocks(&hwp::hwp(&[para("").equation(script)]));
    let math = outline.strip_prefix("para: Math(DisplayMath, \"");
    let math = math.and_then(|math| math.strip_suffix("\")"));
    math.unwrap_or(&outline).replace("\\\\", "\\")
}

#[test]
fn equation_scripts_become_latex() {
    let scripts = [
        ("a over b", r"\frac{a}{b}"),
        ("{a+b} over {c+d}", r"\frac{a+b}{c+d}"),
        ("x^2 + y_1^3", r"x^{2} + y_{1}^{3}"),
        ("sqrt {x+1}", r"\sqrt{x+1}"),
        ("^3 sqrt x", r"\sqrt[3]{x}"),
        ("sum _{i=1} ^{n} i", r"\sum_{i=1}^{n} i"),
        ("int _0 ^1 f(x) dx", r"\int_{0}^{1} f(x) dx"),
        (
            "lim _{x -> 0} {sin x} over x",
            r"\lim_{x \to 0} \frac{\sin x}{x}",
        ),
        ("alpha + BETA != GAMMA", r"\alpha + \mathrm{B} \neq \Gamma"),
        ("LEFT ( a over b RIGHT )", r"\left( \frac{a}{b} \right)"),
        (
            "matrix {a & b # c & d}",
            r"\begin{matrix} a & b \\ c & d \end{matrix}",
        ),
        (
            "pmatrix {1 & 0 # 0 & 1}",
            r"\begin{pmatrix} 1 & 0 \\ 0 & 1 \end{pmatrix}",
        ),
        (
            "cases {1 & x>0 # 0 & x<=0}",
            r"\begin{cases} 1 & x>0 \\ 0 & x\leq0 \end{cases}",
        ),
        ("a=b # c=d", r"\begin{aligned} a=b \\ c=d \end{aligned}"),
        ("vec a CDOT hat b", r"\vec{a} \cdot \widehat{b}"),
        ("rm sin it x", r"\sin x"),
        ("\"만약\" x TIMES y", r"\text{만약} x \times y"),
        ("50 % # ", r"50 \%"),
        ("n choose k", r"\binom{n}{k}"),
    ];
    let shown: Vec<_> = scripts.map(|(script, _)| (script, equation(script))).into();
    let expected: Vec<_> = scripts
        .map(|(script, latex)| (script, latex.to_owned()))
        .into();
    assert_eq!(shown, expected);
}

#[test]
fn equation_in_too_many_groups_stays_a_script() {
    let script = format!("{}x{}", "{".repeat(40), "}".repeat(40));
    let text = para("").equation(&script);
    assert_eq!(blocks(&hwp::hwp(&[text])), format!("para: {script}"));
}

#[test]
fn jtd_document_keeps_its_structure() {
    assert_eq!(convert(&jtd::document()), jtd::DOCUMENT_OUTLINE);
}

#[test]
fn jtd_text_can_be_in_pieces() {
    let body = |text: &str| jtd::text_stream(&jtd::text(text), &[]);
    let store = jtd::store(&[
        jtd::piece_list(&[(2, 2), (3, 1)]),
        body("うえ\n"),
        body("あい"),
    ]);
    assert_eq!(blocks(&jtd::file(store)), "para: あいうえ");
}

#[test]
fn ruled_line_with_no_table_is_text() {
    let units = [ruled_line(&[1, 30], &["本文"], false), jtd::text("次\n")];
    assert_eq!(blocks(&jtd::jtd(&units.concat())), "para: 本文\npara: 次");
}

#[test]
fn text_after_a_table_starts_a_new_table() {
    let table = |cell: &str| [top_line(20), ruled_line(&[1, 11, 21], &[cell, "x"], true)].concat();
    let units = [table("a"), jtd::text("b\n"), table("c")];
    assert_eq!(
        blocks(&jtd::jtd(&units.concat())),
        "td: a | x\npara: b\ntd: c | x"
    );
}

#[test]
fn invoice_keeps_its_table_and_its_fields() {
    assert_eq!(convert(&ofd::invoice()), ofd::INVOICE_OUTLINE);
}

#[test]
fn text_of_a_page_has_its_reading_order() {
    let page = Content::default().text(&[
        text(20.0, 60.0, 3.0, "第二段"),
        text(20.0, 45.0, 3.0, "续行"),
        text(26.0, 40.0, 3.0, "第一段的第一行很长"),
        text(20.0, 20.0, 5.0, "标题"),
        text(20.0, 80.0, 3.0, "这是一个更长的行其中有很多字"),
    ]);
    assert_eq!(
        blocks(&ofd::ofd(&[page])),
        "h1: 标题\npara: 第一段的第一行很长\npara: 续行\npara: 第二段\npara: 这是一个更长的行其中有很多字"
    );
}

#[test]
fn full_lines_join_to_one_paragraph() {
    let page = Content::default().text(&[
        text(20.0, 40.0, 3.0, "这一行到达右边"),
        text(20.0, 45.0, 3.0, "下一行也到右边"),
        text(20.0, 50.0, 3.0, "结束"),
        text(20.0, 55.0, 3.0, "新段"),
    ]);
    assert_eq!(
        blocks(&ofd::ofd(&[page])),
        "para: 这一行到达右边下一行也到右边结束\npara: 新段"
    );
}

#[test]
fn columns_come_one_after_the_other() {
    let line = |x: f32, row: f32, words: &'static str| text(x, 40.0 + row * 5.0, 3.0, words);
    let texts: Vec<_> = (0_u8..8)
        .flat_map(|row| {
            let row = f32::from(row);
            [
                line(20.0, row, "左边左边左边左边左边左边左边"),
                line(110.0, row, "右边右边右边右边右边右边右边"),
            ]
        })
        .collect();
    let outline = blocks(&ofd::ofd(&[Content::default().text(&texts)]));
    assert_eq!(
        outline,
        format!("para: {}\npara: {}", "左边".repeat(56), "右边".repeat(56))
    );
}

#[test]
fn outline_gives_the_level_of_a_heading() {
    let files = [
        (ofd::ROOT, ofd::root(ofd::DOC_ID)),
        (
            "Doc_0/Document.xml",
            ofd::document_xml(
                "",
                1,
                r#"<ofd:Outlines><ofd:OutlineElem Title="第一章"><ofd:OutlineElem Title="第 一 节"/></ofd:OutlineElem></ofd:Outlines>"#,
            ),
        ),
        (
            "Doc_0/Pages/Page_0/Content.xml",
            Content::default()
                .text(&[
                    text(20.0, 20.0, 3.0, "第一章"),
                    text(20.0, 30.0, 3.0, "第一节"),
                    text(20.0, 40.0, 3.0, "正文"),
                ])
                .page(""),
        ),
    ];
    assert_eq!(
        blocks(&ofd::zip(&files)),
        "h1: 第一章\nh2: 第一节\npara: 正文"
    );
}

#[test]
fn broken_rules_of_ofd_give_warnings() {
    let page = Content::default()
        .raw(r#"<ofd:ImageObject ID="1" Boundary="0 0 9 9"/><ofd:PathObject ID="1" Boundary="0 0 9 9"/>"#)
        .page(r#"<ofd:Template TemplateID="9"/>"#);
    let files = [
        (ofd::ROOT, ofd::root("").replace(" DocType=\"OFD\"", "")),
        ("Doc_0/Document.xml", ofd::document_xml("", 2, "")),
        ("Doc_0/Pages/Page_0/Content.xml", page),
    ];
    let warnings = meta(&ofd::zip(&files), "ofd-warnings").unwrap_or_default();
    assert_eq!(
        warnings,
        "[The element OFD has no attribute DocType.; The element DocInfo has no DocID.; \
         Page 1 names the template 9 that is missing.; Page 1 has two objects with one ID.; \
         Page 1 has an image and no text.; The file Doc_0/Pages/Page_1/Content.xml is missing.]"
    );
    assert_eq!(meta(&ofd::invoice(), "ofd-warnings"), None);
}

#[test]
fn other_files_have_an_unknown_format() {
    let old = property_set(&[(2, Property::Utf16("x"))]);
    let mut header = hwp::file_header(0);
    header[35] = 3;
    let files = [
        Vec::new(),
        b"HWP Document File V3.00 \x1a\x01\x02\x03\x04\x05".to_vec(),
        cfb(&[("WordDocument", old)]),
        cfb(&[("FileHeader", header), ("DocInfo", hwp::info())]),
        cfb(&[("FileHeader", vec![0; 256])]),
        cfb(&[("DocumentText", vec![0; 256])]),
        ofd::zip(&[("word/document.xml", "<x/>".into())]),
    ];
    for file in files {
        assert_eq!(status(&file), UNKNOWN);
    }
}

fn check(name: &str, input: &[u8]) -> i32 {
    let run = run_on_bytes(crate::run, input);
    if run.status == 0 {
        canonical_outline(&run.output);
    }
    assert!((0..=6).contains(&run.status), "{name}: {}", run.status);
    run.status
}

#[test]
fn damaged_files_end_with_their_status() {
    for (name, input, expected) in damage::cases() {
        assert_eq!(check(name, &input), expected, "{name}");
    }
}

#[test]
fn cut_files_end_with_a_status() {
    const STEP: usize = 7;
    for (name, part, file) in damage::parts() {
        for len in (0..part.len()).rev().step_by(STEP) {
            check(&name, &file(part[..len].to_vec()));
        }
    }
    for file in damage::complete_files() {
        for len in (0..file.len()).step_by(61) {
            check("a file", &file[..len]);
        }
    }
}

#[test]
fn changed_files_end_with_a_status() {
    for (name, input) in damage::changed_files(500) {
        check(&name, &input);
    }
}
