use super::*;
use crate::json::{from_json, parse, to_json};

const H: &str = r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":"#;

#[test]
fn accepts_all_oracle_conformance_outputs() {
    let files = [
        include_str!("../../../../conformance/expected/json/nodes.json"),
        include_str!("../../../../conformance/expected/json/roundtrip.json"),
        include_str!("../../../../conformance/expected/json/strings.json"),
        include_str!("../../../../conformance/expected/json/numbers.json"),
        include_str!("../../../../conformance/expected/json/keys.json"),
    ];
    let mut checked = 0;
    for file in files {
        let (tree, _) = parse::parse(file, 16).unwrap();
        let units = tree.root().lookup("units").unwrap();
        for (name, unit) in units.entries() {
            let Some(stdout) = unit.lookup("stdout").and_then(|v| v.as_str()) else {
                continue;
            };
            if !stdout.starts_with(r#"{"pandoc-api-version":[1,24],"#) {
                continue;
            }
            let body = stdout.strip_suffix('\n').unwrap_or(stdout);
            let roundtripped = to_json(&from_json(body).unwrap());
            let is_fixed_point = roundtripped == body;
            assert_eq!(
                is_canonical_pandoc_json(body.as_bytes(), 1024),
                is_fixed_point,
                "validator disagreed with roundtrip fixed-point for oracle unit {name}: {body}"
            );
            checked += 1;
        }
    }
    assert!(checked >= 550, "only checked {checked} oracle units");
}

#[test]
fn rejects_non_canonical_forms_and_accepts_canonical_counterparts() {
    let canonical = [
            format!(r#"{H}[]}}"#),
            format!(
                r#"{H}[{{"t":"Header","c":[9223372036854775807,["",[],[]],[]]}},{{"t":"Header","c":[-9223372036854775808,["",[],[]],[]]}},{{"t":"Header","c":[0,["",[],[]],[]]}}]}}"#
            ),
            format!(
                concat!(
                    r#"{}[{{"t":"Para","c":[{{"t":"Str","c":"a\"\\/\n\r\t\u0000\u0008\u000c\u001f"#,
                    "\u{7f}",
                    r#""}}]}}]}}"#,
                ),
                H,
            ),
            r#"{"pandoc-api-version":[1,24],"meta":{"z":{"t":"MetaMap","c":{"b":{"t":"MetaBool","c":true},"a":{"t":"MetaBool","c":false}}},"a\n":{"t":"MetaBool","c":true},"a ":{"t":"MetaBool","c":false},"b":{"t":"MetaString","c":"ok"}},"blocks":[]}"#.to_owned(),
            format!(
                r#"{H}[{{"t":"Table","c":[["",[],[]],[null,[]],[[{{"t":"AlignDefault"}},{{"t":"ColWidth","c":0.25}}],[{{"t":"AlignLeft"}},{{"t":"ColWidth","c":null}}],[{{"t":"AlignRight"}},{{"t":"ColWidth","c":"+inf"}}],[{{"t":"AlignCenter"}},{{"t":"ColWidth","c":"-inf"}}],[{{"t":"AlignDefault"}},{{"t":"ColWidth","c":1.0e-3}}]],[["",[],[]],[]],[],[["",[],[]],[]]]}}]}}"#
            ),
        ];
    for text in &canonical {
        assert!(
            is_canonical_pandoc_json(text.as_bytes(), 1024),
            "should accept: {text}"
        );
        assert_eq!(to_json(&from_json(text).unwrap()), *text);
    }

    let non_canonical: Vec<&[u8]> = vec![
            // Whitespace & BOM & trailing bytes
            br#" {"pandoc-api-version":[1,24],"meta":{},"blocks":[]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[]} "#,
            b"{\"pandoc-api-version\":[1,24],\"meta\":{},\"blocks\":[]}\n",
            b"\xef\xbb\xbf{\"pandoc-api-version\":[1,24],\"meta\":{},\"blocks\":[]}",
            br#"{"pandoc-api-version": [1,24],"meta":{},"blocks":[]}"#,
            // Older or rewritten API versions
            br#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[]}"#,
            br#"{"pandoc-api-version":[1,24,0],"meta":{},"blocks":[]}"#,
            br#"{"pandoc-api-version":[1,23],"meta":{},"blocks":[]}"#,
            br#"{"pandoc-api-version":[1,22,2],"meta":{},"blocks":[]}"#,
            // Reordered top-level keys
            br#"{"meta":{},"pandoc-api-version":[1,24],"blocks":[]}"#,
            // Duplicate MetaMap keys
            br#"{"pandoc-api-version":[1,24],"meta":{"a":{"t":"MetaBool","c":true},"a":{"t":"MetaBool","c":false}},"blocks":[]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{"a":{"t":"MetaBool","c":true},"b":{"t":"MetaMap","c":{"x":{"t":"MetaBool","c":true},"y":{"t":"MetaBool","c":true},"x":{"t":"MetaBool","c":true}}}},"blocks":[]}"#,
            // Reordered t/c or extra c on bare tag
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"c":[],"t":"Para"}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"HorizontalRule","c":5}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Space","c":[]}]}]}"#,
            // Non-canonical string escapes
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a\/b"}]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"\b"}]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"\f"}]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"\u000a"}]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"\u0009"}]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"\u000d"}]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"\u000F"}]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"\u0020"}]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"\u00e9"}]}]}"#,
            // Unescaped control char & invalid UTF-8
            b"{\"pandoc-api-version\":[1,24],\"meta\":{},\"blocks\":[{\"t\":\"Para\",\"c\":[{\"t\":\"Str\",\"c\":\"\x01\"}]}]}",
            b"{\"pandoc-api-version\":[1,24],\"meta\":{},\"blocks\":[{\"t\":\"Para\",\"c\":[{\"t\":\"Str\",\"c\":\"\xff\"}]}]}",
            // Non-canonical ints
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Header","c":[-0,["",[],[]],[]]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Header","c":[1.0,["",[],[]],[]]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Header","c":[1e0,["",[],[]],[]]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Header","c":[9223372036854775808,["",[],[]],[]]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Header","c":[-9223372036854775809,["",[],[]],[]]}]}"#,
            // Non-canonical ColWidth floats
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidth","c":1.00}]],[["",[],[]],[]],[],[["",[],[]],[]]]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidth","c":1e5}]],[["",[],[]],[]],[],[["",[],[]],[]]]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidth","c":-0.0}]],[["",[],[]],[]],[],[["",[],[]],[]]]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidth","c":1e23}]],[["",[],[]],[]],[],[["",[],[]],[]]]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidth","c":0.001}]],[["",[],[]],[]],[],[["",[],[]],[]]]}]}"#,
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidth","c":1e309}]],[["",[],[]],[]],[],[["",[],[]],[]]]}]}"#,
            // Reordered Citation keys
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Cite","c":[[{"citationPrefix":[],"citationId":"k","citationSuffix":[],"citationMode":{"t":"NormalCitation"},"citationNoteNum":1,"citationHash":0}],[]]}]}]}"#,
            // Unknown tag & invalid JSON
            br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Nonsense"}]}"#,
            b"{",
            b"",
        ];
    for bytes in non_canonical {
        assert!(
            !is_canonical_pandoc_json(bytes, 1024),
            "should reject: {:?}",
            String::from_utf8_lossy(bytes)
        );
    }
}

#[test]
fn a_rewrite_gives_the_text_of_the_encoder_for_each_version_that_the_reader_accepts() {
    let rest = r#""meta":{"k":{"t":"MetaString","c":"\u00e9"}},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"}]}]}"#
        .replace("\\u00e9", "\u{e9}");
    let head = r#"{"pandoc-api-version":"#;
    for version in [
        "[1,24]",
        "[1,24,0]",
        "[1,23]",
        "[1,23,1]",
        "[1,23,1,2]",
        "[1,23,-7,9223372036854775807]",
    ] {
        let text = format!("{head}{version},{rest}");
        let mut bytes = text.clone().into_bytes();
        let start = rewrite_canonical_pandoc_json(&mut bytes, 1024).unwrap();
        assert_eq!(
            std::str::from_utf8(&bytes[start..]).unwrap(),
            to_json(&from_json(&text).unwrap()),
            "{version}"
        );
    }
    for version in [
        "[1,22]",
        "[1,25]",
        "[1,230]",
        "[1,23,]",
        "[1,23,1.0]",
        "[1,23, 1]",
        "[1,23,01]",
        "[2,23]",
        "[1]",
        "[]",
        "[1,23,9223372036854775808]",
    ] {
        let text = format!("{head}{version},{rest}");
        let mut bytes = text.clone().into_bytes();
        assert_eq!(
            rewrite_canonical_pandoc_json(&mut bytes, 1024),
            None,
            "{version}"
        );
        assert_eq!(bytes, text.as_bytes(), "{version}");
    }
}

#[test]
fn respects_max_depth_limit() {
    let nested = |levels: usize| {
        format!(
            "{H}[{}{{\"t\":\"HorizontalRule\"}}{}]}}",
            r#"{"t":"BlockQuote","c":["#.repeat(levels),
            "]}".repeat(levels)
        )
    };
    assert!(is_canonical_pandoc_json(nested(2).as_bytes(), 7));
    assert!(!is_canonical_pandoc_json(nested(2).as_bytes(), 6));
    assert!(is_canonical_pandoc_json(nested(62).as_bytes(), 1024));
    assert!(!is_canonical_pandoc_json(nested(63).as_bytes(), 1024));
    // Empty doc has depth 2 (`{` + `[1,24]` / `{}` / `[]`).
    let empty = format!("{H}[]]}}");
    assert!(!is_canonical_pandoc_json(empty.as_bytes(), 1));
    assert!(is_canonical_pandoc_json(
        br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[]}"#,
        2
    ));
    assert!(!is_canonical_pandoc_json(
        br#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[]}"#,
        1
    ));
}
