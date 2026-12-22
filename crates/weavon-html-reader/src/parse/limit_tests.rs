//! The deadline, the memory limit and the nesting limit.

use std::time::Instant;

use weavon_core::{CancelToken, Context, Error, ReaderOptions, Result};

use super::*;
use crate::{SOURCE_NAME, read_html};

fn read(input: &str, context: &mut Context) -> Result<Vec<Block>> {
    read_html(input, SOURCE_NAME, &ReaderOptions::default(), context)
        .map(|document| document.blocks)
}

fn math(count: usize) -> String {
    format!("<math>{}</math>", "<mi>a</mi>".repeat(count))
}

fn long_inputs(count: usize) -> [String; 5] {
    [
        math(count),
        format!("<pre><code>{}</code></pre>", "a<br>".repeat(count)),
        format!("<head>{}</head>", "<x>".repeat(count)),
        format!("<head><title>{}</title></head>", "a</x>".repeat(count)),
        "<p>a</p>".repeat(count),
    ]
}

#[test]
fn an_expired_deadline_stops_the_read() {
    for input in long_inputs(10_000) {
        let mut context = Context::pure();
        context.set_deadline(Some(Instant::now()));
        assert!(matches!(read(&input, &mut context), Err(Error::Timeout)));

        let mut context = Context::pure();
        let token = CancelToken::new();
        token.cancel();
        context.set_cancel_token(Some(token));
        assert!(matches!(read(&input, &mut context), Err(Error::Cancelled)));
    }
}

#[test]
fn the_trees_of_all_math_elements_share_the_memory_limit() {
    let read = |input: &str, reads: usize| {
        let mut context = Context::pure();
        context.set_conversion_limits(context.conversion_limits().with_max_xml_memory(100_000));
        (0..reads)
            .map(|_| read(input, &mut context).map(|_| ()))
            .collect::<Result<()>>()
    };
    let one = math(100);
    assert!(read(&one, 1).is_ok());
    // The reader reads the text of a failed element again.
    assert!(read(&format!("<p><b><i>{one}</p>"), 1).is_ok());
    for (input, reads) in [(one.repeat(20), 1), (math(2_000), 1), (one, 20)] {
        let error = read(&input, reads).unwrap_err();
        assert_eq!(
            error.to_string(),
            "the MathML needs more than 100000 bytes of memory"
        );
    }
}

#[test]
fn nested_mathml_is_never_dropped() {
    let mut context = Context::pure();
    let mut limits = context.conversion_limits();
    limits.limits.max_nesting_depth = 128;
    context.set_conversion_limits(limits);
    for rows in (1..=126).chain([127, 128, 200]) {
        let input = format!(
            "<math>{}<mi>x</mi>{}</math>",
            "<mrow>".repeat(rows),
            "</mrow>".repeat(rows)
        );
        let blocks = read(&input, &mut context).unwrap();
        // The `math` and `mi` elements are two levels.
        let expected = if rows + 2 <= 128 {
            Inline::Math(MathType::InlineMath, "x".into())
        } else {
            Inline::span(
                Attr::new("", vec!["math".into()], Vec::new()),
                vec![Inline::Str("x".into())],
            )
        };
        assert_eq!(blocks, [Block::Plain(vec![expected])], "{rows} rows");
    }
}
