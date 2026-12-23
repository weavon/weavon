//! The errors of one text have a size limit, so that a small text cannot
//! give a report that is many times larger than the text.

use weavon_yaml::{Limits, YamlError, parse};

const LIMIT: usize = 1 << 24;

fn refusal(text: &str) -> Option<YamlError> {
    parse(text, Limits::default()).err()
}

fn size(error: &YamlError) -> usize {
    std::iter::once(&*error.error)
        .chain(&error.more)
        .map(|located| located.message.len() + located.source.len())
        .sum()
}

#[test]
fn the_paths_of_the_errors_count_as_error_text() {
    let long_key = "a".repeat(20_000) + ":";
    let items = "  - {[]:1}\n".repeat(1_000);
    let list = format!("{long_key}\n{items}");
    let aliases = format!("x: &a\n{items}{long_key}\n{}", "  - *a\n".repeat(24));
    for text in [list, aliases] {
        let error = refusal(&text).expect("an error");
        assert!(size(&error) <= LIMIT, "{} bytes", size(&error));
        assert!(error.more.len() > 100, "{} errors", error.more.len());
    }
}

#[test]
fn the_number_of_the_errors_has_a_limit() {
    let error = refusal(&"- {[]: 1}\n".repeat(300_000)).expect("an error");
    assert!(error.more.len() < 200_000, "{} errors", error.more.len());
}

#[test]
fn an_error_that_is_longer_than_the_limit_stays() {
    let key = "a".repeat(LIMIT + 1);
    let error = refusal(&format!("{key}:\n  []: 1\n")).expect("an error");
    assert!(error.more.is_empty());
    assert_eq!(
        error.error.message,
        format!("{key}: expected a scalar key, but got a list")
    );
}
