use std::time::{Duration, Instant};

use weavon_ast::{Attr, Block, Inline};
use weavon_core::{CompatMode, Context, Extension, ReaderOptions, TrackChanges};

use crate::reader_tests::{Parts, docx};

const CASES: &str = include_str!("../tests/data/run-joins.txt");
const DEEP_CASES: &str = include_str!("../tests/data/deep-joins.txt");
const COMMENTS: &str = r#"<w:comment w:id="1"><w:p><w:r><w:t>remark</w:t></w:r></w:p></w:comment><w:comment w:id="2"><w:p/></w:comment>"#;
const FOOTNOTES: &str =
    r#"<w:footnote w:id="7"><w:p><w:r><w:t>note</w:t></w:r></w:p></w:footnote>"#;
const STYLES: &str = r#"<w:style w:type="character" w:customStyle="1" w:styleId="VerbatimChar"><w:name w:val="Verbatim Char"/></w:style>"#;

fn run(format: &str, text: &str, text_tag: &str) -> String {
    let mut props = String::new();
    for letter in format.chars() {
        props.push_str(match letter {
            'b' => "<w:b/>",
            'i' => "<w:i/>",
            'u' => r#"<w:u w:val="single"/>"#,
            'h' => r#"<w:highlight w:val="yellow"/>"#,
            'x' => r#"<w:vertAlign w:val="superscript"/>"#,
            'c' => r#"<w:rStyle w:val="VerbatimChar"/>"#,
            _ => "",
        });
    }
    let parts: Vec<String> = text
        .replace('_', " ")
        .split('^')
        .map(|part| format!(r#"<w:{text_tag} xml:space="preserve">{part}</w:{text_tag}>"#))
        .collect();
    let content = parts.join("<w:br/>");
    format!("<w:r><w:rPr>{props}</w:rPr>{content}</w:r>")
}

fn group(name: &str, content: &str) -> String {
    let field = |code: &str| {
        let part = |kind| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
        let (begin, separate, end) = (part("begin"), part("separate"), part("end"));
        format!("{begin}<w:r><w:instrText>{code}</w:instrText></w:r>{separate}{content}{end}")
    };
    let kind = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let author = match &name[kind.len()..] {
        "" => "R".to_owned(),
        number => format!("A{number}"),
    };
    let element = match kind {
        "d" => "del",
        "i" => "ins",
        "dm" => "moveFrom",
        "im" => "moveTo",
        "k" => return format!(r#"<w:hyperlink w:anchor="t">{content}</w:hyperlink>"#),
        "fh" => return field(r#"HYPERLINK "http://x.y""#),
        "fx" => return field("DATE"),
        _ => panic!("no group {name}"),
    };
    format!(r#"<w:{element} w:id="5" w:author="{author}">{content}</w:{element}>"#)
}

fn paragraph(case: &str) -> String {
    let mut open: Vec<(&str, String)> = vec![("", String::new())];
    for item in case.split_whitespace() {
        let xml = match item {
            "gb" => r#"<w:bookmarkStart w:id="9" w:name="_GoBack"/>"#.into(),
            "er" => "<w:r/>".into(),
            "e" => "<w:r><w:rPr><w:b/></w:rPr></w:r>".into(),
            "lb" => "<w:r><w:lastRenderedPageBreak/></w:r>".into(),
            "cs1" => r#"<w:commentRangeStart w:id="1"/>"#.into(),
            "cs2" => r#"<w:commentRangeStart w:id="2"/>"#.into(),
            "ce1" => r#"<w:commentRangeEnd w:id="1"/>"#.into(),
            "cr" => r#"<w:r><w:commentReference w:id="1"/></w:r>"#.into(),
            "fn" => r#"<w:r><w:footnoteReference w:id="7"/></w:r>"#.into(),
            "]" => {
                let (name, content) = open.pop().unwrap();
                group(name, &content)
            }
            _ => {
                if let Some(name) = item.strip_suffix('[') {
                    open.push((name, String::new()));
                    continue;
                }
                let (format, text) = item.split_once(':').unwrap();
                let deleted = open.iter().any(|(name, _)| name.starts_with('d'));
                run(format, text, if deleted { "delText" } else { "t" })
            }
        };
        open.last_mut().unwrap().1.push_str(&xml);
    }
    format!("<w:p>{}</w:p>", open.pop().unwrap().1)
}

fn show(inlines: &[Inline]) -> String {
    let span = |attr: &Attr| {
        let author = attr.get("author").filter(|name| name.starts_with('A'));
        attr.classes.join(".") + author.unwrap_or_default()
    };
    let shown = inlines.iter().map(|inline| match inline {
        Inline::Str(text) => text.to_string(),
        Inline::Space => "_".into(),
        Inline::LineBreak => "LineBreak".into(),
        Inline::Emph(v) => format!("Emph({})", show(v)),
        Inline::Strong(v) => format!("Strong({})", show(v)),
        Inline::Underline(v) => format!("Underline({})", show(v)),
        Inline::Superscript(v) => format!("Superscript({})", show(v)),
        Inline::Code(b) => format!("`{}`", b.1),
        Inline::Note(_) => "Note".into(),
        Inline::Link(b) => format!("Link({})", show(&b.1)),
        Inline::Span(b) => format!("<{} {}>", span(&b.0), show(&b.1)),
        other => format!("{other:?}"),
    });
    shown.collect::<Vec<String>>().join(" ")
}

fn read(case: &str, track_changes: TrackChanges, mode: CompatMode) -> String {
    let parts = Parts {
        styles: STYLES,
        comments: COMMENTS,
        footnotes: FOOTNOTES,
        ..Parts::default()
    };
    let mut options = ReaderOptions::default();
    options.track_changes = track_changes;
    options.native_features = mode.is_native();
    let mut context = Context::pure().with_compat(mode);
    let bytes = docx(&paragraph(case), &parts);
    let doc = crate::oracle_dump::read_docx(&bytes, &options, &mut context).unwrap();
    match doc.blocks.as_slice() {
        [] => String::new(),
        [Block::Para(inlines)] => show(inlines),
        other => panic!("{case}: {other:?}"),
    }
}

#[test]
fn compat_mode_joins_runs_and_tracked_changes_as_pandoc() {
    const MODES: [TrackChanges; 3] = [
        TrackChanges::AcceptChanges,
        TrackChanges::RejectChanges,
        TrackChanges::AllChanges,
    ];
    let mut wrong = Vec::new();
    for line in CASES.lines().filter(|line| !line.starts_with('#')) {
        let mut fields = line.split('|').map(str::trim);
        let case = fields.next().unwrap();
        let results: Vec<&str> = fields.collect();
        for (index, mode) in MODES.into_iter().enumerate() {
            let expected = results.get(index).unwrap_or(&results[0]);
            let actual = read(case, mode, CompatMode::Pandoc3_14);
            if actual != *expected {
                wrong.push(format!("{case} {mode:?}\n  {expected}\n  {actual}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn compat_mode_joins_more_than_32_tracked_changes_as_pandoc() {
    let mut wrong = Vec::new();
    for line in DEEP_CASES.lines().filter(|line| !line.starts_with('#')) {
        let (case, expected) = line.split_once(" | ").unwrap();
        let actual = read(case, TrackChanges::AllChanges, CompatMode::Pandoc3_14);
        if actual != expected {
            wrong.push(format!("{case}\n  {expected}\n  {actual}"));
        }
    }
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn compat_mode_ignores_a_character_style_that_is_not_defined() {
    let run = |style: &str, text: &str| {
        format!(r#"<w:r><w:rPr><w:rStyle w:val="{style}"/></w:rPr><w:t>{text}</w:t></w:r>"#)
    };
    let parts = Parts {
        styles: r#"<w:style w:type="character" w:styleId="Mine"><w:name w:val="Mine"/></w:style>"#,
        ..Parts::default()
    };
    let body = format!("<w:p>{}{}</w:p>", run("Mine", "a"), run("Other", "b"));
    let mut options = ReaderOptions::default();
    options.extensions.enable(Extension::Styles);
    let blocks = crate::reader_tests::read_with(&docx(&body, &parts), &options);
    let attr = Attr::new("", vec![], vec![("custom-style".into(), "Mine".into())]);
    let mine = Inline::span(attr, vec![Inline::Str("a".into())]);
    assert_eq!(blocks, [Block::Para(vec![mine, Inline::Str("b".into())])]);
}

#[test]
fn native_mode_joins_the_text_around_a_removed_change() {
    let case = "b:bold_ d[ b:alpha ] i[ b:BETA2 ] b:_here";
    let accepted = read(case, TrackChanges::AcceptChanges, CompatMode::Native);
    assert_eq!(accepted, "Strong(bold _ BETA2 _ here)");
    let code = read("c:a c:b", TrackChanges::AcceptChanges, CompatMode::Native);
    assert_eq!(code, "`ab`");
}

const SIZES: [usize; 4] = [1000, 2000, 4000, 5000];

fn change(element: &str, author: usize) -> String {
    format!(r#"<w:{element} w:id="5" w:author="A{author}">"#)
}

fn empty_deletions(count: usize) -> String {
    let open = (0..count).map(|author| change("del", author));
    open.map(|open| open + "</w:del>").collect()
}

fn nested_insertions(count: usize) -> String {
    let open: String = (0..count).map(|author| change("ins", author)).collect();
    let run = "<w:r><w:t>x</w:t></w:r>";
    format!("{open}{run}{}", "</w:ins>".repeat(count))
}

fn cycled_deletions<const AUTHORS: usize>(count: usize) -> String {
    let open = (0..count).map(|index| change("del", index % AUTHORS));
    open.map(|open| open + "</w:del>").collect()
}

fn insertions_with_a_deletion_at_each_level(count: usize) -> String {
    let level = |author| change("ins", author) + &change("del", author) + "</w:del>";
    (0..count).map(level).collect::<String>() + &"</w:ins>".repeat(count)
}

fn read_changes(content: &str) -> (Vec<Block>, Duration) {
    read_changes_at(16_384, content)
}

fn read_changes_at(max_nesting_depth: usize, content: &str) -> (Vec<Block>, Duration) {
    let bytes = docx(&format!("<w:p>{content}</w:p>"), &Parts::default());
    let mut options = ReaderOptions::default();
    options.track_changes = TrackChanges::AllChanges;
    let mut context = Context::pure().with_compat(CompatMode::Pandoc3_14);
    context.limits.max_nesting_depth = max_nesting_depth;
    let start = Instant::now();
    let doc = crate::oracle_dump::read_docx(&bytes, &options, &mut context).unwrap();
    (doc.blocks, start.elapsed())
}

fn on_deep_stack(test: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new().stack_size(1 << 30);
    thread.spawn(test).unwrap().join().unwrap();
}

fn assert_nested_as_pandoc(content: &str, count: usize, class: &str, inner: &[Inline]) {
    let (blocks, _) = read_changes(content);
    let [Block::Para(inlines)] = blocks.as_slice() else {
        panic!("{} blocks", blocks.len());
    };
    let mut inlines = inlines.as_slice();
    for author in 0..count {
        let [Inline::Span(span)] = inlines else {
            panic!("{} inlines at level {author} of {count}", inlines.len());
        };
        assert_eq!(span.0.classes, [class]);
        assert_eq!(span.0.get("author"), Some(format!("A{author}").as_str()));
        inlines = &span.1;
    }
    assert_eq!(inlines, inner);
}

fn assert_linear(content: fn(usize) -> String) {
    let [small, large] = [SIZES[0], SIZES[3]].map(content);
    let fastest = |content: &str| {
        (0..5)
            .map(|_| read_changes_at(16_384, content).1)
            .min()
            .unwrap()
    };
    let (small, large) = (fastest(&small), fastest(&large));
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            large < small * 15,
            "5 times the changes need {small:?} and then {large:?}"
        );
    }
}

#[test]
fn compat_mode_nests_many_empty_deletions_as_pandoc() {
    on_deep_stack(|| {
        for count in SIZES {
            assert_nested_as_pandoc(&empty_deletions(count), count, "deletion", &[]);
        }
    });
}

#[test]
fn compat_mode_keeps_many_nested_insertions_as_pandoc() {
    on_deep_stack(|| {
        for count in SIZES {
            let inner = [Inline::Str("x".into())];
            assert_nested_as_pandoc(&nested_insertions(count), count, "insertion", &inner);
        }
    });
}

#[test]
fn compat_mode_reads_many_empty_deletions_in_linear_time() {
    on_deep_stack(|| assert_linear(empty_deletions));
}

#[test]
fn compat_mode_reads_many_nested_insertions_in_linear_time() {
    on_deep_stack(|| assert_linear(nested_insertions));
}

#[test]
fn compat_mode_reads_changes_of_the_same_authors_in_linear_time() {
    on_deep_stack(|| {
        assert_linear(cycled_deletions::<32>);
        assert_linear(cycled_deletions::<33>);
        assert_linear(cycled_deletions::<700>);
        assert_linear(insertions_with_a_deletion_at_each_level);
    });
}

fn nesting(inlines: &[Inline]) -> usize {
    let level = |inline: &Inline| match inline {
        Inline::Span(b) => 1 + nesting(&b.1),
        Inline::Link(b) => 1 + nesting(&b.1),
        Inline::Emph(v) | Inline::Strong(v) | Inline::Underline(v) => 1 + nesting(v),
        _ => 0,
    };
    inlines.iter().map(level).max().unwrap_or(0)
}

#[test]
fn the_nesting_of_joined_changes_stays_in_the_limit() {
    const LIMIT: usize = 200;
    let nested = |inner: &str| {
        let open: String = (0..150).map(|author| change("ins", author)).collect();
        format!("{open}{inner}{}", "</w:ins>".repeat(150))
    };
    let repeated = |author: usize, inner: &str| {
        let open = change("ins", author).repeat(150);
        format!("{open}{inner}{}", "</w:ins>".repeat(150))
    };
    let text = "<w:r><w:t>x</w:t></w:r>";
    let below = change("ins", 7) + &repeated(8, text) + "</w:ins>";
    for (content, changes) in [
        (empty_deletions(900), 900),
        (nested(&empty_deletions(900)), 1050),
        (empty_deletions(150) + &nested(&empty_deletions(150)), 450),
        (repeated(7, text) + &below, 300),
    ] {
        let (blocks, _) = read_changes_at(LIMIT, &content);
        let [Block::Para(inlines)] = blocks.as_slice() else {
            panic!("{} blocks", blocks.len());
        };
        let deepest = nesting(inlines);
        assert!((150..=LIMIT).contains(&deepest), "{deepest} levels");
        let mut spans = 0;
        count_spans(inlines, &mut spans);
        assert!(spans >= changes, "{spans} of {changes} changes");
    }
}

fn count_spans(inlines: &[Inline], spans: &mut usize) {
    for inline in inlines {
        if let Inline::Span(b) = inline {
            *spans += 1;
            count_spans(&b.1, spans);
        }
    }
}
