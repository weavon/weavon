//! Checks the CPU time and the thread stack that a writer uses.

use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn string(text: impl Into<weavon_ast::Text>) -> Inline {
    Inline::Str(text.into())
}

fn document(block: Block) -> Pandoc {
    Pandoc {
        blocks: vec![block],
        ..Pandoc::default()
    }
}

fn write(format: &str, doc: &Pandoc, limit: u64) -> TestResult<weavon_core::Result<usize>> {
    let mut context = Context::pure();
    context.limits.max_input_size = limit;
    context.limits.max_nesting_depth = 20_000;
    let writer = weavon_tail_writers::writer(format).ok_or("missing writer")?;
    let result = writer.write(doc, &WriterOptions::default(), &mut context);
    Ok(result.map(|output| output.into_bytes().len()))
}

#[cfg(unix)]
mod time {
    use weavon_ast::Attr;

    use super::*;

    const NO_LIMIT: u64 = 1 << 40;

    fn thread_seconds() -> TestResult<f64> {
        let clock = nix::time::ClockId::CLOCK_THREAD_CPUTIME_ID;
        let time = nix::time::clock_gettime(clock)?;
        Ok(time.tv_sec() as f64 + time.tv_nsec() as f64 * 1e-9)
    }

    fn seconds(format: &str, doc: &Pandoc, limit: u64) -> TestResult<f64> {
        let mut minimum = f64::MAX;
        for _ in 0..5 {
            let start = thread_seconds()?;
            let result = write(format, doc, limit)?;
            minimum = minimum.min(thread_seconds()? - start);
            assert_eq!(result.is_ok(), limit == NO_LIMIT, "{format}");
        }
        Ok(minimum)
    }

    fn with_long_style_name(mut block: Block) -> Block {
        for _ in 0..400 {
            block = Block::BlockQuote(vec![block]);
        }
        block
    }

    fn paragraphs(count: usize) -> Vec<Vec<Block>> {
        (0..count)
            .map(|_| vec![Block::Para(vec![string("x")])])
            .collect()
    }

    #[test]
    fn a_writer_stops_at_the_output_limit() -> TestResult {
        let headers = (0..50_000).map(|_| {
            let attr = Attr {
                classes: vec!["a".into(), "b".into()],
                ..Attr::default()
            };
            Block::Header(Box::new((1, attr, vec![string("h")])))
        });
        let definitions = paragraphs(3000)
            .into_iter()
            .map(|cell| (vec![string("t")], vec![cell]))
            .collect();
        let cases = [
            (
                "icml",
                "list",
                with_long_style_name(Block::BulletList(paragraphs(3000))),
            ),
            (
                "icml",
                "terms",
                with_long_style_name(Block::DefinitionList(definitions)),
            ),
            (
                "xml",
                "headers",
                Block::div(Attr::default(), headers.collect()),
            ),
            (
                "context",
                "string",
                Block::Para(vec![string("\\".repeat(1 << 20))]),
            ),
            (
                "texinfo",
                "string",
                Block::Para(vec![string("@".repeat(1 << 20))]),
            ),
            (
                "bbcode",
                "string",
                Block::Para(vec![string("—".repeat(1 << 20))]),
            ),
        ];
        for (format, name, block) in cases {
            let doc = document(block);
            let limited = seconds(format, &doc, 256)?;
            let complete = seconds(format, &doc, NO_LIMIT)?;
            println!("{format} {name}: {limited} s of {complete} s");
            assert!(
                limited * 4.0 < complete,
                "{format} {name}: {limited} s at the limit, {complete} s without a limit"
            );
        }
        Ok(())
    }

    #[test]
    fn dense_escapes_cost_a_small_multiple_of_plain_text() -> TestResult {
        for (format, dense) in [
            ("texinfo", "@"),
            ("texinfo", "}"),
            ("bbcode", "—"),
            ("context", "|"),
            ("context", "\u{2119}"),
            ("icml", "\""),
        ] {
            let count = 1 << 19;
            let paragraph = |text: &str| document(Block::Para(vec![string(text.repeat(count))]));
            let plain = seconds(format, &paragraph("a"), NO_LIMIT)?;
            let escaped = seconds(format, &paragraph(dense), NO_LIMIT)?;
            println!("{format} {dense}: {escaped} s, plain {plain} s");
            assert!(
                escaped < 60.0 * plain,
                "{format} {dense}: {escaped} s, plain text {plain} s"
            );
        }
        Ok(())
    }
}

#[test]
fn xml_writer_needs_no_stack_for_each_nesting_level() -> TestResult {
    let nested = |depth: usize, inline: bool| {
        let mut content = vec![string("x")];
        let mut block = None;
        for _ in 0..depth {
            if inline {
                content = vec![Inline::Emph(content)];
            } else {
                block = Some(Block::BlockQuote(block.into_iter().collect()));
            }
        }
        document(block.unwrap_or(Block::Plain(content)))
    };
    // Rust drops the nested document with recursive calls, so `run` needs a large stack.
    let run = move || -> TestResult {
        for (inline, depth) in [(false, 2048), (true, 16384)] {
            println!("{depth} levels, inline {inline}");
            let doc = nested(depth, inline);
            let size = std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .stack_size(256 << 10)
                    .spawn_scoped(scope, || write("xml", &doc, 1 << 40))?
                    .join()
                    .map_err(|_| "the writer thread stopped")?
            })?;
            assert!(size? > depth);
        }
        Ok(())
    };
    std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(run)?
        .join()
        .map_err(|_| "the document thread stopped")?
}
