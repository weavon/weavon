//! Namespaces, exact edits and budgets of the XML layer.

use weavon_opc_kernel::{
    BudgetError, Error, Fuel, Result,
    xml_ns::{Kind, XML, XmlDoc},
};

fn fuel() -> Fuel {
    Fuel::new(10 << 20, 10 << 20, 100)
}
#[test]
fn invalid_namespace_bindings_are_rejected() {
    for s in [
        "<p:a/>",
        "<a p:x='x'/>",
        "<a xmlns:xml='xyz'/>",
        "<a xmlns:xmlns='xyz'/>",
        "<a xmlns:p=''/>",
        "<xmlns:a/>",
        "<a:b:c/>",
        "<a:1 xmlns:a='x'/>",
        "<a xmlns='http://www.w3.org/XML/1998/namespace'/>",
        "<a xmlns:b='http://www.w3.org/2000/xmlns/'/>",
        "<a xmlns:b='http://www.w3.org/XML/1998/namespace'/>",
        "<a><x xmlns:p='x'/><p:b/></a>",
        "<?a:b?><r/>",
    ] {
        assert_eq!(
            XmlDoc::parse(s.as_bytes(), &mut fuel()).map(drop),
            Err(Error::Namespace),
            "{s}"
        );
    }
}
#[test]
fn namespace_scopes_decoded_aliases_and_default_attributes() -> Result<()> {
    let d=XmlDoc::parse(br#"<r xmlns="one" xmlns:x="x&amp;y" a="n" x:a="m" xml:space="preserve"><x:t xmlns:x="two"/><x:t/><t xmlns=""/></r>"#,&mut fuel())?;
    let root = d.nodes()[0]
        .element()
        .ok_or(Error::Xml(weavon_base::xml::XmlError::MissingRoot))?;
    assert!(root.is("one", "r"));
    assert_eq!(root.attr("", "a"), Some("n"));
    assert_eq!(root.attr(XML, "space"), Some("preserve"));
    assert_eq!(root.attr("x&y", "a"), Some("m"));
    let ns: Vec<_> = d
        .children(d.root())
        .filter_map(|n| n.element().map(|e| e.expanded.namespace.as_ref()))
        .collect();
    assert_eq!(ns, ["two", "x&y", ""]);
    assert_eq!(
        XmlDoc::parse(
            br#"<r xmlns:x="x&amp;y" xmlns:y="x&#38;y" x:a="n" y:a="m"/>"#,
            &mut fuel()
        )
        .map(drop),
        Err(Error::DuplicateAttribute)
    );
    Ok(())
}
#[test]
fn edits_keep_exact_utf8_ranges() -> Result<()> {
    let s = "\u{feff}<?xml version='1.0'?> \r\n<!--c-->\n<r   z='a>b' xmlns:p='urn:p'><p:a x='&amp;'/>é&#xA;<![CDATA[<x>]]><?q ok?></r>\n";
    let d = XmlDoc::parse(s.as_bytes(), &mut fuel())?;
    assert_eq!(d.source(), s);
    assert_eq!(d.nodes().len(), 7);
    let a = d.nodes()[3].id;
    assert_eq!(d.raw(a), Some("<p:a x='&amp;'/>"));
    assert!(matches!(&d.nodes()[4].kind,Kind::Text(t) if t=="é\n"));
    assert_eq!(d.raw(d.nodes()[4].id), Some("é&#xA;"));
    assert_eq!(d.raw(d.nodes()[5].id), Some("<![CDATA[<x>]]>"));
    assert_eq!(
        d.set_attr(d.root(), "z", "<\"&\n", &mut fuel())?,
        s.replace("z='a>b'", "z=\"&lt;&quot;&amp;&#10;\"")
    );
    assert_eq!(
        d.set_attr(a, "p:a", "abc", &mut fuel())?,
        s.replace("/>", " p:a=\"abc\"/>")
    );
    assert_eq!(
        d.insert_child(a, "<p:q/>", &mut fuel())?,
        s.replace("/>", "><p:q/></p:a>")
    );
    assert_eq!(
        d.insert_child(d.root(), "<e/>", &mut fuel())?,
        s.replace("</r>", "<e/></r>")
    );
    assert_eq!(
        d.remove_node(a, &mut fuel())?,
        s.replace("<p:a x='&amp;'/>", "")
    );
    assert!(d.insert_child(a, "</p:a><p:a>", &mut fuel()).is_err());
    assert!(d.remove_node(d.root(), &mut fuel()).is_err());
    assert!(d.set_attr(a, "no:a", "abc", &mut fuel()).is_err());
    let offset = s.find('é').ok_or(Error::InvalidEdit)? + 1;
    assert!(d.replace_span(offset..offset, "x", &mut fuel()).is_err());
    Ok(())
}
#[test]
fn xml_budget_is_bounded() {
    let xml = "<a>".repeat(10000) + &"</a>".repeat(10000);
    assert_eq!(
        XmlDoc::parse(xml.as_bytes(), &mut fuel()).map(drop),
        Err(Error::Budget(BudgetError::DepthExceeded))
    );
    assert_eq!(
        XmlDoc::parse(b"<r/>", &mut Fuel::new(1, 256, 2)).map(drop),
        Err(Error::Budget(BudgetError::BytesExhausted))
    );
}

#[test]
fn splice_and_insert_validate_without_a_second_tree() -> Result<()> {
    let s = format!("<r>{}</r>", "<e/>".repeat(5000));
    let d = XmlDoc::parse(s.as_bytes(), &mut fuel())?;
    let f = &mut Fuel::new(128 << 10, 1 << 22, 16);
    assert_eq!(
        d.insert_child(d.root(), "<x/>", f)?,
        s.replace("</r>", "<x/></r>")
    );
    assert_eq!(
        d.replace_span(3..7, "<x/>", f)?,
        s.replacen("<e/>", "<x/>", 1)
    );
    Ok(())
}
