use weavon_archive::xml::{self, XmlOptions, first_invalid_xml_char};
use weavon_plugin_sdk::Failure;

use super::{LIMITS, MAX_DEPTH, build, failure, parse, root_name};

#[test]
fn root_name_skips_the_prolog() {
    let head = br#"<?xml version="1.0"?><!-- a > b --><!DOCTYPE topic PUBLIC "-//OASIS//DTD DITA Topic//EN" "topic.dtd" [<!ENTITY e "x">]><?pi x?><xbrli:xbrl xmlns:xbrli="u">"#;
    assert_eq!(root_name(head), Ok(Some("xbrli:xbrl".to_owned())));
    assert_eq!(root_name(b"plain text"), Ok(None));
}

#[test]
fn deep_nesting_is_a_limit() {
    let deep = "<a>".repeat(MAX_DEPTH + 1);
    assert_eq!(parse(deep.as_bytes(), false).err(), Some(Failure::Limit));
    assert_eq!(parse(b"<a>", false).err(), Some(Failure::Malformed));
}

#[test]
fn text_with_declarations_goes_to_the_parser() {
    let text = "<!DOCTYPE a [<!ENTITY e 'x'>]><a>&e;</a>";
    assert!(build::build(text, false, LIMITS).is_ok_and(|tree| tree.is_none()));
    let document = parse(text.as_bytes(), false).expect("the text reads");
    assert_eq!(super::text(document.root()), "x");
}

/// Names of elements, parts of a tag, and parts between two tags. The first number of parts
/// of each list are correct in most places.
const NAMES: (usize, [&str; 14]) = (
    8,
    [
        "a",
        "b",
        "p:a",
        "q:b",
        "xml:a",
        "\u{E9}t\u{E9}",
        "p:\u{E9}",
        "a.b-c",
        "p:b:c",
        "xmlns:a",
        ":a",
        "p:",
        "1a",
        "-",
    ],
);
const ATTRIBUTES: (usize, [&str; 32]) = (
    18,
    [
        " x='1'",
        " y=\"2\"",
        "\n x = \"a > b\"",
        " p:x='1'",
        " q:x='2'",
        " p:y='3' q:y='4'",
        " xml:lang='en'",
        " xmlns='u'",
        " xmlns=''",
        " xmlns:p='u'",
        " xmlns:p=\"v\"",
        " xmlns:q='&#117;'",
        " xmlns:q='w&amp;w'",
        " xmlns:xml='http://www.w3.org/XML/1998/namespace'",
        " x='&lt;&#x41;&quot;'",
        " x='&nbsp;&hellip;'",
        " \u{E9}='1'",
        " x='\r\n'",
        " xmlns:p=''",
        " xmlns:='u'",
        " xmlns:xml='u'",
        " xmlns:xmlns='u'",
        " xmlns:p='http://www.w3.org/2000/xmlns/'",
        " x='&nosuch;'",
        " x='&amp'",
        " x='&a&amp;'",
        " x='<'",
        " x",
        " x=1",
        " 1x='1'",
        " x='1'y='2'",
        "/",
    ],
);
const TEXTS: (usize, [&str; 28]) = (
    18,
    [
        "text",
        " ",
        "\r\n",
        "a\rb\r\n",
        "&amp;",
        "&#65;",
        "&#x20;",
        "&nbsp;",
        "&eacute;",
        "<![CDATA[]]>",
        "<![CDATA[ ]]>",
        "<![CDATA[<a>&amp;\r\n]]>",
        "<!-- c -->",
        "<!-- c - - > -->",
        "<?pi x?>",
        "<?xml version='1.0'?>",
        "]]>",
        "\u{FEFF}",
        "<!DOCTYPE a>",
        "<!DOCTYPE a SYSTEM 'a>b'>",
        "&#0;",
        "&#xFFFFFFFF;",
        "&nosuch;",
        "&amp",
        "& ",
        "<![CDATA[",
        "<!-- a -- b -->",
        "<!-- a --->",
    ],
);

/// Makes texts from the parts. About half of them are XML.
struct Texts(u64);

impl Texts {
    fn below(&mut self, len: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % len
    }

    fn one_of<const N: usize>(
        &mut self,
        (correct, parts): &(usize, [&'static str; N]),
    ) -> &'static str {
        let is_any = self.below(32) == 0;
        parts[self.below(if is_any { N } else { *correct })]
    }

    fn next(&mut self) -> String {
        let mut text =
            ["", "\u{FEFF}", "<?xml version='1.0'?>\n<!DOCTYPE a>"][self.below(3)].to_owned();
        let mut open = Vec::new();
        if self.below(16) > 0 {
            text += "<r xmlns:p='u' xmlns:q='v'>";
            open.push("r");
        }
        for _ in 0..=self.below(12) {
            match self.below(8) {
                0..4 => {
                    let name = self.one_of(&NAMES);
                    text += &format!("<{name}");
                    for _ in 0..self.below(4) {
                        text += self.one_of(&ATTRIBUTES);
                    }
                    let end = ["/>", ">", "\n>"][self.below(3)];
                    text += end;
                    if end != "/>" {
                        open.push(name);
                    }
                }
                4..7 => text += self.one_of(&TEXTS),
                _ if open.len() > 1 => text += &format!("</{}>", open.pop().unwrap_or_default()),
                _ => {}
            }
        }
        if self.below(16) > 0 {
            text.extend(open.iter().rev().map(|name| format!("</{name} >")));
        }
        text
    }
}

#[test]
fn tree_is_the_tree_of_the_parser() {
    const TEXTS: usize = 40_000;
    let limits = weavon_archive::xml::XmlLimits {
        max_depth: 4,
        ..LIMITS
    };
    let mut texts = Texts(1);
    let mut trees = 0;
    for _ in 0..TEXTS {
        let text = texts.next();
        assert_eq!(first_invalid_xml_char(&text), None);
        for html_entities in [false, true] {
            let options = XmlOptions {
                html_entities,
                ..XmlOptions::default()
            };
            let expected = xml::parse(&text, &limits, options);
            let expected = expected.map(|document| document.root).map_err(failure);
            let tree = build::build(&text, html_entities, limits);
            let tree = tree.map(|tree| tree.expect("no text has declarations").root);
            trees += usize::from(tree.is_ok());
            assert_eq!(tree, expected, "{text}");
        }
    }
    assert!(trees > TEXTS / 10, "{trees} texts are correct");
}
