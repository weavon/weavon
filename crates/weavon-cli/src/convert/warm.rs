//! Compiles the syntax definition of the first code block while the main
//! thread reads the document. Otherwise all threads of the writer wait for the
//! first one that needs the definition.

use weavon_highlight::Registry;

/// A smaller input has too few blocks for more than one writer thread.
const LEAST_INPUT: usize = 128 << 10;
/// The first code block must end in this many bytes.
const SEARCHED: usize = 64 << 10;
const STACK: usize = 512 << 10;

/// The text before a code block, before and after its first class, and before
/// and after its code.
const JSON: [&str; 5] = ["\"t\":\"CodeBlock\",\"c\":[[", "[\"", "\"", "]],\"", "\"]}"];
const MARKDOWN: [&str; 5] = ["\n```", "", "\n", "", "\n```"];

/// Starts the work on a new thread when `input` has a code block near its
/// start. The result only fills the caches of the registry, so an error or a
/// wrong guess changes no output.
pub(super) fn start(json: bool, input: &[u8]) {
    if input.len() < LEAST_INPUT {
        return;
    }
    let marks = if json { JSON } else { MARKDOWN };
    let input = String::from_utf8_lossy(&input[..SEARCHED]);
    let Some((class, code)) = first_code(&input, marks) else {
        return;
    };
    let (class, code) = (class.to_owned(), code.replace("\\n", "\n"));
    // Without the thread, the writer does the same work.
    let _ = crate::runtime_helpers::start_thread(
        "weavon-warm",
        STACK,
        Box::new(move || {
            let _ = Registry::embedded().highlight_classes(&[class], &code, 64);
        }),
    );
}

/// Returns the first class and the text of the first code block.
fn first_code<'a>(input: &'a str, marks: [&str; 5]) -> Option<(&'a str, &'a str)> {
    let mut rest = input;
    let mut before = [""; 5];
    for (before, mark) in before.iter_mut().zip(marks) {
        (*before, rest) = rest.split_once(mark)?;
    }
    let [_, _, class, _, code] = before;
    Some((class.trim(), code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_code_block_gives_its_class_and_code() {
        let markdown = "Text\n\n``` python\nx = 1\ny = 2\n```\n\n```c\nint x;\n```\n";
        let expected = Some(("python", "x = 1\ny = 2"));
        assert_eq!(first_code(markdown, MARKDOWN), expected);

        let doc = weavon::ast::Pandoc {
            blocks: vec![weavon::ast::Block::CodeBlock(Box::new((
                weavon::ast::Attr::new("id", vec!["rust".into(), "x".into()], Vec::new()),
                "let x;".into(),
            )))],
            ..Default::default()
        };
        let json = weavon::ast::json::to_json(&doc);
        assert_eq!(first_code(&json, JSON), Some(("rust", "let x;")));
    }

    #[test]
    fn a_text_without_a_complete_code_block_gives_nothing() {
        assert_eq!(first_code("Text\n\n```python\nx = 1\n", MARKDOWN), None);
        assert_eq!(first_code("Text\n", MARKDOWN), None);
        assert_eq!(
            first_code(r#"{"blocks":[{"t":"Para","c":[]}]}"#, JSON),
            None
        );
    }
}
