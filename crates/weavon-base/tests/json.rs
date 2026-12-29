//! The JSON reader, the writer and the escape rules.

use weavon_base::json::{Escapes, JsonError, JsonKind, JsonValue, escape, push_string};
use weavon_base::{BudgetError, Fuel};
fn budget() -> Fuel {
    Fuel::new(1 << 20, 1 << 20, 16)
}

#[test]
fn rejects_invalid_syntax_and_escapes() {
    for bad in [
        "",
        " ",
        "null x",
        "truefalse",
        "[1,]",
        "[1 2]",
        "[,1]",
        "{,}",
        "{}{}",
        "{\"a\":1,}",
        "{a:2}",
        "{\"v\" null}",
        "01",
        "-00",
        "1.",
        "1e-",
        "-.1",
        "+1",
        "NaN",
        "Infinity",
        "-Infinity",
        "0x20",
        "[00]",
        "[1e]",
        "[1e++1]",
        r#""\q""#,
        r#""\uD800""#,
        r#""\uD800\uD800""#,
        r#""\uD800\u0061""#,
        r#""\udfff""#,
        r#""\uQQQQ""#,
        r#""\u123""#,
    ] {
        assert!(JsonValue::parse(bad, &mut budget()).is_err(), "{bad:?}");
    }
    for b in 0..=31 {
        assert!(JsonValue::parse_bytes(&[34, b, 34], &mut budget()).is_err());
    }
    assert!(matches!(
        JsonValue::parse_bytes(&[34, 0xff, 34], &mut budget()),
        Err(JsonError::InvalidUtf8)
    ));
}

#[test]
fn decoded_keys_must_be_unique() {
    for input in [
        r#"{"a":0,"a":1}"#,
        r#"{"a":0,"\u0061":1}"#,
        r#"{"x":{"🚀":1,"\ud83d\ude80":0}}"#,
    ] {
        assert!(matches!(
            JsonValue::parse(input, &mut budget()),
            Err(JsonError::DuplicateKey)
        ));
    }
}

#[test]
fn canonical_uses_utf8_key_order_and_keeps_number_spellings() -> Result<(), JsonError> {
    let doc = JsonValue::parse(r#"{"😀":-0,"\ue000":[1,1.0,1e0]}"#, &mut budget())?;
    assert_eq!(
        doc.canonical(&mut budget())?,
        "{\"\u{e000}\":[1,1.0,1e0],\"😀\":-0}"
    );
    Ok(())
}

#[test]
fn canonical_output_is_stable_and_lossless() -> Result<(), JsonError> {
    let doc = JsonValue::parse(
        r#" { "z" : [true,false,null, -9007199254740993.10E+99999,{},[]], "\u0061":"\/é\u0000\t\r\n\f\b\"\\\ud83d\ude80" } "#,
        &mut budget(),
    )?;
    let expected = r#"{"a":"/é\u0000\t\r\n\f\b\"\\🚀","z":[true,false,null,-9007199254740993.10E+99999,{},[]]}"#;
    let output = doc.canonical(&mut budget())?;
    assert_eq!(output, expected);
    assert_eq!(
        JsonValue::parse(&output, &mut budget())?.canonical(&mut budget())?,
        output
    );
    let number = doc
        .root()
        .get("z")
        .and_then(|a| a.element(3))
        .map(|v| v.kind());
    assert_eq!(
        number,
        Some(JsonKind::Number("-9007199254740993.10E+99999"))
    );
    assert_eq!(doc.root().field(0).map(|(key, _)| key), Some("a"));
    Ok(())
}

#[test]
fn budget_limits_apply_in_both_directions() -> Result<(), JsonError> {
    let value = JsonValue::parse("[{}]", &mut budget())?;
    for (bytes, steps, depth, error) in [
        (0, 100, 2, BudgetError::BytesExhausted),
        (1024, 0, 2, BudgetError::StepsExhausted),
        (1024, 100, 1, BudgetError::DepthExceeded),
    ] {
        let mut f = Fuel::new(bytes, steps, depth);
        assert_eq!(
            JsonValue::parse("[{}]", &mut f).err(),
            Some(JsonError::Budget(error))
        );
        assert_eq!(
            value.canonical(&mut Fuel::new(bytes, steps, depth)),
            Err(JsonError::Budget(error))
        );
        assert_eq!(f.depth(), 0);
    }
    Ok(())
}

#[test]
fn deep_parse_write_and_drop_use_no_recursion() -> Result<(), JsonError> {
    let n = 20_000;
    let input = format!("{}null{}", "[".repeat(n), "]".repeat(n));
    let mut f = Fuel::new(16 << 20, 1 << 20, n);
    let doc = JsonValue::parse(&input, &mut f)?;
    assert_eq!(doc.canonical(&mut f)?, input);
    Ok(())
}

#[test]
fn each_escape_choice_covers_its_controls_and_no_other_character() {
    let short = |c: char, escapes: Escapes| match c {
        '"' => Some(r#"\""#),
        '\\' => Some(r"\\"),
        '\t' => Some(r"\t"),
        '\n' => Some(r"\n"),
        '\r' => Some(r"\r"),
        '\u{8}' if escapes != Escapes::ControlsHex => Some(r"\b"),
        '\u{c}' if escapes != Escapes::ControlsHex => Some(r"\f"),
        _ => None,
    };
    let samples = ('\0'..='\u{101}').chain(['\u{2028}', '\u{fffe}', '\u{1f600}', char::MAX]);
    for c in samples {
        for escapes in [Escapes::Required, Escapes::Controls, Escapes::ControlsHex] {
            let hex = c < ' ' || escapes != Escapes::Required && c.is_control();
            let expected = match short(c, escapes) {
                Some(short) => short.to_owned(),
                None if hex => format!("\\u{:04x}", u32::from(c)),
                None => c.to_string(),
            };
            let mut out = "[".to_owned();
            push_string(&mut out, &format!("é{c}{c}/"), escapes);
            assert_eq!(
                out,
                format!("[\"é{expected}{expected}/\""),
                "{c:?} {escapes:?}"
            );
        }
    }
}

#[test]
fn the_first_error_of_a_sink_stops_the_escape_scan() {
    let mut seen = String::new();
    let result = escape("ab\ncd\nef", Escapes::Required, |piece| {
        if piece == "cd" {
            return Err("full");
        }
        seen.push_str(piece);
        Ok(())
    });
    assert_eq!((result, seen.as_str()), (Err("full"), r"ab\n"));
}

#[test]
fn source_ranges_preserve_escapes_spacing_and_member_order() {
    let bytes = br#"  { "z": [ 1, {"key":"\u0061"} ], "a": {} }  "#;
    let doc = JsonValue::parse_spanned(bytes, &mut budget()).unwrap();
    let root = doc.root();
    let values = root.get("z").unwrap();
    assert_eq!(
        &bytes[root.source_range().unwrap()],
        &bytes[2..bytes.len() - 2]
    );
    assert_eq!(
        &bytes[values.source_range().unwrap()],
        br#"[ 1, {"key":"\u0061"} ]"#
    );
    let text = values.element(1).unwrap().get("key").unwrap();
    assert_eq!(&bytes[text.source_range().unwrap()], br#""\u0061""#);
    assert_eq!(
        &bytes[root.get("a").unwrap().source_range().unwrap()],
        b"{}"
    );
    assert_eq!(
        JsonValue::parse_bytes(bytes, &mut budget())
            .unwrap()
            .root()
            .source_range(),
        None
    );
}
