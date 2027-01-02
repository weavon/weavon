extern crate std;

use super::*;
use std::{string::ToString as _, thread_local};

thread_local! {
    /// The bytes that the parser moved over, for the tests of linear work.
    pub(super) static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

const MAX_DEPTH: usize = 256;

fn parse(input: &str) -> Result<XmlElement, String> {
    parse_document(input, MAX_DEPTH, |text| format!("{text:?}"))
}

fn element(input: &str) -> XmlElement {
    parse(input).unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn the_tree_has_attributes_text_and_elements_in_order() {
    let root = element(
        "<?xml version=\"1.0\"?>\n<a x='1' y=\"&lt;&#65;&#x42;\">t<b/>u<!-- c --><![CDATA[<&>]]></a>\n",
    );
    let empty = XmlElement {
        name: "b".into(),
        ..XmlElement::default()
    };
    assert_eq!(
        root,
        XmlElement {
            name: "a".into(),
            attributes: std::vec![("x".into(), "1".into()), ("y".into(), "<AB".into())],
            children: std::vec![
                XmlNode::Text("t".into()),
                XmlNode::Element(empty),
                XmlNode::Text("u<&>".into()),
            ],
        }
    );
    assert_eq!(root.text(), "tu<&>");
    assert_eq!(root.elements().count(), 1);
    assert_eq!(root.children_named("b").count(), 1);
    assert_eq!((root.attr("x"), root.attr("z")), (Some("1"), None));
    assert_eq!(root.attr_or_empty("z"), "");
}

#[test]
fn internal_entities_expand_in_text_and_attributes() {
    let root = element(
        "<!DOCTYPE l [\n<!ENTITY a \"x&#34;\">\n<!ENTITY b \"[&a;]\">\n<!ENTITY % p \"q\">\n<!ELEMENT l ANY>\n]>\n<l v=\"&b;&b;\">&a;</l>",
    );
    assert_eq!(root.attr("v"), Some("[x\"][x\"]"));
    assert_eq!(root.text(), "x\"");
    let root = element("<!DOCTYPE s [<!ENTITY a 'x'><!ENTITY b '&a;y&#65;&amp;'>]><a t='&b;'/>");
    assert_eq!(root.attr("t"), Some("xyA&"));
}

#[test]
fn entities_with_markup_go_on_the_element_stack() {
    let root =
        element("<!DOCTYPE s [<!ENTITY f '<c v=\"q\"/>'><!ENTITY e \"&f;<d/>\">]><a>&e;</a>");
    let names: Vec<&str> = root.elements().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["c", "d"]);
    assert_eq!(root.elements().next().and_then(|c| c.attr("v")), Some("q"));
    let root = element("<!DOCTYPE s [<!ENTITY f 'y'><!ENTITY e '<c v=\"&f;\"/>'>]><a>&e;</a>");
    assert_eq!(root.elements().next().and_then(|c| c.attr("v")), Some("y"));
}

#[test]
fn white_space_in_an_attribute_becomes_a_space_except_from_a_reference() {
    for (source, value) in [
        ("<a v='1\t2\n3\r\n4'/>", "1 2 3 4"),
        ("<a v='1&#9;2'/>", "1\t2"),
        ("<!DOCTYPE a [<!ENTITY t '&#009;'>]><a v='&t;x'/>", "\tx"),
        ("<!DOCTYPE a [<!ENTITY t '\t'>]><a v='&t;x'/>", " x"),
    ] {
        assert_eq!(element(source).attr("v"), Some(value), "{source:?}");
    }
}

#[test]
fn errors_have_the_places_and_the_words_of_pandoc() {
    let cases = [
        ("<language", "1:10: unexpected end of input in start tag"),
        (
            "<language name=\"X\" ",
            "1:20: expected a name, found end of input",
        ),
        ("<language x>", "1:12: expected '=' after attribute name"),
        ("<language x=1/>", "1:13: expected a quoted attribute value"),
        ("<language x=\"1", "1:15: unexpected end of input"),
        (
            "<language x='<'/>",
            "1:14: '<' is not allowed in attribute values",
        ),
        ("<language x='1' x='2'/>", "1:22: duplicate attribute 'x'"),
        ("<", "1:2: expected a name, found end of input"),
        ("<1>", "1:2: expected a name"),
        ("<!-- x", "1:7: unterminated comment"),
        (
            "<!-- a -- b --><a/>",
            "1:8: '--' is not allowed inside a comment",
        ),
        (
            "<language\nname=\"X\"",
            "2:9: unexpected end of input in start tag",
        ),
        ("<a>", "1:4: unexpected end of input: unclosed element"),
        (
            "<a></b>",
            "1:6: mismatched end tag: expected </a>, found </b>",
        ),
        (
            "<a><b></a>",
            "1:9: mismatched end tag: expected </b>, found </a>",
        ),
        ("", "1:1: expected the root element"),
        ("   \n  ", "2:3: expected the root element"),
        ("hello", "1:1: expected the root element"),
        (
            "<a/>trailing",
            "1:5: unexpected content after the root element",
        ),
        ("<a/><b/>", "1:5: unexpected content after the root element"),
        (
            "<?xml version=\"1.0\"",
            "1:20: expected '?>' at end of XML declaration",
        ),
        ("<?pi foo", "1:9: unterminated processing instruction"),
        ("<a><![CDATA[foo</a>", "1:20: unterminated CDATA section"),
        ("<a>]]></a>", "1:4: ']]>' is not allowed in character data"),
        (
            "<!DOCTYPE language",
            "1:19: expected '>' at end of document type declaration",
        ),
        (
            "<!DOCTYPE a [<!ENTITY e '1'>",
            "1:29: expected ']' at end of internal subset",
        ),
        (
            "<!DOCTYPE a [bad]><a/>",
            "1:14: expected a markup declaration in the internal subset",
        ),
        ("<a>&nope;</a>", "1:10: undeclared entity 'nope'"),
        ("<a>&amp</a>", "1:8: expected ';' after entity reference"),
        (
            "<a>&#xZZ;</a>",
            "1:7: expected digits in character reference",
        ),
        ("<a>&#65</a>", "1:8: expected ';' after character reference"),
        (
            "<a>&#0;</a>",
            "1:8: character reference to illegal character #0",
        ),
        (
            "<a>&#xD800;</a>",
            "1:12: character reference to illegal character #55296",
        ),
        (
            "<a>&#xFFFE;</a>",
            "1:12: character reference to illegal character #65534",
        ),
        (
            "<a>&#x110000;</a>",
            "1:14: character reference to illegal character #1114112",
        ),
        ("<a></a", "1:7: expected '>' at end of end tag"),
        ("<a></a x>", "1:8: expected '>' at end of end tag"),
        ("<a!>", "1:3: expected whitespace, '>' or '/>' in start tag"),
        (
            "<a x='1'y='2'/>",
            "1:9: expected whitespace, '>' or '/>' in start tag",
        ),
        ("<language / >", "1:11: expected '>' or '/>'"),
        ("<!", "1:1: expected '<!--' or '<![CDATA['"),
        ("<a><!", "1:4: expected '<!--' or '<![CDATA['"),
        ("<aé", "1:4: unexpected end of input in start tag"),
        ("\t<language", "1:11: unexpected end of input in start tag"),
        ("<!-- c -->", "1:11: expected the root element"),
        ("</a>", "1:3: expected the root element"),
        ("<a/><!-- x", "1:11: unterminated comment"),
        ("<a t='&e;'/>", "1:10: undeclared entity 'e'"),
        (
            "<!DOCTYPE a><!DOCTYPE a><a/>",
            "1:13: expected '<!--' or '<![CDATA['",
        ),
        (
            "<!-- --><?xml version='1.0'?><a/>",
            "1:14: the XML declaration is only allowed at the very start of the document",
        ),
        ("<“>", "1:3: character '\\8220' cannot start a name"),
        (
            "<a>&#99999999999;</a>",
            "1:18: character reference to illegal character #1114112",
        ),
        (
            "<!DOCTYPE s [<!ENTITY a '&b;'><!ENTITY b '&a;'>]><a>&a;</a>",
            "1:56: in entity 'a': in entity 'b': recursive reference to entity 'a'",
        ),
        (
            "<!DOCTYPE s [<!-- <!ENTITY e 'x'> -->]><a>&e;</a>",
            "1:46: undeclared entity 'e'",
        ),
        (
            "<!DOCTYPE s [<!ENTITY e 'p<![CDATA[x]]>r'>]><a t='[&e;]'/>",
            "1:55: in entity 'e': '<' is not allowed in attribute values",
        ),
        (
            "<!DOCTYPE s [<!ENTITY e\"x\">]><a/>",
            "1:24: expected whitespace",
        ),
        (
            "<!DOCTYPE s PUBLIC '[' 'x'><a/>",
            "1:23: invalid public identifier: \"[\"",
        ),
    ];
    for (input, message) in cases {
        assert_eq!(parse(input), Err(message.to_string()), "{input:?}");
    }
}

#[test]
fn attribute_values_reject_lt_bare_amp_and_bad_references() {
    for value in ["a<b", "a & b", "&#0;", "&#xD800;", "&#xZ;", "&;", "&#;"] {
        let input = format!("<a x='1' b='{value}'/>");
        assert!(parse(&input).is_err(), "{value}");
    }
}

#[test]
fn nesting_and_expansion_have_limits() {
    let quote = |text: &str| text.to_owned();
    let deep = format!("{}{}", "<g>".repeat(5), "</g>".repeat(5));
    assert!(parse_document(&deep, 5, quote).is_ok());
    let error = parse_document(&deep, 4, quote).err().unwrap_or_default();
    assert!(error.contains("nested deeper than 4 levels"), "{error}");
    let mut dtd = String::from("<!DOCTYPE a [<!ENTITY e0 \"xxxxxxxxxx\">");
    for i in 1..12 {
        let references = format!("&e{};", i - 1).repeat(8);
        dtd.push_str(&format!("<!ENTITY e{i} \"{references}\">"));
    }
    dtd.push_str("]><a>&e11;</a>");
    let error = parse(&dtd).err().unwrap_or_default();
    assert!(error.contains("add more than 16777216 bytes"), "{error}");
}

#[test]
fn deep_nesting_gives_an_error_on_a_small_stack() {
    let done = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            for n in [10_000, 100_000] {
                assert!(parse(&"<a>".repeat(n)).is_err());
            }
            let ok = format!("{}{}", "<a>".repeat(MAX_DEPTH), "</a>".repeat(MAX_DEPTH));
            assert!(parse(&ok).is_ok());
        })
        .map(|thread| thread.join().is_ok());
    assert_eq!(done.ok(), Some(true));
}

/// The work of the parser for one input, in counted steps.
fn steps(text: &str) -> usize {
    STEPS.with(|steps| steps.set(0));
    let _ = parse(text);
    STEPS.with(std::cell::Cell::get)
}

#[test]
fn repeated_constructs_take_linear_work() {
    const BODY: &str = "<style><citation><layout/></citation></style>";
    let constructs: [fn(usize) -> String; 16] = [
        |n| {
            let attributes: String = (0..n).map(|i| format!(" k{i}='v'")).collect();
            format!("<a{attributes}/>")
        },
        |n| format!("<a>{}</a>", "<b/>".repeat(n)),
        |n| format!("<a>{}</a>", "<!-- c -->".repeat(n)),
        |n| format!("<a>{}</a>", "&amp;x".repeat(n)),
        |n| format!("<!DOCTYPE a [<!ENTITY e 'xy'>]><a>{}</a>", "&e;".repeat(n)),
        |n| format!("<a>{}", "<!-- ".repeat(n)),
        |n| format!("<list>{}</list>", "<item>a</item> ".repeat(n)),
        |n| {
            let entities: String = (0..n).map(|i| format!("<!ENTITY e{i:05} 'x'>")).collect();
            let references: String = (0..n).map(|i| format!("&e{i:05};")).collect();
            format!("<!DOCTYPE a [{entities}]><a>{references}</a>")
        },
        |n| {
            format!(
                "<!DOCTYPE s [{}{}]>{BODY}",
                "<!ENTITY".repeat(n),
                " x>".repeat(n)
            )
        },
        |n| {
            let parts: String = (0..n)
                .map(|i| format!("<!ENTITY e{i} 'v'><!-- c --><!ELEMENT a ANY>"))
                .collect();
            format!("<!DOCTYPE s [{parts}]>{BODY}")
        },
        |n| format!("<!DOCTYPE s [{}--> ]>{BODY}", "<!-- a -> ".repeat(n)),
        |n| format!("<!DOCTYPE s [{} < ]>{BODY}", "<!-- 'a' --> ".repeat(n)),
        |n| format!("<!DOCTYPE s [{} < ]>{BODY}", "<!--'--><!--\"-->".repeat(n)),
        |n| format!("<!DOCTYPE s [{} < ]>{BODY}", "<!-- '\"--> \" ".repeat(n)),
        |n| {
            let parts = "<!-- a --><!ENTITY f 'v'>".repeat(n);
            format!("<!DOCTYPE s [{parts} < ]>{BODY}")
        },
        |n| {
            let (open, close) = ("<!-- \" -> ".repeat(n), "'-->".repeat(n));
            format!("<!DOCTYPE s [{open}{close} ]>{BODY}")
        },
    ];
    for (index, make) in constructs.into_iter().enumerate() {
        for text in [make(1_000), make(4_000)] {
            let steps = steps(&text);
            assert!(steps <= 2 * text.len(), "{index}: {steps} {}", text.len());
        }
    }
}
