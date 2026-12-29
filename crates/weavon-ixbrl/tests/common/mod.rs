#![allow(
    clippy::expect_used,
    reason = "Invalid fixture data must stop the test"
)]
//! Builds small filings and linkbases for the tests.

#![allow(dead_code, reason = "each test file uses a part of this module")]

use std::sync::atomic::{AtomicUsize, Ordering};

use weavon_ixbrl::{Calculations, Document, Filing, NumberGraph, Relation, Status, TruthFinding};

const NAMESPACES: &str = r#"xmlns="http://www.w3.org/1999/xhtml"
 xmlns:ix="http://www.xbrl.org/2013/inlineXBRL"
 xmlns:ixt="http://www.xbrl.org/inlineXBRL/transformation/2015-02-26"
 xmlns:ixt4="http://www.xbrl.org/inlineXBRL/transformation/2020-02-12"
 xmlns:xbrli="http://www.xbrl.org/2003/instance"
 xmlns:xbrldi="http://xbrl.org/2006/xbrldi"
 xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
 xmlns:iso4217="http://www.xbrl.org/2003/iso4217"
 xmlns:ex="http://example.com/2025""#;

const UNITS: &str = r#"
<xbrli:unit id="usd"><xbrli:measure>iso4217:USD</xbrli:measure></xbrli:unit>
<xbrli:unit id="eur"><xbrli:measure>iso4217:EUR</xbrli:measure></xbrli:unit>
<xbrli:unit id="shares"><xbrli:measure>xbrli:shares</xbrli:measure></xbrli:unit>
<xbrli:unit id="pure"><xbrli:measure>xbrli:pure</xbrli:measure></xbrli:unit>
<xbrli:unit id="eps"><xbrli:divide>
  <xbrli:unitNumerator><xbrli:measure>iso4217:USD</xbrli:measure></xbrli:unitNumerator>
  <xbrli:unitDenominator><xbrli:measure>xbrli:shares</xbrli:measure></xbrli:unitDenominator>
</xbrli:divide></xbrli:unit>"#;

pub(crate) const YEAR_2025: &str =
    "<xbrli:startDate>2025-01-01</xbrli:startDate><xbrli:endDate>2025-12-31</xbrli:endDate>";
pub(crate) const YEAR_2024: &str =
    "<xbrli:startDate>2024-01-01</xbrli:startDate><xbrli:endDate>2024-12-31</xbrli:endDate>";

/// One context. `segment` holds the content of `xbrli:segment`.
pub(crate) fn context(id: &str, period: &str, segment: &str) -> String {
    let segment = match segment {
        "" => String::new(),
        content => format!("<xbrli:segment>{content}</xbrli:segment>"),
    };
    format!(
        r#"<xbrli:context id="{id}"><xbrli:entity>
<xbrli:identifier scheme="http://example.com">42</xbrli:identifier>{segment}</xbrli:entity>
<xbrli:period>{period}</xbrli:period></xbrli:context>"#
    )
}

/// One member of the segment dimension.
pub(crate) fn segment(member: &str) -> String {
    format!(r#"<xbrldi:explicitMember dimension="ex:SegmentAxis">{member}</xbrldi:explicitMember>"#)
}

/// A page with the contexts `y25`, `y24`, `cloud` and `devices`.
pub(crate) fn page(body: &str) -> String {
    let contexts = [
        context("y25", YEAR_2025, ""),
        context("y24", YEAR_2024, ""),
        context("cloud", YEAR_2025, &segment("ex:CloudMember")),
        context("devices", YEAR_2025, &segment("ex:DevicesMember")),
    ];
    page_with(&contexts.concat(), body)
}

pub(crate) fn page_with(contexts: &str, body: &str) -> String {
    format!(
        "<html {NAMESPACES}><body><ix:header><ix:resources>{contexts}{UNITS}</ix:resources></ix:header>{body}</body></html>"
    )
}

/// A fact in the context `y25`, in millions of dollars.
pub(crate) fn millions(concept: &str, text: &str) -> String {
    fact(
        concept,
        r#"contextRef="y25" unitRef="usd" scale="6" decimals="-6""#,
        text,
    )
}

pub(crate) fn fact(concept: &str, attributes: &str, text: &str) -> String {
    let format = if attributes.contains("format=") {
        ""
    } else {
        r#" format="ixt:numdotdecimal""#
    };
    format!(
        r#"<p><ix:nonFraction name="ex:{concept}" {attributes}{format}>{text}</ix:nonFraction></p>"#
    )
}

/// A calculation link. Each arc is a total, a part and a weight.
pub(crate) fn link(role: &str, arcs: &[(&str, &str, &str)]) -> String {
    let arcs: Vec<String> = arcs
        .iter()
        .enumerate()
        .map(|(order, (total, part, weight))| {
            arc(
                total,
                part,
                &format!(r#"weight="{weight}" order="{order}""#),
            )
        })
        .collect();
    link_with(role, &arcs.concat())
}

/// One arc with its two locators.
pub(crate) fn arc(total: &str, part: &str, attributes: &str) -> String {
    format!(
        r##"<link:loc xlink:type="locator" xlink:href="ex-2025.xsd#ex_{total}" xlink:label="{total}.{part}.from"/>
<link:loc xlink:type="locator" xlink:href="ex-2025.xsd#ex_{part}" xlink:label="{total}.{part}.to"/>
<link:calculationArc xlink:type="arc" xlink:arcrole="http://www.xbrl.org/2003/arcrole/summation-item"
 xlink:from="{total}.{part}.from" xlink:to="{total}.{part}.to" {attributes}/>"##
    )
}

pub(crate) fn link_with(role: &str, content: &str) -> String {
    format!(
        r#"<link:calculationLink xlink:type="extended" xlink:role="http://example.com/role/{role}">{content}</link:calculationLink>"#
    )
}

pub(crate) fn linkbase(links: &[String]) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<link:linkbase xmlns:link="http://www.xbrl.org/2003/linkbase" xmlns:xlink="http://www.w3.org/1999/xlink">{}</link:linkbase>"#,
        links.concat()
    )
}

pub(crate) fn read(page: &str) -> Filing {
    Filing::read(&[Document::new("filing.htm", page.as_bytes()).expect("valid filing fixture")])
        .expect("valid filing fixture")
}

pub(crate) fn read_calculations(linkbase: &str) -> Calculations {
    Calculations::read(&[
        Document::new("ex_cal.xml", linkbase.as_bytes()).expect("valid filing fixture")
    ])
    .expect("valid filing fixture")
}

/// Checks a filing and gives the graph to `test`.
pub(crate) fn with_graph<T>(
    page: &str,
    links: &[String],
    test: impl FnOnce(&NumberGraph<'_>) -> T,
) -> T {
    let filing = read(page);
    let calculations = read_calculations(&linkbase(links));
    let graph = NumberGraph::check(&filing, &calculations).expect("valid filing fixture");
    export(&graph);
    test(&graph)
}

/// Writes the JSON of a graph to the folder in the variable `NUMBER_GRAPH_DIR`,
/// so that a schema validator can read each graph of the tests.
pub(crate) fn export(graph: &NumberGraph<'_>) {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let Some(folder) = std::env::var_os("NUMBER_GRAPH_DIR") else {
        return;
    };
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("graph");
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let path = std::path::Path::new(&folder).join(format!("{name}-{count}.json"));
    std::fs::write(path, graph.to_json()).expect("valid filing fixture");
}

/// The number of proven, discrepant and refused relations.
pub(crate) fn counts(graph: &NumberGraph<'_>) -> [usize; 3] {
    let mut counts = [0; 3];
    for relation in graph.relations() {
        counts[match relation.status {
            Status::Proven { .. } => 0,
            Status::Discrepancy { .. } => 1,
            Status::Refused(_) => 2,
        }] += 1;
    }
    counts
}

pub(crate) fn discrepancies(graph: &NumberGraph<'_>) -> usize {
    graph
        .findings()
        .iter()
        .filter(|finding| matches!(finding, TruthFinding::Discrepancy { .. }))
        .count()
}

/// The local name of the total of a relation.
pub(crate) fn total<'a>(graph: &NumberGraph<'a>, relation: &Relation<'_>) -> &'a str {
    graph.filing().facts()[relation.output].concept.local()
}
