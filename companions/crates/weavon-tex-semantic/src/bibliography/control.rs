use super::MAX_BYTES;
use crate::{BudgetError, Error, Fuel, Result, charge, path};
use weavon_base::xml::{XmlEvent, XmlReader};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sort {
    Nty,
    Nyt,
    None,
}

pub(super) struct Control {
    pub sort: Sort,
    pub sources: Vec<String>,
    pub cites: Vec<String>,
}

/// The control file format of BibLaTeX 3, from version 3.0 to 3.11.
fn is_known_version(version: &str) -> bool {
    version
        .strip_prefix("3.")
        .and_then(|minor| minor.parse::<u8>().ok())
        .is_some_and(|minor| minor <= 11)
}

pub(super) fn read_control(s: &str, f: &mut Fuel) -> Result<Control> {
    if s.len() > MAX_BYTES {
        return Err(BudgetError::BytesExhausted.into());
    }
    charge(f, s.len(), 12)?;
    let mut sources = Vec::new();
    let mut ordered = Vec::new();
    let mut order = 0u64;
    let mut sort = None;
    let mut stack = Vec::new();
    let mut value = String::new();
    let mut section = false;
    let mut reader = XmlReader::new(s, f);
    while let Some(event) = reader.read_event()? {
        match event {
            XmlEvent::Start {
                name,
                attributes,
                empty,
            } => {
                let attr = |key: &str| {
                    attributes
                        .iter()
                        .find(|a| a.name == key)
                        .map(|a| a.value.as_ref())
                };
                let node = name.strip_prefix("bcf:").ok_or(Error::Control)?;
                let parent = stack.last().copied();
                match (parent, node) {
                    (None, "controlfile")
                        if attr("xmlns:bcf")
                            == Some("https://sourceforge.net/projects/biblatex")
                            && attr("version").is_none_or(is_known_version) => {}
                    (Some("controlfile"), "bibdata") if attr("section").unwrap_or("0") == "0" => {}
                    (Some("controlfile"), "section") if !section && attr("number") == Some("0") => {
                        section = true
                    }
                    (Some("controlfile"), "sortingtemplate") if sort.is_none() => {
                        sort = Some(match attr("name") {
                            Some("nty") => Sort::Nty,
                            Some("nyt") => Sort::Nyt,
                            Some("none") => Sort::None,
                            _ => return Err(Error::Control),
                        });
                    }
                    (Some("bibdata"), "datasource")
                        if attr("type").unwrap_or("file") == "file"
                            && attr("datatype").unwrap_or("bibtex") == "bibtex" => {}
                    (Some("section"), "citekey") => {
                        order = match attr("order") {
                            Some(s) => s.parse::<u64>().map_err(|_| Error::Control)?,
                            None => ordered.len() as u64 + 1,
                        };
                    }
                    _ => return Err(Error::Control),
                }
                if parent.is_some() && attributes.iter().any(|a| a.name.starts_with("xmlns")) {
                    return Err(Error::Control);
                }
                if !empty {
                    stack.push(node)
                } else if node != "sortingtemplate" {
                    return Err(Error::Control);
                }
            }
            XmlEvent::End(_) => {
                let node = stack.pop().ok_or(Error::Control)?;
                if matches!(node, "datasource" | "citekey") {
                    let v = value.trim();
                    if v.is_empty() {
                        return Err(Error::Control);
                    }
                    if node == "datasource" {
                        path(v)?;
                        sources.push(v.to_owned());
                    } else {
                        ordered.push((order, ordered.len(), v.to_owned()));
                    }
                    value.clear();
                }
            }
            XmlEvent::Text(s) | XmlEvent::Cdata(s) => {
                if matches!(stack.last(), Some(&"datasource" | &"citekey")) {
                    value.push_str(&s)
                } else if !s.trim().is_empty() {
                    return Err(Error::Control);
                }
            }
            XmlEvent::Declaration { .. } | XmlEvent::Comment(_) => {}
            _ => return Err(Error::Control),
        }
    }
    if !section || sources.is_empty() || ordered.is_empty() {
        return Err(Error::Control);
    }
    charge(f, ordered.len(), 64)?;
    f.step(ordered.len().saturating_mul(64))?;
    ordered.sort_unstable_by_key(|x| (x.0, x.1));
    let cites = ordered.into_iter().map(|(_, _, key)| key).collect();
    Ok(Control {
        sort: sort.ok_or(Error::Control)?,
        sources,
        cites,
    })
}
