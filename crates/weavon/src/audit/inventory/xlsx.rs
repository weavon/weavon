//! Independent XLSX worksheet inventory resolving cell types and boundaries.

#[cfg(feature = "format-office")]
use weavon_core::Result;

#[cfg(feature = "format-office")]
use super::super::xml_ns::{Check, NsKind, XmlEvent, decode_xml_text, walk_xml};
#[cfg(feature = "format-office")]
use super::InspectCtx;
#[cfg(feature = "format-office")]
use super::office::read_utf8;

#[cfg(feature = "format-office")]
#[cold]
#[inline(never)]
pub(super) fn inspect_xlsx(
    archive: &mut weavon_archive::zip::Archive<'_>,
    names: &[String],
    check: Check<'_>,
    ctx: &mut InspectCtx<'_>,
) -> Result<()> {
    let mut shared: Vec<String> = Vec::new();
    if let Some(xml) = read_utf8(archive, "xl/sharedStrings.xml") {
        walk_xml(&xml, check, &mut |event| match event {
            XmlEvent::Start(tag) if tag.ns == NsKind::Spreadsheet && tag.local == "si" => {
                shared.push(String::new());
            }
            XmlEvent::Text(anc, raw) => {
                if anc
                    .last()
                    .is_some_and(|&(ns, l, _)| ns == NsKind::Spreadsheet && l == "t")
                    && !anc
                        .iter()
                        .any(|&(ns, l, _)| ns == NsKind::Spreadsheet && l == "rPh")
                    && let Some(slot) = shared.last_mut()
                {
                    decode_xml_text(raw, slot);
                }
            }
            _ => {}
        })?;
    }
    let mut sheets = 0u32;
    let mut text = String::new();
    let flush = |active: &mut bool, kind: u8, buf: &mut String, out: &mut String| {
        if !*active {
            return;
        }
        let s = buf.trim();
        match kind {
            1 => {
                if let Ok(idx) = s.parse::<usize>()
                    && let Some(val) = shared.get(idx)
                {
                    out.push_str(val);
                    out.push(' ');
                }
            }
            3 if s == "1" => out.push_str("TRUE "),
            3 if s == "0" => out.push_str("FALSE "),
            _ if !s.is_empty() => {
                out.push_str(buf);
                out.push(' ');
            }
            _ => {}
        }
        buf.clear();
        *active = false;
    };
    for name in names {
        if !(name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml")) {
            continue;
        }
        let Some(xml) = read_utf8(archive, name) else {
            continue;
        };
        sheets += 1;
        let (mut active, mut kind, mut buf) = (false, 0u8, String::new());
        walk_xml(&xml, check, &mut |event| match event {
            XmlEvent::Start(tag) if tag.ns == NsKind::Spreadsheet && tag.local == "c" => {
                flush(&mut active, kind, &mut buf, &mut text);
                active = true;
                kind = match tag.attr_unqualified("t") {
                    Some("s") => 1,
                    Some("inlineStr") => 2,
                    Some("b") => 3,
                    _ => 0,
                };
            }
            XmlEvent::Text(anc, raw) if active => {
                if let Some(&(NsKind::Spreadsheet, local, _)) = anc.last()
                    && !anc
                        .iter()
                        .any(|&(ns, l, _)| ns == NsKind::Spreadsheet && matches!(l, "f" | "rPh"))
                    && (local == "t" || (kind != 2 && local == "v"))
                {
                    decode_xml_text(raw, &mut buf);
                }
            }
            _ => {}
        })?;
        flush(&mut active, kind, &mut buf, &mut text);
    }
    if sheets > 0 {
        ctx.record_text_part(
            "worksheets",
            Some("xl/worksheets"),
            sheets,
            &text,
            "source-body-lost",
        );
    }
    Ok(())
}
