//! Each expected text is the text of the Pandoc oracle.

use weavon_yaml::{Limits, parse};

fn refusal(text: &str) -> Option<(usize, usize, String)> {
    let located = parse(text, Limits::default()).err()?.error;
    Some((located.mark.line, located.mark.column, located.message))
}

#[test]
fn an_alias_in_a_collection_key_does_not_refer_to_a_later_anchor() {
    let not_scalar = |line, column, path: &str| {
        let message = format!("{path}expected a scalar key, but got a list");
        Some((line, column, message))
    };
    let undefined = Some((1, 2, "undefined alias *x".to_string()));
    let cases = [
        ("a: &x 1\nb:\n  [*x, &x 2]: 3\n", not_scalar(3, 3, "b: ")),
        ("- &x 1\n- [*x, &x 2]: *x\n", not_scalar(2, 3, "[1]: ")),
        (
            "a: &x 1\nb:\n  [&x 2, &x 3, *x]: 3\n",
            not_scalar(3, 3, "b: "),
        ),
        ("[*x, &x 2]: 3\n", undefined.clone()),
        ("{*x : 1, &x b: 2}: 3\n", undefined),
    ];
    for (text, expected) in cases {
        assert_eq!(refusal(text), expected, "{text:?}");
    }
}
