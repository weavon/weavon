use std::collections::BTreeMap;
use weavon_living::*;
use weavon_opc_kernel::{
    opc::{Package, Target},
    xml_ns::Kind as Xml,
};

pub fn find(book: &Package, pages: &str, f: &mut Fuel) -> Result<Option<(String, String, String)>> {
    f.step(pages.len())?;
    f.reserve(pages.len() * 32)?;
    let mut amounts = BTreeMap::<i128, Vec<(usize, usize, &str)>>::new();
    for (page_no, page) in pages.split('\x0c').enumerate() {
        for (word, token) in page.split_whitespace().enumerate() {
            if let Ok(amount) = token.replace(',', "").parse::<i128>()
                && amount > 99
                && !(1900..=2100).contains(&amount)
            {
                amounts
                    .entry(amount)
                    .or_default()
                    .push((page_no + 1, word + 1, token));
            }
        }
    }
    const BOOK: &str = "xl/workbook.xml";
    let content = book
        .part(BOOK)
        .ok_or(Error::MissingEvidence)?
        .read(&mut weavon_office_io::session(f))?;
    let workbook = content.xml(f)?;
    let rels = book
        .relationships(Some(BOOK))
        .ok_or(Error::MissingEvidence)?;
    let mut candidates = BTreeMap::<i128, Vec<String>>::new();
    for sheet in workbook
        .nodes()
        .iter()
        .filter_map(|n| n.element())
        .filter(|e| e.expanded.local == "sheet")
    {
        let name = sheet.attr("", "name").ok_or(Error::Invalid)?;
        let id = sheet
            .attr(
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
                "id",
            )
            .ok_or(Error::Invalid)?;
        let Target::Internal(path) = &rels.get(id).ok_or(Error::Invalid)?.resolved else {
            continue;
        };
        let content = book
            .part(path.as_str())
            .ok_or(Error::Invalid)?
            .read(&mut weavon_office_io::session(f))?;
        let data = content.xml(f)?;
        for cell in data.nodes() {
            let Some(e) = cell.element() else { continue };
            if e.expanded.local != "c" || !matches!(e.attr("", "t"), None | Some("n")) {
                continue;
            }
            let Some(addr) = e.attr("", "r") else {
                continue;
            };
            let mut children = data.children(cell.id).filter(|n| n.element().is_some());
            let Some(v) = children.next() else { continue };
            if children.next().is_some() || v.element().is_none_or(|v| v.expanded.local != "v") {
                continue;
            }
            let Some(Xml::Text(raw)) = data.children(v.id).next().map(|t| &t.kind) else {
                continue;
            };
            if let Ok(x) = coefficient(raw, 0)
                && amounts.contains_key(&x)
            {
                candidates
                    .entry(x)
                    .or_default()
                    .push(format!("source.xlsx#{name}/{addr}"));
            }
        }
    }
    for (x, cells) in candidates.iter().rev() {
        if let ([cell], [(page, word, raw)]) = (cells.as_slice(), amounts[x].as_slice()) {
            return Ok(Some((
                cell.clone(),
                format!("source.pdf#p{page}/b{word}"),
                raw.to_string(),
            )));
        }
    }
    Ok(None)
}
