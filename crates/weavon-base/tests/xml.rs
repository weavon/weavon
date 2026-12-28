//! The XML character rules, the reader and the writer.

use std::borrow::Cow;
use weavon_base::xml::{
    XmlError, XmlEvent, XmlReader, XmlWriter, is_char, is_name_char, is_name_start, is_space,
};
use weavon_base::{BudgetError, Fuel};

fn budget() -> Fuel {
    Fuel::new(4 << 20, 8 << 20, 128)
}
fn check(input: &str, fuel: &mut Fuel) -> Result<(), XmlError> {
    XmlReader::new(input, fuel).try_for_each(|e| e.map(|_| ()))
}

#[test]
fn comments_cdata_and_processing_instructions_are_opaque() -> Result<(), XmlError> {
    let xml = "\u{feff}<?xml version = '1.0' encoding=\"utf-8\" standalone='no'?>\n<!--<fake/> &x;--><é xmlns:x='u'><?t </é> ?><![CDATA[<a>&oops;]]><x:b/></é><!--end-->";
    let events = XmlReader::new(xml, &mut budget()).collect::<Result<Vec<_>, _>>()?;
    assert_eq!(events.len(), 8);
    assert_eq!(
        events[0],
        XmlEvent::Declaration {
            standalone: Some(false)
        }
    );
    assert_eq!(events[1], XmlEvent::Comment(Cow::Borrowed("<fake/> &x;")));
    assert!(matches!(
        &events[2],
        XmlEvent::Start {
            name: "é",
            empty: false,
            ..
        }
    ));
    assert_eq!(
        events[3],
        XmlEvent::ProcessingInstruction {
            target: "t",
            data: Cow::Borrowed("</é> ")
        }
    );
    assert_eq!(events[4], XmlEvent::Cdata(Cow::Borrowed("<a>&oops;")));
    assert!(matches!(
        &events[5],
        XmlEvent::Start {
            name: "x:b",
            empty: true,
            ..
        }
    ));
    assert_eq!(events[6], XmlEvent::End("é"));
    assert_eq!(events[7], XmlEvent::Comment(Cow::Borrowed("end")));
    Ok(())
}

#[test]
fn reference_and_literal_whitespace_rules_differ() -> Result<(), XmlError> {
    let input = "<p z='&#9;&#10;&#xD;' a='\t\r\n\r\n'>\r\n\r&amp;&lt;&gt;&quot;&apos;&#x1f680;&#65;&#13;</p>";
    let events = XmlReader::new(input, &mut budget()).collect::<Result<Vec<_>, _>>()?;
    let XmlEvent::Start { attributes, .. } = &events[0] else {
        return Err(XmlError::Syntax);
    };
    assert_eq!(attributes[0].name, "a");
    assert_eq!(attributes[0].value, "   ");
    assert_eq!(attributes[1].value, "\t\n\r");
    assert_eq!(events[1], XmlEvent::Text(Cow::Borrowed("\n\n&<>\"'🚀A\r")));
    Ok(())
}

#[test]
fn reader_checks_lexical_attribute_names() {
    let same_namespace = "<r xmlns:a='urn:same' xmlns:b='urn:same' a:k='1' b:k='2'/>";
    assert_eq!(check(same_namespace, &mut budget()), Ok(()));
    assert_eq!(
        check("<r xmlns:a='urn:same' a:k='1' a:k='2'/>", &mut budget()),
        Err(XmlError::DuplicateAttribute)
    );
}

#[test]
fn refuses_bad_markup_and_incomplete_documents() {
    for bad in [
        "",
        " \n",
        "text",
        "<x/>x",
        "<x/> <x/>",
        "<a><b></a>",
        "<a>",
        "</a>",
        "<1/>",
        "<\u{300}a/>",
        "<\u{37e}/>",
        "<\u{f0000}/>",
        "<a/><!----->",
        "<!--bad--hi--><a/>",
        "<a><!--</a>",
        "<a>]]></a>",
        "<![CDATA[hi]]><r/>",
        "<a><![CDATA[broken</a>",
        "<a><!CDATA[abc]]></a>",
        "<a><![CDATA[\u{ffff}]]></a>",
        "<a>bad\u{1}</a>",
        "<a><!--\0--></a>",
        "<!DOCTYPE a><a/>",
        "<!DOCTYPE a [<!ENTITY x '&x;'>]><a>&x;</a>",
        "<a b=1/>",
        "<a x='1'x='2'/>",
        "<a x='1' x='1'/>",
        "<a x='<bad>'/>",
        "<a a='&bad;'/>",
        "<r / >",
        "<r></r x>",
        "<?xml?><r/>",
        "<?xml version='1.1'?><r/>",
        " <?xml version='1.0'?><r/>",
        "<?XML v?><r/>",
        "<r><?xml version='1.0'?></r>",
        "<?xml version='1.0' standalone='no' encoding='UTF-8'?><r/>",
        "<?xml version='1.0' encoding='UTF-16'?><r/>",
        "<r><?a!?></r>",
        "<r><?a \u{b}?></r>",
    ] {
        assert!(check(bad, &mut budget()).is_err(), "{bad:?}");
    }
    for reference in [
        "&",
        "&AMP;",
        "&unknown;",
        "&amp",
        "&;",
        "&#;",
        "&#x;",
        "&#0;",
        "&#xD800;",
        "&#11;",
        "&#xFFFE;",
        "&#1114112;",
        "&#999999999999999999999;",
        "&#-1;",
        "&#x+1;",
        "&#X41;",
    ] {
        let xml = format!("<r>{reference}</r>");
        assert!(check(&xml, &mut budget()).is_err(), "{reference}");
    }
}

#[test]
fn processing_stops_on_the_first_error() {
    let mut f = Fuel::new(1024, 4, 1);
    let mut reader = XmlReader::new("<a/> and junk", &mut f);
    assert!(matches!(
        reader.next(),
        Some(Ok(XmlEvent::Start { empty: true, .. }))
    ));
    assert_eq!(
        reader.next(),
        Some(Err(XmlError::Budget(BudgetError::StepsExhausted)))
    );
    assert_eq!(reader.next(), None);
}

#[test]
fn depth_and_attribute_growth_are_bounded() -> Result<(), XmlError> {
    let mut f = Fuel::new(1024, 1024, 1);
    assert_eq!(
        check("<r><a/></r>", &mut f),
        Err(XmlError::Budget(BudgetError::DepthExceeded))
    );
    let mut input = String::from("<r");
    for i in (0..5000).rev() {
        input.push_str(&format!(" common_prefix_{i}='é'"));
    }
    input.push_str("/>");
    check(&input, &mut budget())?;
    assert_eq!(
        check(&input, &mut Fuel::new(4096, 1 << 20, 1)),
        Err(XmlError::Budget(BudgetError::BytesExhausted))
    );
    input.insert_str(input.len() - 2, " common_prefix_4000='x'");
    assert_eq!(
        check(&input, &mut budget()),
        Err(XmlError::DuplicateAttribute)
    );
    let name = "x".repeat(50000);
    let xml = format!("<{name}></{name}>");
    check(&xml, &mut Fuel::new(32, 200000, 1))?;
    Ok(())
}

#[test]
fn safe_writer_round_trips_text_and_attributes() -> Result<(), XmlError> {
    let value = "</x>\"' &amp;\t\n\r🚀]]>";
    let mut f = budget();
    let mut writer = XmlWriter::new(&mut f);
    writer.comment("start\n")?;
    writer.start("doc", &[("z", "1"), ("a", value)])?;
    writer.text(value)?;
    writer.empty("e", &[])?;
    writer.cdata("<x>\n&")?;
    writer.end("doc")?;
    let xml = writer.finish()?;
    let events = XmlReader::new(&xml, &mut f).collect::<Result<Vec<_>, _>>()?;
    let XmlEvent::Start { attributes, .. } = &events[1] else {
        return Err(XmlError::Syntax);
    };
    assert_eq!(events[0], XmlEvent::Comment(Cow::Borrowed("start\n")));
    assert_eq!(attributes[0].value, value);
    assert_eq!(events[2], XmlEvent::Text(Cow::Borrowed(value)));
    assert_eq!(events[4], XmlEvent::Cdata(Cow::Borrowed("<x>\n&")));
    Ok(())
}

#[test]
fn writer_rejects_carriage_returns_in_literal_sections() -> Result<(), XmlError> {
    for value in ["a\rb", "a\r\nb"] {
        let mut f = budget();
        let mut comment = XmlWriter::new(&mut f);
        let mut g = budget();
        let mut cdata = XmlWriter::new(&mut g);
        cdata.start("r", &[])?;
        let invalid = Err(XmlError::InvalidCharacter);
        assert_eq!(
            (comment.comment(value), cdata.cdata(value)),
            (invalid, invalid)
        );
        assert_eq!(comment.finish(), Err(XmlError::InvalidCharacter));
        assert_eq!(cdata.finish(), Err(XmlError::InvalidCharacter));
    }
    Ok(())
}

#[test]
fn writer_refuses_partial_or_invalid_output() -> Result<(), XmlError> {
    for i in 0..10 {
        let mut f = budget();
        let mut w = XmlWriter::new(&mut f);
        w.start("a", &[])?;
        let result = match i {
            0 => w.empty("x>", &[]),
            1 => w.text("\u{1}"),
            2 => w.empty("b", &[("a", ""), ("a", "")]),
            3 => w.end("b"),
            4 => w.comment("--"),
            5 => w.cdata("]]>"),
            6 => {
                w.end("a")?;
                w.empty("another", &[])
            }
            7 => w.empty("e", &[("xmlns\u{0}", "")]),
            8 => w.empty("e", &[("x", "\u{b}")]),
            _ => w.comment("bad-"),
        };
        assert!(result.is_err());
        assert_eq!(w.finish().err(), result.err());
    }
    let mut f = budget();
    assert_eq!(XmlWriter::new(&mut f).finish(), Err(XmlError::MissingRoot));
    let mut w = XmlWriter::new(&mut f);
    w.start("a", &[])?;
    assert_eq!(w.finish(), Err(XmlError::UnclosedTag));
    for (bytes, steps, depth, error) in [
        (0, 10, 1, BudgetError::BytesExhausted),
        (32, 0, 1, BudgetError::StepsExhausted),
        (32, 100, 0, BudgetError::DepthExceeded),
    ] {
        assert_eq!(
            XmlWriter::new(&mut Fuel::new(bytes, steps, depth)).empty("a", &[]),
            Err(XmlError::Budget(error))
        );
    }
    Ok(())
}

/// The first and the last character of each range that XML 1.0 gives.
const CHAR: &[(u32, u32)] = &[
    (0x9, 0xa),
    (0xd, 0xd),
    (0x20, 0xd7ff),
    (0xe000, 0xfffd),
    (0x1_0000, 0x10_ffff),
];
const NAME_START: &[(u32, u32)] = &[
    (0x3a, 0x3a),
    (0x41, 0x5a),
    (0x5f, 0x5f),
    (0x61, 0x7a),
    (0xc0, 0xd6),
    (0xd8, 0xf6),
    (0xf8, 0x2ff),
    (0x370, 0x37d),
    (0x37f, 0x1fff),
    (0x200c, 0x200d),
    (0x2070, 0x218f),
    (0x2c00, 0x2fef),
    (0x3001, 0xd7ff),
    (0xf900, 0xfdcf),
    (0xfdf0, 0xfffd),
    (0x1_0000, 0xe_ffff),
];
const NAME_MORE: &[(u32, u32)] = &[
    (0x2d, 0x2e),
    (0x30, 0x39),
    (0xb7, 0xb7),
    (0x300, 0x36f),
    (0x203f, 0x2040),
];

#[test]
fn the_character_rules_hold_for_each_scalar_value() {
    let within = |c: char, ranges: &[(u32, u32)]| {
        ranges
            .iter()
            .any(|&(first, last)| (first..=last).contains(&u32::from(c)))
    };
    for c in '\0'..=char::MAX {
        assert_eq!(is_char(c), within(c, CHAR), "{c:?}");
        assert_eq!(is_name_start(c), within(c, NAME_START), "{c:?}");
        let more = within(c, NAME_START) || within(c, NAME_MORE);
        assert_eq!(is_name_char(c), more, "{c:?}");
    }
    for byte in 0..=u8::MAX {
        assert_eq!(is_space(byte), b" \t\r\n".contains(&byte), "{byte:#x}");
    }
}
