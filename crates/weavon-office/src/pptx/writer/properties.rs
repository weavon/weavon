use weavon_archive::xml::escape_xml_text_apos;
use weavon_ast::{MetaValue, Pandoc};

use super::super::reference::{DECLARATION, Reference, relationship, with_declaration};
use super::meta_value;
use crate::gather::Gather as _;

/// Adds the document properties as Pandoc does: new `core.xml` and
/// `custom.xml` parts, the `app.xml` part of the reference when it has one,
/// and new package relationships.
#[cold]
#[inline(never)]
pub(super) fn add(reference: &mut Reference, doc: &Pandoc, stamp: i64, count: usize) {
    if !reference.parts.contains_key("docProps/app.xml") {
        let app = filled!(
            r#"<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>Weavon</Application><Slides>{}</Slides></Properties>"#,
            count
        );
        reference.parts.insert(
            "docProps/app.xml".into(),
            with_declaration(app).into_bytes(),
        );
    }
    if !reference.from_shadow
        || !doc.meta.0.is_empty()
        || !reference.parts.contains_key("docProps/core.xml")
    {
        reference
            .parts
            .insert("docProps/core.xml".into(), core(doc, stamp).into_bytes());
    }
    reference.overrides.insert(
        "docProps/core.xml".into(),
        xml!("application/vnd.openxmlformats-package.core-properties+xml").into(),
    );
    reference
        .parts
        .insert("docProps/custom.xml".into(), custom(doc).into_bytes());
    reference.overrides.insert(
        "docProps/custom.xml".into(),
        xml!("application/vnd.openxmlformats-officedocument.custom-properties+xml").into(),
    );
    reference.overrides.insert(
        "docProps/app.xml".into(),
        xml!("application/vnd.openxmlformats-officedocument.extended-properties+xml").into(),
    );
    let main = reference.main_path.clone();
    let mut rels = vec![
        relationship(1, "officeDocument", &main, false),
        relationship(2, "core-properties", "docProps/core.xml", false),
        relationship(3, "extended-properties", "docProps/app.xml", false),
        relationship(4, "custom-properties", "docProps/custom.xml", false),
    ];
    let package_ns = xml!("http://schemas.openxmlformats.org/package/2006/relationships/metadata");
    for rel in &mut rels[1..3] {
        if let Some((_, kind)) = rel.kind.rsplit_once('/') {
            rel.kind = weavon_core::shared::text_owned(weavon_data::concat3(package_ns, "/", kind));
        }
    }
    reference.root_rels = rels;
}

#[cold]
#[inline(never)]
fn core(doc: &Pandoc, stamp: i64) -> String {
    let mut out = filled!(
        r#"{}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:dcmitype="http://purl.org/dc/dcmitype/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">"#,
        DECLARATION
    );
    for entry in xml!(
        "title,dc:title,0, |author,dc:creator,0,; |keywords,cp:keywords,0,, |subject,dc:subject,1, |description,dc:description,1, |category,cp:category,1, |lang,dc:language,1, "
    )
    .split('|')
    {
        let mut parts = entry.splitn(4, ',');
        let (Some(key), Some(tag), Some(opt), Some(separator)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if opt == "1" && doc.meta.get(key).is_none() {
            continue;
        }
        weavon_data::push3(&mut out, "<", tag, ">");
        escape_xml_text_apos(&meta_value(doc, key, separator), &mut out);
        weavon_data::push3(&mut out, "</", tag, ">");
    }
    let date = iso_time(stamp);
    fill!(
        &mut out,
        r#"<dcterms:created xsi:type="dcterms:W3CDTF">{}</dcterms:created><dcterms:modified xsi:type="dcterms:W3CDTF">{0}</dcterms:modified></cp:coreProperties>"#,
        date
    );
    out
}

/// Writes each metadata field that `core.xml` does not hold as a custom
/// property, as Pandoc does.
#[cold]
#[inline(never)]
fn custom(doc: &Pandoc) -> String {
    let mut out = filled!(
        r#"{}<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes""#,
        DECLARATION
    );
    let fields: Vec<_> = doc
        .meta
        .0
        .keys()
        .filter(|name| {
            !crate::texts::list_has(
                xml!("title|author|category|description|lang|subject|keywords"),
                name.as_str(),
            )
        })
        .gather();
    if fields.is_empty() {
        out.push_str(" />");
        return out;
    }
    out.push('>');
    for (index, name) in fields.into_iter().enumerate() {
        fill!(
            &mut out,
            r#"<property fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}" pid="{}" name=""#,
            index + 2
        );
        escape_xml_text_apos(name, &mut out);
        out.push_str(xml!(r#""><vt:lpwstr>"#));
        let value = match doc.meta.get(name) {
            Some(MetaValue::MetaList(_) | MetaValue::MetaMap(_)) => String::new(),
            Some(MetaValue::MetaBool(true)) => "True".into(),
            Some(MetaValue::MetaBool(false)) => "False".into(),
            _ => meta_value(doc, name, " "),
        };
        escape_xml_text_apos(&value, &mut out);
        out.push_str(xml!("</vt:lpwstr></property>"));
    }
    out.push_str("</Properties>");
    out
}

fn iso_time(seconds: i64) -> String {
    let (year, month, day) = weavon_core::shared::civil_date(seconds.div_euclid(86_400));
    let time = seconds.rem_euclid(86_400) as u64;
    weavon_data::iso_datetime(year, month, day, time)
}
