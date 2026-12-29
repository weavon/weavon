use super::*;

#[derive(Default)]
struct Ids {
    style: usize,
    bookmark: usize,
    end: usize,
    shape: usize,
    note: usize,
    abstract_num: usize,
    num: usize,
}

impl Ids {
    fn write(&mut self, prefix: &str, tag: &str, out: &mut Output<'_>) -> Result<()> {
        match (prefix, tag) {
            ("w", "style") => {
                write!(out, r#" w:styleId="w{}""#, self.style)?;
                self.style += 1;
            }
            ("w", "bookmarkStart") => {
                write!(out, r#" w:id="{0}" w:name="w{0}""#, self.bookmark)?;
                self.bookmark += 1;
            }
            ("w", "bookmarkEnd") => {
                write!(out, r#" w:id="{}""#, self.end)?;
                self.end += 1;
            }
            ("p", "cNvPr") => {
                self.shape += 1;
                write!(out, r#" id="{0}" name="w{0}""#, self.shape)?;
            }
            ("w", "footnote" | "endnote") => {
                self.note += 1;
                write!(out, r#" w:id="{}""#, self.note)?;
            }
            ("w", "num") => {
                self.num += 1;
                write!(out, r#" w:numId="{}""#, self.num)?;
            }
            ("w", "abstractNum") => {
                write!(out, r#" w:abstractNumId="{}""#, self.abstract_num)?;
                self.abstract_num += 1;
            }
            _ => {}
        }
        Ok(())
    }
}

fn emit(t: &Tree, parent: usize, ids: &mut Ids, out: &mut Output<'_>) -> Result<()> {
    for i in t.children(Some(parent)) {
        match t.piece(i) {
            Pair(text, "") => out.write_str(text)?,
            Tag(prefix, local, attr) => {
                let sep = if prefix.is_empty() { "" } else { ":" };
                write!(out, "<{prefix}{sep}{local}{attr}")?;
                ids.write(prefix, local, out)?;
                out.write_char('>')?;
                emit(t, i, ids, out)?;
                write!(out, "</{prefix}{sep}{local}>")?;
            }
            _ => return Err(Unsafe),
        }
    }
    Ok(())
}

fn uses(t: &Tree, parent: usize, prefix: &str) -> bool {
    t.children(Some(parent))
        .any(|i| matches!(t.piece(i), Tag(p, ..) if p == prefix) || uses(t, i, prefix))
}

fn numbered(path: &str, n: usize, suffix: &str, f: &mut Fuel) -> Result<String> {
    let mut out = Output::new(f);
    write!(out, "{path}{n}{suffix}")?;
    String::from_utf8(out.finish()).map_err(|_| Unsafe)
}

type Parts = BoundedVec<(Cow<'static, str>, Vec<u8>)>;

pub(crate) fn render(
    t: &Tree,
    reusable: &mut Vec<u8>,
    f: &mut Fuel,
    codec: &mut dyn Codec,
) -> Result<Vec<u8>> {
    let (main, rel_name, main_type) = main_part(t.format)?;
    let mut parts = Parts::new();
    let mut pages = 0;
    let mut headers = 0;
    let mut footers = 0;
    let mut layouts = 0;
    let mut relationships = BoundedVec::new();
    let mut shared = false;
    let mut needs_shared = false;
    let mut styles = false;
    let mut needs_styles = false;
    let mut generic = true;
    for i in t.children(None) {
        let Part(role, plain_xml) = t.piece(i) else {
            return Err(Unsafe);
        };
        generic &= plain_xml;
        let (base, root, ty, rel) = role.spec();
        let counter = match role {
            Sheet | Slide => Some(&mut pages),
            Header => Some(&mut headers),
            Footer => Some(&mut footers),
            Layout => Some(&mut layouts),
            _ => None,
        };
        let name = if let Some(n) = counter {
            *n += 1;
            Cow::Owned(numbered(base, *n, ".xml", f)?)
        } else {
            Cow::Borrowed(base)
        };
        let mut out = if matches!(role, Document | Sheet | Slide) {
            Output::reuse(reusable, f)
        } else {
            Output::new(f)
        };
        write!(out, "<{root}")?;
        let root_prefix = root.split_once(':').map_or("", |(p, _)| p);
        for (prefix, ns) in [("w", W), ("", X), ("p", P), ("a", A), ("m", M)] {
            if prefix == root_prefix || uses(t, i, prefix) {
                let sep = if prefix.is_empty() { "" } else { ":" };
                write!(out, r#" xmlns{sep}{prefix}="{ns}""#)?;
            }
        }
        out.write_char('>')?;
        let mut ids = Ids::default();
        emit(t, i, &mut ids, &mut out)?;
        write!(out, "</{root}>")?;
        let xml = out.finish();
        let s = core::str::from_utf8(&xml).map_err(|_| Unsafe)?;
        match role {
            Document => {
                needs_styles = ["<w:rStyle ", "<w:pStyle ", "<w:tblStyle "]
                    .iter()
                    .any(|key| s.contains(key))
            }
            WordStyles => styles = ids.style > 0,
            Shared => shared = s.contains("<si>") && s.contains("<t>"),
            Sheet => needs_shared |= s.contains("t=\"s\""),
            _ => {}
        }
        relationships.push((ty, rel), f)?;
        parts.push((name, xml), f)?;
    }
    if needs_styles && !styles || needs_shared && !shared || t.format != Format::Docx && pages == 0
    {
        return Err(Unsafe);
    }
    let mut rels = Output::new(f);
    rels.write_str(REL_START)?;
    let mut has_links = false;
    for (i, ((name, _), (_, rel))) in parts.iter().zip(relationships.iter()).enumerate() {
        if !matches!(*rel, "" | "slideLayout") {
            let target = name.split_once('/').ok_or(Unsafe)?.1;
            write!(
                rels,
                r#"<Relationship Id="r{}" Type="{REL}/{rel}" Target="{target}"/>"#,
                i + 1
            )?;
            has_links = true;
        }
    }
    rels.write_str("</Relationships>")?;
    let rels = rels.finish();
    if t.format != Format::Docx {
        let mut out = Output::new(f);
        if t.format == Format::Xlsx {
            write!(out, r#"<workbook xmlns="{X}" xmlns:r="{REL}"><sheets>"#)?;
        } else {
            write!(
                out,
                r#"<p:presentation xmlns:p="{P}" xmlns:r="{REL}"><p:sldIdLst>"#
            )?;
        }
        let mut page = 0;
        for (i, (_, rel)) in relationships.iter().enumerate() {
            if *rel == "worksheet" {
                page += 1;
                write!(
                    out,
                    r#"<sheet name="t{page}" sheetId="{page}" r:id="r{}"/>"#,
                    i + 1
                )?;
            }
            if *rel == "slide" {
                page += 1;
                write!(out, r#"<p:sldId id="{}" r:id="r{}"/>"#, 255 + page, i + 1)?;
            }
        }
        out.write_str(if t.format == Format::Xlsx {
            "</sheets></workbook>"
        } else {
            "</p:sldIdLst></p:presentation>"
        })?;
        let data = out.finish();
        relationships.push((main_type, ""), f)?;
        parts.push((Cow::Borrowed(main), data), f)?;
    }
    let mut types = Output::new(f);
    types.write_str(concat!(r#"<Types xmlns=""#,schema!("package/2006/content-types"),r#""><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#))?;
    if generic {
        types.write_str(r#"<Default Extension="xml" ContentType="application/xml"/>"#)?;
    } else {
        for ((name, _), (ty, _)) in parts.iter().zip(relationships.iter()) {
            write!(
                types,
                r#"<Override PartName="/{name}" ContentType="application/vnd.openxmlformats-officedocument.{ty}+xml"/>"#
            )?;
        }
    }
    types.write_str("</Types>")?;
    let data = types.finish();
    parts.push((Cow::Borrowed("[Content_Types].xml"), data), f)?;
    if has_links {
        parts.push((Cow::Borrowed(rel_name), rels), f)?;
    }
    if layouts > 0 {
        for slide in 1..=pages {
            let layout = (slide - 1) % layouts + 1;
            let path = numbered("ppt/slides/_rels/slide", slide, ".xml.rels", f)?;
            let mut out = Output::new(f);
            write!(
                out,
                r#"{REL_START}<Relationship Id="r1" Type="{REL}/slideLayout" Target="../slideLayouts/slideLayout{layout}.xml"/></Relationships>"#
            )?;
            let data = out.finish();
            parts.push((Cow::Owned(path), data), f)?;
        }
    }
    let mut root = Output::new(f);
    write!(
        root,
        r#"{REL_START}<Relationship Id="r1" Type="{REL}/officeDocument" Target="{main}"/></Relationships>"#
    )?;
    let data = root.finish();
    parts.push((Cow::Borrowed("_rels/.rels"), data), f)?;
    let archive = with_session(f, codec, |s| {
        zip::write(parts.iter().map(|(n, b)| (n.as_ref(), b.as_slice())), s)
    })?;
    if let Some((_, largest)) = parts
        .into_vec()
        .into_iter()
        .max_by_key(|(_, b)| b.capacity())
    {
        *reusable = largest;
    }
    Ok(archive)
}
