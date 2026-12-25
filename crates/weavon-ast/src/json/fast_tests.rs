use super::fast::{decode_meta_map, decode_pandoc};
use crate::json::decode::Decode;
use crate::json::{from_json, parse, to_json, value_from_json, value_to_json};
use crate::{Inline, MetaValue, OrderedMap, Pandoc, Text};

const H: &str = r#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":"#;

/// The document from the tape path, which the one-pass decoder must match.
fn tape<T: Decode>(text: &str) -> Option<T> {
    let (tree, _) = parse::parse(text, 1024).ok()?;
    T::decode(tree.root()).ok()
}

#[test]
fn reads_the_oracle_outputs_in_one_pass() {
    // The outputs of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> for the JSON cases of the conformance suite.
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
            if !stdout.starts_with("{\"pandoc-api-version\"") {
                continue;
            }
            let doc = decode_pandoc(stdout, 1024).unwrap_or_else(|| panic!("unit {name}"));
            assert_eq!(
                to_json(&doc),
                to_json(&tape::<Pandoc>(stdout).unwrap()),
                "unit {name}"
            );
            checked += 1;
        }
    }
    assert!(checked >= 550, "only {checked} units");
}

#[test]
fn white_space_and_escapes_take_the_general_paths() {
    let text = " {\"pandoc-api-version\" : [ 1 , 23 ] ,\n \"blocks\" : [ { \"t\" : \"Para\" , \"c\" : [ {\"t\":\"Str\",\"c\":\"a\\u00e9\\n\"} , { \"t\" : \"Space\" } , { \"t\" : \"Cite\" , \"c\" : [ [ { \"citationId\" : \"b\" , \"citationPrefix\" : [ ] , \"citationSuffix\" : [ ] , \"citationMode\" : { \"t\" : \"NormalCitation\" } , \"citationNoteNum\" : 1 , \"citationHash\" : 0 } ] , [ ] ] } ] } ] , \"meta\" : { \"k\" : { \"t\" : \"MetaBool\" , \"c\" : true } } }\n ";
    let doc = decode_pandoc(text, 1024).unwrap();
    assert_eq!(to_json(&doc), to_json(&tape::<Pandoc>(text).unwrap()));
    assert_eq!(
        to_json(&doc),
        r#"{"pandoc-api-version":[1,23,1,2],"meta":{"k":{"t":"MetaBool","c":true}},"blocks":[{"t":"Para","c":[{"t":"Str","c":"aé\n"},{"t":"Space"},{"t":"Cite","c":[[{"citationId":"b","citationPrefix":[],"citationSuffix":[],"citationMode":{"t":"NormalCitation"},"citationNoteNum":1,"citationHash":0}],[]]}]}]}"#
    );
}

#[test]
fn other_forms_go_to_the_tape_path() {
    // Each text is valid for Pandoc. The one-pass decoder refuses it, and
    // the tape path reads it.
    let valid = [
        format!(r#"{H}[{{"c":[],"t":"Para"}}]}}"#),
        format!(r#"{H}[{{"t":"Para","c":[],"x":1}}]}}"#),
        format!(r#"{H}[{{"t":"Para","c":[],"c":5}}]}}"#),
        format!(r#"{H}[{{"t":"Para","t":"Plain","c":[]}}]}}"#),
        format!(r#"{H}[{{"t":"HorizontalRule","c":5}}]}}"#),
        format!(r#"{H}[{{"t":"P\u0061ra","c":[]}}]}}"#),
        format!(r#"{H}[{{"t":"Para","c":[{{"t":"Space","c":[]}}]}}]}}"#),
        format!(
            r#"{H}[{{"t":"Table","c":[["",[],[]],[null,[]],[[{{"t":"AlignDefault","c":1}},{{"t":"ColWidthDefault"}}]],[["",[],[]],[]],[],[["",[],[]],[]]]}}]}}"#
        ),
        format!(r#"{H}[]}}"#).replacen('{', r#"{"x":1,"#, 1),
        format!(r#"{H}[],"meta":{{}}}}"#),
        r#"{"pandoc-api-version":[1,23],"meta":{"a":{"t":"MetaBool","c":true},"a":5},"blocks":[]}"#
            .to_owned(),
        format!(
            r#"{H}[{{"t":"Para","c":[{{"t":"Cite","c":[[{{"citationId":"k","citationId":"j","citationPrefix":[],"citationSuffix":[],"citationMode":{{"t":"NormalCitation"}},"citationNoteNum":1,"citationHash":0}}],[]]}}]}}]}}"#
        ),
        format!(
            r#"{H}[{{"t":"Para","c":[{{"t":"Cite","c":[[{{"citationId":"k","citationPrefix":[],"citationSuffix":[],"citationMode":{{"t":"NormalCitation"}},"citationNoteNum":1,"citationHash":0,"x":1}}],[]]}}]}}]}}"#
        ),
        format!(
            r#"{H}[{{"t":"Para","c":[{{"t":"Cite","c":[[{{"citationHash":0,"citationId":"k","citationMode":{{"t":"NormalCitation"}},"citationNoteNum":1,"citationPrefix":[],"citationSuffix":[]}}],[]]}}]}}]}}"#
        ),
    ];
    for text in &valid {
        assert!(decode_pandoc(text, 1024).is_none(), "{text}");
        let doc = from_json(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        assert_eq!(
            to_json(&doc),
            to_json(&tape::<Pandoc>(text).unwrap()),
            "{text}"
        );
    }
}

#[test]
fn invalid_text_goes_to_the_tape_path() {
    let invalid = [
        format!(r#"{H}[]}} x"#),
        format!(r#"{H}[]"#),
        format!(r#"{H}[{{"t":"Para","c":[]}},]}}"#),
        format!(r#"{H}[{{"t":"Para"}}]}}"#),
        format!(r#"{H}[{{"t":"Nonsense","c":[]}}]}}"#),
        format!(r#"{H}[{{"t":"Header","c":[1,["",[],[]]]}}]}}"#),
        format!(r#"{H}[{{"t":"Header","c":[1.5,["",[],[]],[]]}}]}}"#),
        format!(r#"{H}[{{"t":"Header","c":[01,["",[],[]],[]]}}]}}"#),
        format!(r#"{H}[{{"t":"Para","c":[{{"t":"Str","c":"a\qb"}}]}}]}}"#),
        format!(r#"{H}[{{"t":"Para","c":[{{"t":"Str","c":ab"}}]}}]}}"#),
        format!(r#"{H}[{{"t":"Para","c":[{{"t":"Math","c":[{{"t":"InlineMath"}},a\n"]}}]}}]}}"#),
        format!("{H}[{{\"t\":\"Para\",\"c\":[{{\"t\":\"Str\",\"c\":\"a\u{1}\"}}]}}]}}"),
        format!(r#"{H}[{{"t":"Para","c":[{{"t":"Str","c":"\ud83d"}}]}}]}}"#),
        r#"{"pandoc-api-version":[1,22],"meta":{},"blocks":[]}"#.to_owned(),
        r#"{"pandoc-api-version":[1],"meta":{},"blocks":[]}"#.to_owned(),
        r#"{"pandoc-api-version":null,"meta":{},"blocks":[]}"#.to_owned(),
        r#"{"pandoc-api-version":[1,23],"blocks":[]}"#.to_owned(),
        r#"{"meta":{},"blocks":[]}"#.to_owned(),
        r#"{"pandoc-api-version":[1,23],"meta":[],"blocks":[]}"#.to_owned(),
        "[]".to_owned(),
        String::new(),
    ];
    for text in &invalid {
        assert!(decode_pandoc(text, 1024).is_none(), "{text}");
        assert!(from_json(text).is_err(), "{text}");
    }
}

#[test]
fn the_depth_limit_sends_deep_text_to_the_tape_path() {
    let nested = |levels: usize| {
        format!(
            "{H}[{}{{\"t\":\"HorizontalRule\"}}{}]}}",
            r#"{"t":"BlockQuote","c":["#.repeat(levels),
            "]}".repeat(levels)
        )
    };
    // Each level adds an object and an array; the document adds two levels.
    assert!(decode_pandoc(&nested(62), 1024).is_some());
    assert!(decode_pandoc(&nested(63), 1024).is_none());
    assert!(from_json(&nested(63)).is_ok());
    assert!(decode_pandoc(&nested(2), 6).is_none());
    assert!(decode_pandoc(&nested(2), 7).is_some());
}

#[test]
fn malformed_str_prefix_matches_tape_error() {
    let malformed = format!(r#"{H}[{{"t":"Para","c":[{{"t":"Str,"c": "x"}}]}}]}}"#);
    assert!(decode_pandoc(&malformed, 1024).is_none());

    let via_from_json = from_json(&malformed).unwrap_err();
    let via_tape = crate::json::JsonError::from_parse(parse::parse(&malformed, 1024).unwrap_err());
    assert_eq!(via_from_json, via_tape);

    let valid = format!(r#"{H}[{{"t":"Para","c":[{{"t":"Str","c":"x"}}]}}]}}"#);
    let fast_doc = decode_pandoc(&valid, 1024).expect("valid Str uses fast path");
    assert_eq!(
        to_json(&fast_doc),
        to_json(&tape::<Pandoc>(&valid).unwrap())
    );
}

type MetaMap = OrderedMap<MetaValue>;

#[test]
fn an_ordered_map_keeps_the_key_order_of_the_text() {
    let text = r#"{"z":{"t":"MetaBool","c":true},"a\"b":{"t":"MetaString","c":"x"},"":{"t":"MetaInlines","c":[]}}"#;
    let map: MetaMap = value_from_json(text).unwrap();
    assert!(map.keys().eq(["z", "a\"b", ""]));
    assert_eq!(value_to_json(&map), text);
    assert_eq!(value_to_json(&MetaMap::new()), "{}");
    assert_eq!(value_from_json::<MetaMap>(" { } ").unwrap(), MetaMap::new());

    let numbers = r#"{"b":[2,3],"a":[]}"#;
    let lists: OrderedMap<Vec<i64>> = value_from_json(numbers).unwrap();
    assert_eq!(lists["b"], [2, 3]);
    assert_eq!(value_to_json(&lists), numbers);
}

#[test]
fn the_last_of_two_equal_keys_wins_in_an_ordered_map() {
    let expected = r#"{"a":{"t":"MetaBool","c":false},"b":{"t":"MetaBool","c":true}}"#;
    let entry = |key: &str, value: &str| format!(r#""{key}":{value}"#);
    let (yes, no) = (
        r#"{"t":"MetaBool","c":true}"#,
        r#"{"t":"MetaBool","c":false}"#,
    );
    for first in [yes, "5"] {
        let entries = [entry("a", first), entry("b", yes), entry("\\u0061", no)];
        let text = format!("{{{}}}", entries.join(","));
        let map: MetaMap = value_from_json(&text).unwrap();
        assert_eq!(value_to_json(&map), expected);
    }
}

#[test]
fn an_ordered_map_gives_the_errors_of_a_map() {
    let error = |text| value_from_json::<MetaMap>(text).unwrap_err().to_string();
    assert_eq!(
        error("[]"),
        "Error in $: parsing Map ~Text failed, expected Object, but encountered Array"
    );
    let text = r#"{"a":{"t":"MetaBool","c":true},"k":{"t":"MetaBool","c":1}}"#;
    assert_eq!(
        error(text),
        "Error in $.k: expected Bool, but encountered Number"
    );
    assert_eq!(error("{} x"), "Trailing garbage");
}

#[test]
fn both_decoders_read_the_text_of_random_ordered_maps() {
    struct Random(u64);
    impl Random {
        fn below(&mut self, limit: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (self.0 >> 33) as usize % limit
        }

        fn text(&mut self) -> Text {
            let parts = ["a", "Z", "\"", "\\", "\n", "\u{1}", "é", "\u{1f600}", "0"];
            (0..self.below(12))
                .map(|_| parts[self.below(parts.len())])
                .collect()
        }

        fn map(&mut self, depth: usize) -> Vec<(Text, MetaValue)> {
            let count = [0, 1, 5, 16, 17, 60][self.below(6)];
            let mut keys = std::collections::HashSet::new();
            let mut entries = Vec::new();
            for _ in 0..count {
                let key = self.text();
                if keys.insert(key.clone()) {
                    entries.push((key, self.value(depth)));
                }
            }
            entries
        }

        fn value(&mut self, depth: usize) -> MetaValue {
            match self.below(if depth == 0 { 3 } else { 5 }) {
                0 => MetaValue::MetaBool(self.below(2) == 0),
                1 => MetaValue::MetaString(self.text()),
                2 => MetaValue::MetaInlines(vec![Inline::Str(self.text()), Inline::Space]),
                3 => {
                    MetaValue::MetaList((0..self.below(4)).map(|_| self.value(depth - 1)).collect())
                }
                _ => MetaValue::MetaMap(self.map(depth - 1).into_iter().collect()),
            }
        }
    }

    let mut random = Random(5);
    for _ in 0..400 {
        let entries = random.map(2);
        let map: MetaMap = entries.iter().cloned().collect();
        let text = value_to_json(&map);
        let fast = decode_meta_map(&text, 1024).unwrap();
        assert!(
            fast.iter()
                .eq(entries.iter().map(|(key, value)| (key, value)))
        );
        assert_eq!(tape::<MetaMap>(&text).unwrap(), fast);
        assert_eq!(value_to_json(&fast), text);
    }
}
