//! Checks the time the LaTeX reader takes for text inside nested citations.

use weavon_ast::Pandoc;
use weavon_core::{Context, FormatSpec, Reader, ReaderOptions, Sources};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn read(input: &str) -> TestResult<Pandoc> {
    let mut options = ReaderOptions::default();
    options.extensions = FormatSpec::parse("latex").extensions()?;
    let mut context = Context::pure();
    context.limits.max_nesting_depth = 16_384;
    let Some(Reader::Text(reader)) = weavon_latex_reader::reader("latex") else {
        return Err("Missing text reader.".into());
    };
    Ok(reader.read(&Sources::from_text(input), &options, &mut context)?)
}

#[test]
fn text_in_nested_citations_reads_in_linear_time() {
    let timed = |depth: usize| {
        let text = "x ".repeat(depth * 10);
        let input = "\\cite[{".repeat(depth) + &text + &"}]{k}".repeat(depth);
        let started = std::time::Instant::now();
        let doc = read(&input).unwrap();
        let elapsed = started.elapsed().as_secs_f64();
        assert_eq!(doc.blocks.len(), 1);
        elapsed
    };
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let (small, large) = (timed(8), timed(32));
            if std::env::var_os("WEAVON_TIMING").is_some() {
                assert!(large < small * 9.0 + 0.15, "{small:.3}s then {large:.3}s");
            }
        })
        .unwrap()
        .join()
        .unwrap();
}
