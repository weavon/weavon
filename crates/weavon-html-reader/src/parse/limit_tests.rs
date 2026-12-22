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
fn a_long_element_stops_in_its_own_loop() {
    for input in long_inputs(10_000).iter().take(4) {
        let (tokens, _) = weavon_tagsoup::tokenize_compact(input);
        let mut parser = Parser::new(
            input,
            &tokens,
            Extensions::empty(),
            Text::default(),
            &ConversionLimits::default(),
        );
        parser.deadline = Some(Instant::now());
        // The steps check the deadline again only after `DEADLINE_STEPS`.
        parser.steps = 1;
        assert_eq!(parser.document(), Err(Stop::Timeout));
        assert!(parser.pos <= 256);
    }
}

#[test]
fn a_cancelled_frame_stops_the_document() {
    struct Host(CancelToken);
    impl weavon_core::Host for Host {
        fn fetch_url(&mut self, _: &str, _: &[(Text, Text)]) -> Result<(Vec<u8>, Option<Text>)> {
            self.0.cancel();
            Ok((b"<p>a".to_vec(), Some("text/html".into())))
        }
    }
    let token = CancelToken::new();
    let mut context = Context::new(Box::new(Host(token.clone())));
    context.set_cancel_token(Some(token));
    let result = read(r#"<iframe src="http://a.invalid/"></iframe>"#, &mut context);
    assert!(matches!(result, Err(Error::Cancelled)));
}

#[test]
fn the_trees_of_all_math_elements_share_the_memory_limit() {
    let read = |input: &str, reads: usize| {
        let mut context = Context::pure();
        context.set_conversion_limits(context.conversion_limits().with_max_xml_memory(100_000));
        (0..reads).try_for_each(|_| read(input, &mut context).map(|_| ()))
    };
    // One element needs more than half of the limit.
    let one = math(300);
    assert!(read(&one, 1).is_ok());
    // The reader reads the content of a failed element again.
    assert!(read(&format!("<p><b><i>{one}</p>"), 1).is_ok());
    for (input, reads) in [(one.repeat(2), 1), (math(600), 1), (one, 2)] {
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
