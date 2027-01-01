//! Checks how much memory a writer uses before it stops at the output limit.

use std::num::NonZeroUsize;

use weavon_alloc::CountingAllocator;
use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Format, Inline, MathType, Pandoc,
    QuoteType, Row, Table, TableBody, TableFoot, TableHead, Target,
};
use weavon_core::{Context, Limits, WriterOptions};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::new();

const TEXT_BYTES: usize = 8 << 20;
const SLACK: usize = 4 << 20;

type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

fn text(character: &str) -> String {
    character.repeat(TEXT_BYTES / character.len())
}

fn para(inline: Inline) -> Block {
    Block::Para(vec![inline])
}

fn code_block(text: String) -> Block {
    Block::CodeBlock(Box::new((Attr::default(), text.into())))
}

fn raw(format: &str) -> Inline {
    Inline::RawInline(Box::new((Format(format.into()), text("\"").into())))
}

fn target(url: String, title: String) -> Target {
    Target {
        url: url.into(),
        title: title.into(),
    }
}

fn link(url: String, title: String) -> Inline {
    let label = vec![Inline::Str("a".into())];
    Inline::Link(Box::new((Attr::default(), label, target(url, title))))
}

fn image(alt: String, url: String, title: String) -> Inline {
    let alt = vec![Inline::Str(alt.into())];
    Inline::Image(Box::new((Attr::default(), alt, target(url, title))))
}

fn with_id(id: String) -> Inline {
    let attr = Attr {
        id: id.into(),
        ..Attr::default()
    };
    Inline::Span(Box::new((attr, vec![Inline::Str("a".into())])))
}

fn cells(count: usize) -> Vec<Vec<Block>> {
    let mut cells = vec![vec![para(Inline::Str("y".repeat(300).into()))]];
    cells.extend((0..count).map(|_| vec![para(Inline::Str("x".into()))]));
    cells
}

fn table(count: usize, attr: Attr) -> Block {
    let row = |content| Row {
        attr: Attr::default(),
        cells: vec![Cell {
            attr: Attr::default(),
            align: Alignment::AlignDefault,
            row_span: 1,
            col_span: 1,
            content,
        }],
    };
    Block::Table(Box::new(Table {
        attr,
        caption: Caption {
            short: None,
            long: Vec::new(),
        },
        col_specs: vec![ColSpec {
            align: Alignment::AlignDefault,
            width: ColWidth::ColWidthDefault,
        }]
        .into(),
        head: TableHead {
            attr: Attr::default(),
            rows: Vec::new(),
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: Vec::new(),
            body: cells(count).into_iter().map(row).collect(),
        }],
        foot: TableFoot {
            attr: Attr::default(),
            rows: Vec::new(),
        },
    }))
}

fn cases() -> Vec<(&'static str, &'static str, usize, Block)> {
    let quoted = Inline::Quoted(QuoteType::DoubleQuote, vec![Inline::Str(text("&").into())]);
    let code = |text: String| Inline::Code(Box::new((Attr::default(), text.into())));
    let math = |kind| Inline::Math(kind, text("x").into());
    let definitions = |count| {
        let terms = cells(count).into_iter();
        Block::DefinitionList(
            terms
                .map(|cell| (vec![Inline::Str("t".into())], vec![cell]))
                .collect(),
        )
    };
    let small = || String::from("u");
    let styled = |style: String| Attr {
        attributes: vec![("custom-style".into(), style.into())],
        ..Attr::default()
    };
    vec![
        ("icml", "string", 1, para(Inline::Str(text("&").into()))),
        ("icml", "quoted string", 1, para(quoted)),
        ("icml", "code", 1, para(code(text("\"")))),
        ("icml", "code block", 2, code_block(text("\""))),
        (
            "icml",
            "code block and line end",
            2,
            code_block(text("\"") + "\n"),
        ),
        ("icml", "raw inline", 1, para(raw("icml"))),
        ("icml", "span identifier", 1, para(with_id(text("\"")))),
        ("icml", "link title", 1, para(link(small(), text("\"")))),
        ("icml", "link address", 1, para(link(text("u"), small()))),
        ("icml", "table style", 1, table(1, styled(text("\"")))),
        ("bbcode", "string", 0, para(Inline::Str(text("—").into()))),
        ("bbcode", "code", 0, para(code(text("a")))),
        (
            "bbcode",
            "display math",
            0,
            para(math(MathType::DisplayMath)),
        ),
        ("bbcode", "inline math", 0, para(math(MathType::InlineMath))),
        ("bbcode", "raw inline", 0, para(raw("bbcode"))),
        ("bbcode", "code block", 0, code_block(text("a"))),
        ("bbcode", "link address", 0, para(link(text("u"), small()))),
        (
            "bbcode",
            "image address",
            0,
            para(image(small(), text("u"), small())),
        ),
        (
            "bbcode",
            "image title",
            0,
            para(image(small(), small(), text("t"))),
        ),
        (
            "bbcode",
            "image text",
            0,
            para(image(text("a"), small(), small())),
        ),
        ("bbcode", "table", 0, table(100_000, Attr::default())),
        (
            "bbcode",
            "bullet list",
            0,
            Block::BulletList(cells(100_000)),
        ),
        ("bbcode", "definition list", 0, definitions(40_000)),
        ("texinfo", "string", 1, para(Inline::Str(text("@").into()))),
        (
            "texinfo",
            "code in text",
            1,
            Block::Para(vec![Inline::Str("a".into()), code(text("@"))]),
        ),
        ("texinfo", "code alone", 1, para(code(text("@")))),
        ("texinfo", "link address", 1, para(link(text("@"), small()))),
        (
            "texinfo",
            "image address",
            3,
            para(image(small(), text("@"), small())),
        ),
        (
            "texinfo",
            "image text",
            1,
            para(image(text(","), small(), small())),
        ),
    ]
}

type SetLimit = fn(&mut Limits) -> &mut u64;

#[test]
fn writers_refuse_a_large_input_at_a_small_output_limit_before_they_copy_it() -> TestResult {
    let ceiling = |bytes| NonZeroUsize::new(bytes).ok_or("zero ceiling");
    ALLOCATOR.limit(ceiling(usize::MAX)?);
    let small_limits: [(&str, SetLimit); 2] = [
        ("max_input_size", |limits| &mut limits.max_input_size),
        ("max_output_size", |limits| &mut limits.max_output_size),
    ];
    for template in [None, Some(Default::default())] {
        for (format, name, held_copies, block) in cases() {
            let doc = Pandoc {
                blocks: vec![block],
                ..Pandoc::default()
            };
            let mut options = WriterOptions::default();
            options.template = template.clone();
            for (limit_name, small_limit) in small_limits {
                println!("{format}: {name}, {limit_name}");
                let mut context = Context::pure();
                *small_limit(&mut context.limits) = 256;
                let writer = weavon_tail_writers::writer(format).ok_or("missing writer")?;
                let room = held_copies * TEXT_BYTES + SLACK;
                ALLOCATOR.limit(ceiling(ALLOCATOR.live() + room)?);
                let result = writer.write(&doc, &options, &mut context);
                ALLOCATOR.limit(ceiling(usize::MAX)?);
                let error = result.err().ok_or("the writer passed the limit")?;
                assert!(error.to_string().contains("size limit"), "{name}: {error}");
            }
        }
    }
    Ok(())
}
