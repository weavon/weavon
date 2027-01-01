//! CSS `font-family` lists as ordered fallback chains, with installed
//! synthetic faces in an in-memory host (issue #192).

use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use weavon_ast::{
    Alignment, Attr, Caption, Cell, ColSpec, ColWidth, Format, Row, Table, TableBody, TableFoot,
    TableHead, Target,
};
use weavon_core::{Host, MediaItem, PathKind, PathTimes, Text};

use super::*;

/// The directory where the host keeps installed fonts.
const FONT_DIR: &str = if cfg!(target_os = "windows") {
    "C:/Windows/Fonts"
} else if cfg!(target_os = "macos") {
    "/Library/Fonts"
} else {
    "/usr/share/fonts"
};

/// The symbols and the Han text of the report in issue #192.
const SYMBOLS: [char; 5] = ['⇌', '⁞', '⁶', '⁺', '⁻'];
const REPORT: &str = "⇌ ⁞ ⁶ ⁺ ⁻ 测试";

/// A host with installed fonts that counts the reads of font files.
struct CountingHost {
    inner: PureHost,
    font_reads: Arc<AtomicUsize>,
}

impl CountingHost {
    fn count(&self, path: &str) {
        if path.starts_with(FONT_DIR) {
            self.font_reads.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl Host for CountingHost {
    fn is_sandboxed(&self) -> bool {
        self.inner.is_sandboxed()
    }

    fn read_file(&mut self, path: &str) -> io::Result<Vec<u8>> {
        self.count(path);
        self.inner.read_file(path)
    }

    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        self.count(path);
        self.inner.read_file_limited(path, max_bytes)
    }

    fn read_font(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        self.count(path);
        self.inner.read_font(path, max_bytes)
    }

    fn read_regular_file(&mut self, path: &str, max_bytes: Option<usize>) -> io::Result<Vec<u8>> {
        self.count(path);
        self.inner.read_regular_file(path, max_bytes)
    }

    fn file_exists(&mut self, path: &str) -> bool {
        self.inner.file_exists(path)
    }

    fn write_file(&mut self, path: &str, contents: &[u8]) -> io::Result<()> {
        self.inner.write_file(path, contents)
    }

    fn environment_variable(&mut self, name: &str) -> Option<Text> {
        self.inner.environment_variable(name)
    }

    fn list_directory(&mut self, path: &str) -> io::Result<Vec<Text>> {
        self.inner.list_directory(path)
    }

    fn create_directory(&mut self, path: &str, parents: bool) -> io::Result<()> {
        self.inner.create_directory(path, parents)
    }

    fn remove_file(&mut self, path: &str) -> io::Result<()> {
        self.inner.remove_file(path)
    }

    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        self.inner.rename(from, to)
    }

    fn path_kind(&mut self, path: &str, follow_links: bool) -> io::Result<PathKind> {
        self.inner.path_kind(path, follow_links)
    }

    fn path_times(&mut self, path: &str) -> io::Result<PathTimes> {
        self.inner.path_times(path)
    }
}

/// One installed synthetic face.
pub(super) fn face(
    chars: &str,
    family: &str,
    ps_name: &str,
    weight: u16,
    italic: bool,
    advance: u16,
) -> Font {
    let chars: Vec<char> = chars.chars().collect();
    Font {
        file: format!("{ps_name}.ttf"),
        bytes: build_ttf(&TtfSpec {
            chars: &chars,
            family,
            ps_name,
            weight,
            italic,
            serif: Some(false),
            x_height: 500,
            glyph_top: 700,
            advance,
        }),
    }
}

pub(super) struct Font {
    file: String,
    bytes: Vec<u8>,
}

/// A face with the printable ASCII characters and the given extra text.
pub(super) fn text_face(extra: &str, family: &str, ps_name: &str, advance: u16) -> Font {
    let ascii: String = ascii_only_chars().into_iter().collect();
    face(
        &format!("{ascii}{extra}"),
        family,
        ps_name,
        400,
        false,
        advance,
    )
}

fn han() -> Font {
    face(
        "测试AV",
        "Weavon Han",
        "WeavonHan-Regular",
        400,
        false,
        1000,
    )
}

fn symbol() -> Font {
    face(
        "⇌⁞⁶⁺⁻AV",
        "Weavon Symbol",
        "WeavonSymbol-Regular",
        400,
        false,
        700,
    )
}

pub(super) struct Run {
    pub(super) context: Context,
    font_reads: Arc<AtomicUsize>,
}

pub(super) fn run(fonts: &[&Font], sandboxed: bool, environment: &[(&str, &str)]) -> Run {
    let mut inner = PureHost {
        sandboxed,
        ..PureHost::default()
    };
    if cfg!(target_os = "windows") {
        inner
            .environment
            .insert("WINDIR".into(), "C:/Windows".into());
    }
    for (name, value) in environment {
        inner.environment.insert((*name).into(), (*value).into());
    }
    for font in fonts {
        inner.files.insert(
            format!("{FONT_DIR}/{}", font.file).into(),
            font.bytes.clone(),
        );
    }
    let font_reads = Arc::new(AtomicUsize::new(0));
    let host = CountingHost {
        inner,
        font_reads: Arc::clone(&font_reads),
    };
    let mut context = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    context.set_source_date_epoch(Some(1_700_000_000));
    Run {
        context,
        font_reads,
    }
}

fn styled_doc(css: &str, blocks: Vec<Block>) -> Pandoc {
    let mut meta = OrderedMap::new();
    meta.insert("pdf-css".into(), MetaValue::MetaString(css.into()));
    Pandoc {
        meta: Meta(meta),
        blocks,
    }
}

pub(super) fn para(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

pub(super) fn render(doc: &Pandoc, run: &mut Run) -> Vec<u8> {
    write_embedded_pdf(doc, &EmbeddedPdfOptions::default(), &mut run.context).unwrap()
}

pub(super) fn glyph_warnings(context: &Context) -> Vec<String> {
    context
        .diagnostics()
        .iter()
        .filter(|d| d.code == "W_PDF_GLYPH_MISSING")
        .map(|d| d.message.clone())
        .collect()
}

/// Returns the file with each compressed stream in decompressed form.
pub(super) fn inflated(pdf: &[u8]) -> String {
    let mut out = String::new();
    let mut pos = 0usize;
    while let Some(rel) = find_subslice(&pdf[pos..], b"stream\n") {
        let start = pos + rel + 7;
        let Some(end_rel) = find_subslice(&pdf[start..], b"\nendstream") else {
            break;
        };
        out.push_str(&String::from_utf8_lossy(&pdf[pos..start]));
        let raw = &pdf[start..start + end_rel];
        let mut decoded = Vec::new();
        if ZlibDecoder::new(raw).read_to_end(&mut decoded).is_ok() {
            out.push_str(&String::from_utf8_lossy(&with_hex_codes(decoded)));
        } else {
            out.push_str(&String::from_utf8_lossy(raw));
        }
        out.push_str("\nendstream");
        pos = start + end_rel + 10;
    }
    out.push_str(&String::from_utf8_lossy(&pdf[pos..]));
    out
}

fn object_body<'a>(file: &'a str, id: &str) -> Option<&'a str> {
    let start = file.find(&format!("\n{id} 0 obj\n"))? + id.len() + 8;
    let end = file[start..].find("\nendobj")? + start;
    Some(&file[start..end])
}

/// The PostScript name without the subset tag and the `/ToUnicode` map of
/// each font resource name.
fn font_resources(file: &str) -> BTreeMap<String, (String, BTreeMap<u16, String>)> {
    let mut out = BTreeMap::new();
    let mut from = 0;
    while let Some(at) = file[from..].find("/Font <<") {
        let start = from + at + 8;
        let end = file[start..]
            .find(">>")
            .map_or(file.len(), |end| start + end);
        from = end;
        let entries: Vec<&str> = file[start..end].split_whitespace().collect();
        for entry in entries.chunks(4) {
            let [name, id, _, _] = entry else { continue };
            let Some(font) = object_body(file, id) else {
                continue;
            };
            let base = font
                .split("/BaseFont /")
                .nth(1)
                .and_then(|rest| rest.split_whitespace().next())
                .unwrap_or("");
            let base = base.split_once('+').map_or(base, |(_, name)| name);
            let mut map = BTreeMap::new();
            if let Some(cmap) = font
                .split("/ToUnicode ")
                .nth(1)
                .and_then(|rest| rest.split_whitespace().next())
                .and_then(|cmap| object_body(file, cmap))
            {
                for line in cmap.lines() {
                    let parts: Vec<&str> = line
                        .split(['<', '>'])
                        .filter(|p| !p.trim().is_empty())
                        .collect();
                    if let [glyph, unicode] = parts[..]
                        && glyph.len() == 4
                        && let Ok(glyph) = u16::from_str_radix(glyph, 16)
                    {
                        let units: Vec<u16> = unicode
                            .as_bytes()
                            .chunks(4)
                            .filter_map(|c| {
                                u16::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()
                            })
                            .collect();
                        map.insert(glyph, String::from_utf16_lossy(&units));
                    }
                }
            }
            out.insert(
                name.trim_start_matches('/').to_owned(),
                (base.to_owned(), map),
            );
        }
    }
    out
}

/// One shown glyph string. It has the PostScript name of its font, its text
/// and the stroke flag of the text state.
#[derive(Debug)]
pub(super) struct Shown {
    font: String,
    text: String,
    stroked: bool,
}

/// Each glyph string that the page content shows, in content order. A
/// dictionary operand such as `/ActualText` is not a glyph string.
pub(super) fn shown(pdf: &[u8]) -> Vec<Shown> {
    let file = inflated(pdf);
    let fonts = font_resources(&file);
    let mut out = Vec::new();
    for stream in file.split("stream\n").skip(1) {
        let stream = stream.split("\nendstream").next().unwrap_or("");
        if !stream.contains("BT ") {
            continue;
        }
        let mut current: Option<&(String, BTreeMap<u16, String>)> = None;
        let mut stroked = false;
        let (mut before, mut previous) = ("", "");
        let mut depth = 0usize;
        for token in stream.split_whitespace() {
            match token {
                "<<" => depth += 1,
                ">>" => depth = depth.saturating_sub(1),
                "Tf" => current = fonts.get(before.trim_start_matches('/')),
                "Tr" => stroked = previous == "2",
                "Q" => stroked = false,
                _ => {}
            }
            let glyphs = token.trim_start_matches('[').trim_end_matches(']');
            if depth == 0
                && glyphs.starts_with('<')
                && glyphs.ends_with('>')
                && glyphs.len() > 2
                && let Some((font, map)) = current
            {
                let hex = &glyphs[1..glyphs.len() - 1];
                let text: String = hex
                    .as_bytes()
                    .chunks(4)
                    .filter_map(|c| u16::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
                    .map(|glyph| map.get(&glyph).map_or("\u{FFFD}", String::as_str))
                    .collect();
                out.push(Shown {
                    font: font.clone(),
                    text,
                    stroked,
                });
            }
            (before, previous) = (previous, token);
        }
    }
    out
}

/// The PostScript name of the font of each shown character `c`.
fn fonts_of(shown: &[Shown], c: char) -> Vec<String> {
    let mut fonts: Vec<String> = shown
        .iter()
        .filter(|run| run.text.contains(c))
        .map(|run| run.font.clone())
        .collect();
    fonts.dedup();
    fonts
}

pub(super) fn assert_drawn_by(shown: &[Shown], c: char, font: &str) {
    let fonts = fonts_of(shown, c);
    assert!(
        !fonts.is_empty() && fonts.iter().all(|f| f == font),
        "U+{:04X} drawn by {fonts:?}, expected {font}: {shown:?}",
        u32::from(c)
    );
}

#[test]
fn each_symbol_takes_the_next_family_of_the_list() {
    let (han, symbol) = (han(), symbol());
    let mut run = run(&[&han, &symbol], false, &[]);
    let css = "body, p { font-family: \"Weavon Han\", \"Weavon Symbol\", sans-serif; }";
    let pdf = render(&styled_doc(css, vec![para(REPORT)]), &mut run);
    assert_eq!(glyph_warnings(&run.context), Vec::<String>::new());
    let shown = shown(&pdf);
    for c in SYMBOLS {
        assert_drawn_by(&shown, c, "WeavonSymbol-Regular");
    }
    assert_drawn_by(&shown, '测', "WeavonHan-Regular");
    assert_drawn_by(&shown, '试', "WeavonHan-Regular");
    let words = extract_pdf_text(&pdf);
    for c in REPORT.chars().filter(|c| !c.is_whitespace()) {
        assert!(words.contains(c), "U+{:04X} in {words}", u32::from(c));
    }
}

#[test]
fn a_list_with_the_symbol_family_alone_takes_han_from_the_installed_fonts() {
    let (han, symbol) = (han(), symbol());
    let mut run = run(&[&han, &symbol], false, &[]);
    let css = "p { font-family: \"Weavon Symbol\"; }";
    let pdf = render(&styled_doc(css, vec![para(REPORT)]), &mut run);
    assert_eq!(glyph_warnings(&run.context), Vec::<String>::new());
    let shown = shown(&pdf);
    for c in SYMBOLS {
        assert_drawn_by(&shown, c, "WeavonSymbol-Regular");
    }
    assert_drawn_by(&shown, '测', "WeavonHan-Regular");
}

#[test]
fn symbols_outside_the_list_take_the_ordinary_fallback_after_it() {
    let han = han();
    let other = face(
        "⇌⁞⁶⁺⁻",
        "Weavon Fallback",
        "WeavonFallback-Regular",
        400,
        false,
        650,
    );
    let mut run = run(&[&han, &other], false, &[]);
    let css = "p { font-family: \"Weavon Han\", sans-serif; }";
    let pdf = render(&styled_doc(css, vec![para(REPORT)]), &mut run);
    assert_eq!(glyph_warnings(&run.context), Vec::<String>::new());
    let shown = shown(&pdf);
    for c in SYMBOLS {
        assert_drawn_by(&shown, c, "WeavonFallback-Regular");
    }
    assert_drawn_by(&shown, '测', "WeavonHan-Regular");
}

#[test]
fn the_order_of_the_list_selects_the_face_of_a_shared_character() {
    let (han, symbol) = (han(), symbol());
    let other = face("⇌", "Weavon Other", "WeavonOther-Regular", 400, false, 900);
    let mut run = run(&[&han, &symbol, &other], false, &[]);
    let lists = [
        ("\"Weavon Symbol\", \"Weavon Han\"", 'q'),
        ("\"Weavon Han\", \"Weavon Symbol\"", 'r'),
        ("\"Weavon Han\", \"Weavon Other\"", 's'),
        ("\"No Such Face\", \"Weavon Han\", \"Weavon Han\"", 't'),
    ];
    let spans = lists
        .into_iter()
        .map(|(list, marker)| {
            Block::Para(vec![Inline::span(
                Attr::new(
                    "",
                    vec![],
                    vec![("style".into(), format!("font-family: {list}").into())],
                ),
                vec![Inline::Str(format!("A⇌{marker}").into())],
            )])
        })
        .collect();
    let pdf = render(&styled_doc("", spans), &mut run);
    assert_eq!(glyph_warnings(&run.context), Vec::<String>::new());
    let drawn: Vec<(char, String)> = shown(&pdf)
        .into_iter()
        .flat_map(|run| {
            let font = run.font;
            run.text
                .chars()
                .map(move |c| (c, font.clone()))
                .collect::<Vec<_>>()
        })
        .collect();
    let first = |needle: char, marker: char| -> String {
        let at = drawn
            .iter()
            .position(|(c, _)| *c == marker)
            .unwrap_or_else(|| panic!("{marker} in {drawn:?}"));
        drawn[..at]
            .iter()
            .rev()
            .find(|(c, _)| *c == needle)
            .map(|(_, font)| font.clone())
            .unwrap_or_else(|| panic!("{needle} before {marker} in {drawn:?}"))
    };
    assert_eq!(first('A', 'q'), "WeavonSymbol-Regular");
    assert_eq!(first('A', 'r'), "WeavonHan-Regular");
    assert_eq!(first('⇌', 'r'), "WeavonSymbol-Regular");
    assert_eq!(first('⇌', 's'), "WeavonOther-Regular");
    assert_eq!(first('A', 't'), "WeavonHan-Regular");
}

#[test]
fn a_family_without_a_question_mark_shows_the_core_question_mark() {
    let han = han();
    let mut run = run(&[&han], true, &[]);
    run.context.set_allow_missing_pdf_glyphs(true);
    let css = "p { font-family: \"Weavon Han\"; }";
    let explicit = format!("{FONT_DIR}/{}", han.file);
    let mut doc = styled_doc(css, vec![para("测 ⇎ 试 ⇎")]);
    doc.meta
        .0
        .insert("pdf-font".into(), MetaValue::MetaString(explicit.into()));
    let pdf = render(&doc, &mut run);
    let warnings = glyph_warnings(&run.context);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("1 distinct") && warnings[0].contains("U+21CE"),
        "{}",
        warnings[0]
    );
    let shown = shown(&pdf);
    assert_eq!(
        shown.iter().filter(|run| run.text.contains('?')).count(),
        2,
        "{shown:?}"
    );
    assert_drawn_by(&shown, '?', "Arimo-Regular");
    assert_no_notdef_in_streams(&pdf, "question mark");
}

#[test]
fn real_bold_and_italic_faces_replace_synthetic_styles() {
    let ascii: String = ascii_only_chars().into_iter().collect();
    let styles = [
        ("WeavonStyled-Regular", 400, false, 500),
        ("WeavonStyled-Bold", 700, false, 600),
        ("WeavonStyled-Italic", 400, true, 550),
        ("WeavonStyled-BoldItalic", 700, true, 650),
    ];
    let faces: Vec<Font> = styles
        .iter()
        .map(|&(ps, weight, italic, advance)| {
            face(&ascii, "Weavon Styled", ps, weight, italic, advance)
        })
        .collect();
    let refs: Vec<&Font> = faces.iter().collect();
    let mut run = run(&refs, false, &[]);
    let css = "body { font-family: \"Weavon Styled\", sans-serif; }";
    let doc = styled_doc(
        css,
        vec![Block::Para(vec![
            Inline::Str("Plain".into()),
            Inline::Space,
            Inline::Strong(vec![Inline::Str("Heavy".into())]),
            Inline::Space,
            Inline::Emph(vec![Inline::Str("Slant".into())]),
            Inline::Space,
            Inline::Strong(vec![Inline::Emph(vec![Inline::Str("Both".into())])]),
        ])],
    );
    let pdf = render(&doc, &mut run);
    assert!(
        run.context.diagnostics().is_empty(),
        "{:?}",
        run.context.diagnostics()
    );
    let shown = shown(&pdf);
    for (word, ps) in [
        ("Plain", "WeavonStyled-Regular"),
        ("Heavy", "WeavonStyled-Bold"),
        ("Slant", "WeavonStyled-Italic"),
        ("Both", "WeavonStyled-BoldItalic"),
    ] {
        let run = shown
            .iter()
            .find(|run| run.text.trim() == word)
            .unwrap_or_else(|| panic!("{word} in {shown:?}"));
        assert_eq!(run.font, ps, "{word}");
        assert!(!run.stroked, "{word} has a synthetic bold stroke");
    }
    let content = page_content_streams(&pdf).join("\n");
    assert!(
        !content.contains("1 0 0.21 1 "),
        "a real italic face has no synthetic skew: {content}"
    );
}

#[test]
fn a_family_without_a_bold_face_gets_a_synthetic_bold() {
    let regular = text_face("", "Weavon Plain", "WeavonPlain-Regular", 500);
    let mut run = run(&[&regular], false, &[]);
    let css = "body { font-family: \"Weavon Plain\"; }";
    let doc = styled_doc(
        css,
        vec![Block::Para(vec![
            Inline::Strong(vec![Inline::Str("Heavy".into())]),
            Inline::Space,
            Inline::Emph(vec![Inline::Str("Slant".into())]),
        ])],
    );
    let pdf = render(&doc, &mut run);
    let shown = shown(&pdf);
    let heavy = shown.iter().find(|run| run.text.trim() == "Heavy").unwrap();
    assert_eq!(heavy.font, "WeavonPlain-Regular-Bold");
    assert!(heavy.stroked, "{shown:?}");
    let content = page_content_streams(&pdf).join("\n");
    assert!(content.contains("1 0 0.21 1 "), "synthetic skew: {content}");
}

#[test]
fn a_link_area_has_the_width_of_the_selected_face() {
    let wide = face("AV", "Weavon Wide", "WeavonWide-Regular", 400, false, 1000);
    let mut run = run(&[&wide], false, &[]);
    let css = "body { font-family: \"Weavon Wide\", sans-serif; font-size: 10pt; }";
    let doc = styled_doc(
        css,
        vec![Block::Para(vec![Inline::link(
            Attr::default(),
            vec![Inline::Str("AVAV".into())],
            Target::new("https://example.org", ""),
        )])],
    );
    let pdf = render(&doc, &mut run);
    let file = inflated(&pdf);
    let rect = file
        .split("/Subtype /Link")
        .nth(1)
        .and_then(|rest| rest.split("/Rect [").nth(1))
        .and_then(|rest| rest.split(']').next())
        .unwrap_or_else(|| panic!("link rectangle in {file}"));
    let numbers: Vec<f64> = rect
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect();
    let width = numbers[2] - numbers[0];
    assert!((width - 40.0).abs() < 1.0, "link width {width}");
}

fn emoji_face() -> Font {
    face(
        "⚠✅💡👍🏽👩💻☺😀",
        "Weavon Emoji",
        "WeavonEmoji-Regular",
        400,
        false,
        1000,
    )
}

const EMOJI: &str = "⚠ ✅ 💡 👍🏽 👩\u{200D}💻 ☺\u{FE0E}";

#[test]
fn the_emoji_generic_and_a_named_emoji_face_draw_each_pictograph() {
    let text = text_face("", "Weavon Text", "WeavonText-Regular", 500);
    let emoji = emoji_face();
    for css in [
        "p { font-family: \"Weavon Text\", emoji; }",
        "p { font-family: \"Weavon Text\", \"Weavon Emoji\"; }",
    ] {
        let mut run = run(&[&text, &emoji], false, &[]);
        let body = format!("Ok {EMOJI} e\u{301}");
        let pdf = render(&styled_doc(css, vec![para(&body)]), &mut run);
        assert_eq!(glyph_warnings(&run.context), Vec::<String>::new(), "{css}");
        let shown = shown(&pdf);
        for c in ['⚠', '✅', '💡', '👍', '🏽', '👩', '💻', '☺'] {
            assert_drawn_by(&shown, c, "WeavonEmoji-Regular");
        }
        assert_drawn_by(&shown, 'O', "WeavonText-Regular");
        let words = extract_pdf_text(&pdf);
        for c in ['💡', '👍', '🏽', '👩', '💻', 'é'] {
            assert!(
                words.contains(c),
                "{css}: U+{:04X} in {words}",
                u32::from(c)
            );
        }
    }
}

/// A copy of a synthetic face whose outlines are only bitmaps. The `glyf`
/// table becomes a `CBDT` table.
fn bitmap_only(font: &Font) -> Font {
    let mut bytes = font.bytes.clone();
    let tables = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    for k in 0..tables {
        let at = 12 + 16 * k;
        if &bytes[at..at + 4] == b"glyf" {
            bytes[at..at + 4].copy_from_slice(b"CBDT");
        }
    }
    Font {
        file: format!("Bitmap{}", font.file),
        bytes,
    }
}

#[test]
fn a_bitmap_only_face_never_covers_a_glyph() {
    let text = text_face("", "Weavon Text", "WeavonText-Regular", 500);
    let bitmap = bitmap_only(&emoji_face());
    let mut run = run(&[&text, &bitmap], false, &[]);
    run.context.set_allow_missing_pdf_glyphs(true);
    let css = "p { font-family: \"Weavon Text\", \"Weavon Emoji\", emoji; }";
    let pdf = render(
        &styled_doc(css, vec![para(&format!("{EMOJI} 💡"))]),
        &mut run,
    );
    let file = String::from_utf8_lossy(&pdf);
    assert!(!file.contains("WeavonEmoji"), "no bitmap face embeds");
    let warnings = glyph_warnings(&run.context);
    let all = warnings.join("\n");
    assert_eq!(all.matches("U+1F4A1").count(), 1, "{all}");
    assert!(!all.contains("U+200D") && !all.contains("U+FE0E"), "{all}");
    assert_no_notdef_in_streams(&pdf, "bitmap only");
}

#[test]
fn sandbox_and_disabled_system_fonts_read_no_named_family() {
    let (han, symbol) = (han(), symbol());
    let css = "p { font-family: \"Weavon Han\", \"Weavon Symbol\", sans-serif; }";
    for (sandboxed, environment) in [
        (true, &[][..]),
        (false, &[("WEAVON_NO_SYSTEM_FONTS", "1")][..]),
    ] {
        let mut run = run(&[&han, &symbol], sandboxed, environment);
        run.context.set_allow_missing_pdf_glyphs(true);
        let pdf = render(&styled_doc(css, vec![para(REPORT)]), &mut run);
        assert_eq!(run.font_reads.load(Ordering::Relaxed), 0);
        let file = String::from_utf8_lossy(&pdf);
        assert!(!file.contains("WeavonHan") && !file.contains("WeavonSymbol"));
        let warnings = glyph_warnings(&run.context).join("\n");
        assert!(warnings.contains("U+21CC"), "{warnings}");
    }
}

/// The same paragraph in each kind of block that has its own font path.
fn mixed_blocks(text: &str) -> Vec<Block> {
    let row = |s: &str| Row {
        attr: Attr::default(),
        cells: vec![Cell {
            attr: Attr::default(),
            align: Alignment::AlignDefault,
            row_span: 1,
            col_span: 1,
            content: vec![Block::Plain(vec![Inline::Str(s.into())])],
        }],
    };
    vec![
        Block::header(1, Attr::default(), vec![Inline::Str(text.into())]),
        Block::Para(vec![
            Inline::span(
                Attr::new(
                    "",
                    vec![],
                    vec![(
                        "style".into(),
                        "font-family: \"Weavon Han\", \"Weavon Symbol\"".into(),
                    )],
                ),
                vec![Inline::Str(text.into())],
            ),
            Inline::Note(vec![para(text)]),
        ]),
        Block::Table(Box::new(Table {
            attr: Attr::default(),
            caption: Caption::default(),
            col_specs: vec![ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            }]
            .into(),
            head: TableHead {
                attr: Attr::default(),
                rows: vec![row(text)],
            },
            bodies: vec![TableBody {
                attr: Attr::default(),
                row_head_columns: 0,
                head: vec![],
                body: vec![row(text)],
            }],
            foot: TableFoot::default(),
        })),
        Block::Para(vec![Inline::image(
            Attr::default(),
            vec![Inline::Str(text.into())],
            Target::new("missing.png", ""),
        )]),
        Block::RawBlock(Box::new((
            Format::new("html"),
            format!("<p>{text}</p>").into(),
        ))),
    ]
}

#[test]
fn headings_spans_notes_tables_margins_and_image_labels_share_the_list() {
    let (han, symbol) = (han(), symbol());
    let mut run = run(&[&han, &symbol], false, &[]);
    let css = "body, p, h1 { font-family: \"Weavon Han\", \"Weavon Symbol\", sans-serif; } \
               @page { @top-center { content: \"⇌ 测\"; font-family: \"Weavon Han\", \"Weavon Symbol\"; } }";
    let pdf = render(&styled_doc(css, mixed_blocks("⇌ 测")), &mut run);
    assert_eq!(glyph_warnings(&run.context), Vec::<String>::new());
    let shown = shown(&pdf);
    for (c, face) in [('⇌', "WeavonSymbol-Regular"), ('测', "WeavonHan-Regular")] {
        let fonts = fonts_of(&shown, c);
        assert!(
            !fonts.is_empty() && fonts.iter().all(|font| font.starts_with(face)),
            "{c} drawn by {fonts:?}"
        );
    }
    let drawn = shown.iter().filter(|run| run.text.contains('⇌')).count();
    assert!(
        drawn >= 6,
        "heading, span, note, two cells and margin: {shown:?}"
    );
}

#[test]
fn the_code_rule_and_the_cell_rules_take_each_family_of_the_list() {
    let (han, symbol) = (han(), symbol());
    let mut run = run(&[&han, &symbol], false, &[]);
    let list = "font-family: \"Weavon Symbol\", \"Weavon Han\";";
    let css = format!("code {{ {list} }} tr {{ {list} }} td.c {{ {list} }}");
    let mut blocks = mixed_blocks("A⇌测");
    blocks.retain(|block| matches!(block, Block::Table(_)));
    if let Some(Block::Table(table)) = blocks.first_mut()
        && let Some(cell) = table.bodies[0].body[0].cells.first_mut()
    {
        cell.attr = Attr::new("", vec!["c".into()], vec![]);
    }
    blocks.push(Block::Para(vec![Inline::Code(Box::new((
        Attr::default(),
        "A⇌测".into(),
    )))]));
    let pdf = render(&styled_doc(&css, blocks), &mut run);
    assert_eq!(glyph_warnings(&run.context), Vec::<String>::new());
    let shown = shown(&pdf);
    for (c, face) in [
        ('A', "WeavonSymbol-Regular"),
        ('⇌', "WeavonSymbol-Regular"),
        ('测', "WeavonHan-Regular"),
    ] {
        let fonts = fonts_of(&shown, c);
        assert!(
            !fonts.is_empty() && fonts.iter().all(|font| font.starts_with(face)),
            "{c} drawn by {fonts:?}"
        );
    }
    let drawn: usize = shown.iter().map(|run| run.text.matches('A').count()).sum();
    assert_eq!(drawn, 3, "head cell, body cell and inline code: {shown:?}");
}

#[test]
fn a_discarded_layout_pass_leaves_no_glyph_and_svg_text_keeps_its_font() {
    let mut run = run(&[], false, &[]);
    run.context.media.insert(
        "label.svg",
        MediaItem {
            mime_type: "image/svg+xml".into(),
            contents: b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"60\" height=\"20\">\
                        <text x=\"2\" y=\"15\" font-size=\"12\">Qz</text></svg>"
                .to_vec(),
        },
    );
    let css = "a::after { content: \" p. \" target-counter(attr(href), page, upper-roman); }";
    let blocks = vec![
        Block::header(
            1,
            Attr::new("end", vec![], vec![]),
            vec![Inline::Str("End".into())],
        ),
        Block::Para(vec![
            Inline::link(
                Attr::default(),
                vec![Inline::Str("see".into())],
                Target::new("#end", ""),
            ),
            Inline::Space,
            Inline::image(
                Attr::default(),
                vec![Inline::Str("label".into())],
                Target::new("label.svg", ""),
            ),
        ]),
    ];
    let pdf = render(&styled_doc(css, blocks), &mut run);
    let file = inflated(&pdf);
    let mapped: Vec<String> = font_resources(&file)
        .into_values()
        .flat_map(|(_, map)| map.into_values())
        .collect();
    assert!(mapped.iter().any(|text| text == "I"), "{mapped:?}");
    for c in ["Q", "z"] {
        assert!(
            mapped.iter().any(|text| text == c),
            "SVG text {c}: {mapped:?}"
        );
    }
    assert!(
        !mapped.iter().any(|text| text == "0"),
        "the 00 of the first pass: {mapped:?}"
    );
    let words = extract_pdf_text(&pdf);
    assert!(words.contains("p. I"), "{words}");
}

fn embedded_programs(pdf: &[u8]) -> usize {
    let file = String::from_utf8_lossy(pdf);
    file.matches("/FontFile2").count() + file.matches("/FontFile3").count()
}

#[test]
fn repeated_paragraphs_read_and_embed_no_more_fonts() {
    let (han, symbol) = (han(), symbol());
    let css = "p { font-family: \"Weavon Han\", \"Weavon Symbol\", sans-serif; }";
    let mut measured = Vec::new();
    for count in [1usize, 100, 1000] {
        let mut run = run(&[&han, &symbol], false, &[]);
        let blocks = (0..count).map(|_| para(REPORT)).collect();
        let pdf = render(&styled_doc(css, blocks), &mut run);
        assert_eq!(glyph_warnings(&run.context), Vec::<String>::new());
        measured.push((
            run.font_reads.load(Ordering::Relaxed),
            embedded_programs(&pdf),
        ));
    }
    assert!(measured[0].0 > 0, "the named families load: {measured:?}");
    assert!(
        measured.iter().all(|m| *m == measured[0]),
        "font reads and programs for 1, 100 and 1000 paragraphs: {measured:?}"
    );
}
