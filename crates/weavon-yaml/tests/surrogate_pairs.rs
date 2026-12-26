//! UTF-16 surrogate pair decoding in double-quoted YAML and JSON scalars.

use weavon_yaml::{Kind, Limits, parse};

fn string_value(yaml: &str, key: &str) -> Option<String> {
    let node = parse(yaml, Limits::default()).ok()?;
    let Kind::Mapping(entries) = &node.kind else {
        return None;
    };
    let (_, value) = entries
        .iter()
        .find(|(k, _)| matches!(&k.kind, Kind::Scalar { text, .. } if text == key))?;
    let Kind::Scalar { text, .. } = &value.kind else {
        return None;
    };
    Some(text.clone())
}

#[test]
fn valid_utf16_surrogate_pairs_decode_to_supplementary_scalars() {
    assert_eq!(
        string_value(r#"{"title": "Party \ud83c\udf89"}"#, "title").as_deref(),
        Some("Party \u{1F389}")
    );
    assert_eq!(
        string_value("title: \"Party \\uD83C\\uDF89\"\n", "title").as_deref(),
        Some("Party \u{1F389}")
    );
    assert_eq!(
        string_value("title: \"\\uD800\\uDC00\"\n", "title").as_deref(),
        Some("\u{10000}")
    );
    assert_eq!(
        string_value("title: \"\\uDBFF\\uDFFF\"\n", "title").as_deref(),
        Some("\u{10FFFF}")
    );
    assert_eq!(
        string_value("title: \"\\ud83c\\udf89\\ud83d\\ude80\"\n", "title").as_deref(),
        Some("\u{1F389}\u{1F680}")
    );
    assert_eq!(
        string_value(r#"{"\ud83c\udf89": "ok"}"#, "\u{1F389}").as_deref(),
        Some("ok")
    );
}

#[test]
fn unpaired_or_non_utf16_surrogates_fail_with_invalid_escape() {
    let cases = [
        "a: \"\\ud83c\"\n",
        "a: \"\\ud83cx\"\n",
        "a: \"\\ud83c\\n\"\n",
        "a: \"\\ud83c\\u0041\"\n",
        "a: \"\\ud83c\\ud83c\"\n",
        "a: \"\\ud83c\\udf\"\n",
        "a: \"\\udf89\"\n",
        "a: \"\\ud83c\\U0000df89\"\n",
        "a: \"\\U0000d83c\\U0000df89\"\n",
        "a: \"\\U0000d83c\\udf89\"\n",
    ];
    for yaml in cases {
        let got = parse(yaml, Limits::default())
            .err()
            .map(|e| (e.error.mark.line, e.error.mark.column, e.error.message));
        assert_eq!(
            got,
            Some((1, 5, "invalid escape sequence".to_string())),
            "{yaml:?}"
        );
    }
}
