//! One native-mode document that uses five PDF features together:
//! font-family fallback (#192), inline code CSS (#194), table cell CSS
//! (#195), raw HTML (#198) and page footnotes (#197), with a table of
//! contents, the PDF/A-2u and PDF/UA-1 checks, and `weavon audit`.

#![forbid(unsafe_code)]
#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

#[path = "../../weavon-pdf/tests/shared/glyph_strings.rs"]
mod glyph_strings;
use glyph_strings::with_hex_codes;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

/// A 1 by 1 grey PNG image.
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x00, 0x00, 0x00, 0x00, 0x3a, 0x7e, 0x9b,
    0x55, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x01, 0x48, 0xaf, 0xa4, 0x71, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

/// The CJK fixture has Han, kana, Hangul and ` ,.123ABCabc`. The serif
/// fixture has the lowercase Latin letters, so each cell text takes one face. Neither has `→`, which the bundled
/// `monospace` face has.
const FONTS: [&str; 2] = ["weavon-test-cjk.otf", "weavon-test-serif.otf"];

const CSS: &str = r#"
  body { font-family: "WeavonTestCJK Regular", "WeavonTestSerif Regular", monospace; }
  code { color: #aa2200; background: #eeeeff; font-family: "WeavonTestCJK Regular", monospace; }
  th { background: #ffeecc; color: #330000; }
  td { color: #003300; }
  th.clear { background: none; }
  .two { columns: 2; }
"#;

const BODY: &str = r##"
# Intro heading[^h]

Body xx 中 → text with `code 中 →` here.[^b]

| Key | Value |
|-----|-------|
| kq  | vq[^t] |

<figure id="fig"><img src="dot.png" alt="A dot" width="24"><figcaption>Figure caption</figcaption></figure>

See <a href="#fig">the figure</a>.

<table><thead><tr><th>hx</th><th class="clear">hy</th></tr></thead>
<tbody><tr><th scope="row">rq</th><td>dq</td></tr></tbody></table>

::: two
Column text one.[^c] More column text.
:::

Last body paragraph.[^l]

[^h]: Heading note.
[^b]: Body note.
[^t]: Cell note.
[^c]: Column note.
"##;

/// Makes the first column of each Markdown table body a row head column.
const ROW_HEADS: &str =
    "function Table(t) for _, b in ipairs(t.bodies) do b.row_head_columns = 1 end return t end\n";

fn document() -> String {
    let mut text = String::from("---\ntitle: Combined\nlang: en\npdf-font:\n");
    for font in FONTS {
        text.push_str(&format!("- {font}\n"));
    }
    text.push_str("pdf-css: |\n");
    for line in CSS.lines().filter(|line| !line.trim().is_empty()) {
        text.push_str(&format!("  {line}\n"));
    }
    text.push_str("---\n");
    text.push_str(BODY);
    let paragraphs: Vec<String> = (1..=60)
        .map(|n| format!("Long note paragraph {n} with words that fill one line of the area."))
        .collect();
    text.push_str(&format!("[^l]: {}\n", paragraphs.join("\n\n    ")));
    text
}

/// A private work folder. `Drop` removes it.
struct Work(PathBuf);

impl Work {
    fn new() -> Work {
        let dir = std::env::temp_dir().join(format!("weavon-pdf-native-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the work folder is made");
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fixtures/fonts");
        for font in FONTS {
            std::fs::copy(fixtures.join(font), dir.join(font)).expect("the font is copied");
        }
        std::fs::write(dir.join("dot.png"), TINY_PNG).expect("the image is written");
        std::fs::write(dir.join("rows.lua"), ROW_HEADS).expect("the filter is written");
        std::fs::write(dir.join("doc.md"), document()).expect("the document is written");
        Work(dir)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(WEAVON)
            .args(args)
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .env_remove("WEAVON_CONFIG")
            .env_remove("XDG_DATA_HOME")
            .env("WEAVON_NO_SYSTEM_FONTS", "1")
            .output()
            .expect("weavon runs")
    }

    /// Converts `doc.md` with the `extra` arguments, and returns the PDF and
    /// the messages of `weavon`.
    fn pdf(&self, extra: &[&str]) -> (Vec<u8>, String) {
        let mut args = vec![
            "doc.md",
            "--toc",
            "--lua-filter",
            "rows.lua",
            "--pdf-engine=embedded",
            "-o",
            "out.pdf",
        ];
        args.extend_from_slice(extra);
        let out = self.run(&args);
        let messages = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.status.success(), "{messages}");
        let pdf = std::fs::read(self.0.join("out.pdf")).expect("the PDF is written");
        (pdf, messages)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One object of the file: its dictionary text and its decoded stream.
struct Object {
    dict: String,
    data: Vec<u8>,
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|at| at + from)
}

/// Reads each `N 0 obj` of the file. A compressed stream is inflated.
fn objects(pdf: &[u8]) -> BTreeMap<u32, Object> {
    let mut out = BTreeMap::new();
    let mut at = 0;
    while let Some(start) = find(pdf, b" 0 obj\n", at) {
        let digits = pdf[..start]
            .iter()
            .rev()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        let id: u32 = std::str::from_utf8(&pdf[start - digits..start])
            .expect("ASCII digits")
            .parse()
            .expect("an object number");
        let body = start + 7;
        let end = find(pdf, b"\nendobj", body).expect("the object ends");
        let stream = find(pdf, b"stream\n", body).filter(|&s| s < end);
        let Some(stream) = stream else {
            let dict = String::from_utf8_lossy(&pdf[body..end]).into_owned();
            out.insert(
                id,
                Object {
                    dict,
                    data: Vec::new(),
                },
            );
            at = end;
            continue;
        };
        let dict = String::from_utf8_lossy(&pdf[body..stream]).into_owned();
        let length: usize = dict
            .split("/Length ")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|number| number.parse().ok())
            .expect("a direct stream length");
        let raw = &pdf[stream + 7..stream + 7 + length];
        let data = if dict.contains("/FlateDecode") && !dict.contains("/Subtype /Image") {
            let mut data = Vec::new();
            flate2::read::ZlibDecoder::new(raw)
                .read_to_end(&mut data)
                .expect("valid zlib data");
            with_hex_codes(data)
        } else {
            raw.to_vec()
        };
        out.insert(id, Object { dict, data });
        at = stream + 7 + length;
    }
    out
}

/// The object numbers of each `N 0 R` after `key` in `dict`, up to the
/// first `]` or `>>`.
fn references(dict: &str, key: &str) -> Vec<u32> {
    let Some((_, rest)) = dict.split_once(key) else {
        return Vec::new();
    };
    let words: Vec<&str> = rest.split_whitespace().collect();
    let mut out = Vec::new();
    for window in words.windows(3) {
        if window[0].contains(']') || window[0].contains(">>") {
            break;
        }
        if window[2].starts_with('R')
            && let Ok(id) = window[0].trim_start_matches('[').parse()
        {
            out.push(id);
        }
    }
    out
}

/// One text show: the base font without its subset tag, the fill color and
/// the text.
#[derive(Debug)]
struct Shown {
    font: String,
    color: String,
    text: String,
}

/// The text shows and the fill colors of the rectangles of one page.
#[derive(Debug, Default)]
struct Page {
    shown: Vec<Shown>,
    fills: Vec<String>,
}

impl Page {
    fn text(&self) -> String {
        self.shown.iter().map(|shown| shown.text.as_str()).collect()
    }
}

struct Font {
    name: String,
    unicode: BTreeMap<u16, String>,
}

/// Reads the font resources by their resource name.
fn fonts(objects: &BTreeMap<u32, Object>) -> BTreeMap<String, Font> {
    let mut out = BTreeMap::new();
    for object in objects.values() {
        let Some((_, list)) = object.dict.split_once("/Font << ") else {
            continue;
        };
        let words: Vec<&str> = list.split_whitespace().collect();
        for entry in words.chunks(4) {
            let [resource, id, _, _] = entry else { break };
            let Some(font) = id.parse().ok().and_then(|id: u32| objects.get(&id)) else {
                continue;
            };
            let name = font
                .dict
                .split("/BaseFont /")
                .nth(1)
                .and_then(|rest| rest.split_whitespace().next())
                .map(|name| name.split_once('+').map_or(name, |(_, name)| name))
                .unwrap_or_default()
                .to_owned();
            let cmap = references(&font.dict, "/ToUnicode ")
                .first()
                .and_then(|id| objects.get(id))
                .map(|cmap| String::from_utf8_lossy(&cmap.data).into_owned())
                .unwrap_or_default();
            let mut unicode = BTreeMap::new();
            for line in cmap.lines() {
                let parts: Vec<&str> = line
                    .split(['<', '>'])
                    .filter(|p| !p.trim().is_empty())
                    .collect();
                if let [glyph, text] = parts[..]
                    && glyph.len() == 4
                    && let Ok(glyph) = u16::from_str_radix(glyph, 16)
                {
                    let units: Vec<u16> = text
                        .as_bytes()
                        .chunks(4)
                        .filter_map(|c| u16::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
                        .collect();
                    unicode.insert(glyph, String::from_utf16_lossy(&units));
                }
            }
            out.insert(
                resource.trim_start_matches('/').to_owned(),
                Font { name, unicode },
            );
        }
    }
    out
}

/// Reads the pages of the file in the order of the page tree.
fn pages(pdf: &[u8]) -> Vec<Page> {
    let objects = objects(pdf);
    let fonts = fonts(&objects);
    let tree = objects
        .values()
        .find(|object| object.dict.contains("/Type /Pages"))
        .expect("a page tree");
    references(&tree.dict, "/Kids ")
        .into_iter()
        .map(|id| {
            let page = &objects[&id];
            let mut out = Page::default();
            for content in references(&page.dict, "/Contents ") {
                read_content(
                    &String::from_utf8_lossy(&objects[&content].data),
                    &fonts,
                    &mut out,
                );
            }
            out
        })
        .collect()
}

fn read_content(content: &str, fonts: &BTreeMap<String, Font>, page: &mut Page) {
    let mut operands: Vec<&str> = Vec::new();
    let mut font: Option<&Font> = None;
    let mut color = String::new();
    for word in content.split_whitespace() {
        if !word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '\'') {
            operands.push(word);
            continue;
        }
        match word {
            "Tf" => {
                font = operands
                    .first()
                    .and_then(|name| fonts.get(name.trim_start_matches('/')))
            }
            "rg" => color = operands[operands.len().saturating_sub(3)..].join(" "),
            "f" => page.fills.push(color.clone()),
            "Tj" | "TJ" => {
                let font = font.expect("a font before the text");
                let mut text = String::new();
                for operand in &operands {
                    let hex = operand.trim_matches(['[', ']', '<', '>']);
                    for chunk in hex.as_bytes().chunks(4) {
                        let glyph = std::str::from_utf8(chunk)
                            .ok()
                            .and_then(|chunk| u16::from_str_radix(chunk, 16).ok());
                        if let Some(text_of) = glyph.and_then(|glyph| font.unicode.get(&glyph)) {
                            text.push_str(text_of);
                        }
                    }
                }
                page.shown.push(Shown {
                    font: font.name.clone(),
                    color: color.clone(),
                    text,
                });
            }
            _ => {}
        }
        operands.clear();
    }
}

/// The fonts that draw the character `c` anywhere in the document.
fn fonts_of(pages: &[Page], c: char) -> BTreeSet<String> {
    pages
        .iter()
        .flat_map(|page| &page.shown)
        .filter(|shown| shown.text.contains(c))
        .map(|shown| shown.font.clone())
        .collect()
}

/// The last page that holds `text`, so a table of contents entry does not
/// count as the heading.
fn page_of(pages: &[Page], text: &str) -> usize {
    pages
        .iter()
        .rposition(|page| page.text().contains(text))
        .unwrap_or_else(|| panic!("no page holds {text:?}"))
}

/// The colors of the text shows that hold `text`.
fn colors_of(pages: &[Page], text: &str) -> Vec<String> {
    pages
        .iter()
        .flat_map(|page| &page.shown)
        .filter(|shown| shown.text == text)
        .map(|shown| shown.color.clone())
        .collect()
}

fn inflated(pdf: &[u8]) -> String {
    objects(pdf)
        .values()
        .map(|object| {
            format!(
                "{}\n{}\n",
                object.dict,
                String::from_utf8_lossy(&object.data)
            )
        })
        .collect()
}

const HEADER_INK: &str = "0.2 0 0";
const CELL_INK: &str = "0 0.2 0";
const HEADER_FILL: &str = "1 0.93 0.8";
const DEFAULT_HEADER_FILL: &str = "0.92 0.94 0.97";

#[test]
fn a_native_document_uses_each_new_pdf_feature_together() {
    let work = Work::new();
    let (pdf, messages) = work.pdf(&["--pdf-check"]);
    assert!(!messages.contains("W_"), "{messages}");
    assert!(
        messages.contains("PASS (") && !messages.contains("FAIL"),
        "{messages}"
    );
    let pages = pages(&pdf);
    let file = inflated(&pdf);

    assert!(
        pages[0].text().contains("Contents"),
        "{:?}",
        pages[0].text()
    );
    let headings: usize = pages
        .iter()
        .map(|page| page.text().matches("Intro heading").count())
        .sum();
    assert_eq!(headings, 2, "the contents entry and the heading");

    for (c, family) in [
        ('中', "WeavonTestCJK-Regular"),
        ('→', "Cousine-Regular"),
        ('x', "WeavonTestSerif-Regular"),
    ] {
        let fonts = fonts_of(&pages, c);
        assert!(
            !fonts.is_empty() && fonts.iter().all(|font| font.starts_with(family)),
            "{c}: {fonts:?}"
        );
    }

    let code: Vec<&Shown> = pages
        .iter()
        .flat_map(|page| &page.shown)
        .filter(|shown| shown.color == "0.67 0.13 0")
        .collect();
    let code_text: String = code.iter().map(|shown| shown.text.as_str()).collect();
    assert_eq!(code_text.replace(' ', ""), "code中→", "{code:?}");
    assert!(
        code.iter().all(|shown| {
            let cjk = shown.text.chars().all(|c| " c中".contains(c));
            let mono = shown.text.chars().all(|c| " ode→".contains(c));
            (cjk && shown.font == "WeavonTestCJK-Regular")
                || (mono && shown.font.starts_with("Cousine"))
        }),
        "{code:?}"
    );
    assert!(
        pages
            .iter()
            .any(|page| page.fills.iter().any(|fill| fill == "0.93 0.93 1"))
    );

    for (cell, ink) in [
        ("kq", HEADER_INK),
        ("rq", HEADER_INK),
        ("hy", HEADER_INK),
        ("vq", CELL_INK),
        ("dq", CELL_INK),
    ] {
        assert_eq!(colors_of(&pages, cell), [ink], "{cell}");
    }
    let fills: Vec<&String> = pages.iter().flat_map(|page| &page.fills).collect();
    let header_fills = fills.iter().filter(|fill| **fill == HEADER_FILL).count();
    assert_eq!(
        header_fills, 5,
        "Key, Value, kq, hx and rq but not hy: {fills:?}"
    );
    assert!(
        !fills.iter().any(|fill| *fill == DEFAULT_HEADER_FILL),
        "{fills:?}"
    );
    assert_eq!(file.matches("/S /TH").count(), 6, "the 6 header cells");
    assert_eq!(file.matches("/Scope /Row").count(), 2, "kq and rq");

    for text in ["Figure caption", "the figure"] {
        assert!(
            pages.iter().any(|page| page.text().contains(text)),
            "{text}"
        );
    }
    assert!(file.contains("/Subtype /Image"));

    for (call, note) in [
        ("Intro heading", "Heading note."),
        ("Body xx", "Body note."),
        ("kq", "Cell note."),
        ("Column text one.", "Column note."),
        ("Last body paragraph.", "Long note paragraph 1 "),
    ] {
        assert_eq!(page_of(&pages, call), page_of(&pages, note), "{note}");
    }
    let long_end = page_of(&pages, "Long note paragraph 60 ");
    assert!(
        long_end > page_of(&pages, "Last body paragraph."),
        "the long note continues"
    );
    assert!(!pages.iter().any(|page| page.text().contains("Notes")));

    let audit = work.run(&[
        "audit",
        "-t",
        "pdf",
        "doc.md",
        "--format",
        "json",
        "--fail-on",
        "never",
    ]);
    assert!(
        audit.status.success(),
        "{}",
        String::from_utf8_lossy(&audit.stderr)
    );
    let report: Value = serde_json::from_slice(&audit.stdout).expect("the report is JSON");
    assert_eq!(report["summary"]["events"], 0, "{report}");

    let (pdf, messages) = work.pdf(&["-V", "endnotes"]);
    assert!(!messages.contains("W_"), "{messages}");
    let text: String = self::pages(&pdf).iter().map(Page::text).collect();
    let at = |needle: &str| {
        text.find(needle)
            .unwrap_or_else(|| panic!("{needle} in {text}"))
    };
    assert!(at("Last body paragraph.") < at("Notes"), "{text}");
    assert!(at("Notes") < at("Heading note."), "{text}");
}

#[test]
fn a_workbook_has_the_printed_pages_of_each_sheet() {
    let book = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/fixtures/reader-baseline/xlsx-sheet-order.xlsx");
    let pages_with = |options: &[&str]| {
        let output = Command::new(WEAVON)
            .arg(&book)
            .args(["-t", "pdf", "-o", "-"])
            .args(options)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stderr), "");
        pages(&output.stdout).len()
    };
    assert_eq!(pages_with(&[]), 2);
    assert_eq!(pages_with(&["-V", "papersize=a4"]), 1);
}

#[test]
fn embedded_pdf_idiomatic_highlighting_keeps_custom_syntax_definition() {
    let dir = std::env::temp_dir().join(format!("weavon-pdf-idiomatic-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir is created");
    let tiny_xml = concat!(
        r#"<language name="TinyLang" extensions="*.tinylang"><highlighting>"#,
        r#"<list name="kw"><item>magicword</item></list>"#,
        r#"<contexts><context name="Normal" attribute="Normal Text">"#,
        r#"<keyword attribute="Keyword" String="kw"/>"#,
        r#"</context></contexts>"#,
        r#"<itemDatas><itemData name="Normal Text" defStyleNum="dsNormal"/>"#,
        r#"<itemData name="Keyword" defStyleNum="dsKeyword"/></itemDatas>"#,
        r#"</highlighting></language>"#,
    );
    std::fs::write(dir.join("tiny.xml"), tiny_xml).unwrap();
    std::fs::write(
        dir.join("two.md"),
        "```python\nimport os\n```\n\n```tinylang\nmagicword x\n```\n",
    )
    .unwrap();

    let render_pdf = |mode: &str| {
        let out = dir.join(format!("out-{mode}.pdf"));
        let run = Command::new(WEAVON)
            .current_dir(&dir)
            .env("SOURCE_DATE_EPOCH", "1700000000")
            .env_remove("WEAVON_COMPAT")
            .args([
                "two.md",
                &format!("--syntax-highlighting={mode}"),
                "--syntax-definition",
                "tiny.xml",
                "-o",
            ])
            .arg(&out)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        std::fs::read(&out).unwrap()
    };

    let pdf_default = render_pdf("default");
    let pdf_idiomatic = render_pdf("idiomatic");
    let pdf_none = render_pdf("none");
    assert!(
        pdf_idiomatic == pdf_default,
        "embedded PDF with --syntax-highlighting=idiomatic must keep custom syntax definition (idiomatic={} bytes, default={} bytes)",
        pdf_idiomatic.len(),
        pdf_default.len()
    );
    assert!(
        pdf_idiomatic != pdf_none,
        "embedded PDF with --syntax-highlighting=idiomatic must highlight custom language"
    );

    let context_run = |mode: &str| {
        let run = Command::new(WEAVON)
            .current_dir(&dir)
            .env_remove("WEAVON_COMPAT")
            .args([
                "two.md",
                "-t",
                "context",
                &format!("--syntax-highlighting={mode}"),
                "--syntax-definition",
                "tiny.xml",
            ])
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "context {mode}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        String::from_utf8(run.stdout).unwrap()
    };
    assert!(
        context_run("default").contains("KeywordTok"),
        "ConTeXt default highlighting must still use custom syntax definition"
    );
    assert!(
        !context_run("idiomatic").contains("KeywordTok"),
        "ConTeXt idiomatic highlighting must stay free of skylighting KeywordTok"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
