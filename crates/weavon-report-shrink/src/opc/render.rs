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
    fn write(&mut self, prefix: &str, tag: &str, out: &mut Output<'_>) {
        match (prefix, tag) {
            ("w", "style") => {
                out.push(" w:styleId=\"w");
                out.uint(self.style);
                out.byte(b'"');
                self.style += 1;
            }
            ("w", "bookmarkStart") => {
                out.push(" w:id=\"");
                out.uint(self.bookmark);
                out.push("\" w:name=\"w");
                out.uint(self.bookmark);
                out.byte(b'"');
                self.bookmark += 1;
            }
            ("w", "bookmarkEnd") => {
                out.push(" w:id=\"");
                out.uint(self.end);
                out.byte(b'"');
                self.end += 1;
            }
            ("p", "cNvPr") => {
                self.shape += 1;
                out.push(" id=\"");
                out.uint(self.shape);
                out.push("\" name=\"w");
                out.uint(self.shape);
                out.byte(b'"');
            }
            ("w", "footnote" | "endnote") => {
                self.note += 1;
                out.push(" w:id=\"");
                out.uint(self.note);
                out.byte(b'"');
            }
            ("w", "num") => {
                self.num += 1;
                out.push(" w:numId=\"");
                out.uint(self.num);
                out.byte(b'"');
            }
            ("w", "abstractNum") => {
                out.push(" w:abstractNumId=\"");
                out.uint(self.abstract_num);
                out.byte(b'"');
                self.abstract_num += 1;
            }
            _ => {}
        }
    }
}

#[inline(never)]
fn emit(t: &Tree, parent: usize, ids: &mut Ids, out: &mut Output<'_>) -> Result<()> {
    for i in t.children(Some(parent)) {
        match t.piece(i) {
            Pair(text, "") => out.push(text),
            Tag(prefix, local, attr) => {
                out.open_tag(prefix, local, attr);
                ids.write(prefix, local, out);
                out.byte(b'>');
                emit(t, i, ids, out)?;
                out.close_tag(prefix, local);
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
    out.push(path);
    out.uint(n);
    out.push(suffix);
    String::from_utf8(out.finish()?).map_err(|_| Unsafe)
}

fn push_rel(out: &mut Output<'_>, id: usize, rel: &str, target: &str) {
    out.push("<Relationship Id=\"r");
    out.uint(id);
    out.push("\" Type=\"");
    out.push(REL);
    out.byte(b'/');
    out.push(rel);
    out.push("\" Target=\"");
    out.push(target);
    out.push("\"/>");
}

struct PartEntry {
    name: Cow<'static, str>,
    data: Vec<u8>,
    ty: &'static str,
    rel: &'static str,
}

fn push_part(
    parts: &mut BoundedVec<PartEntry>,
    name: Cow<'static, str>,
    data: Vec<u8>,
    ty: &'static str,
    rel: &'static str,
    f: &mut Fuel,
) -> Result<()> {
    parts.push(
        PartEntry {
            name,
            data,
            ty,
            rel,
        },
        f,
    )?;
    Ok(())
}

fn push_single_rel(
    parts: &mut BoundedVec<PartEntry>,
    path: Cow<'static, str>,
    rel: &str,
    target: &str,
    f: &mut Fuel,
) -> Result<()> {
    let mut out = Output::new(f);
    out.push(REL_START);
    push_rel(&mut out, 1, rel, target);
    out.push("</Relationships>");
    let data = out.finish()?;
    push_part(parts, path, data, "", "", f)
}

#[inline(never)]
pub(crate) fn render(
    t: &Tree,
    reusable: &mut Vec<u8>,
    f: &mut Fuel,
    codec: &mut dyn Codec,
) -> Result<Vec<u8>> {
    let (main, rel_name, main_type) = main_part(t.format)?;
    let mut parts: BoundedVec<PartEntry> = BoundedVec::new();
    let mut pages = 0;
    let mut headers = 0;
    let mut footers = 0;
    let mut layouts = 0;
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
        out.byte(b'<');
        out.push(root);
        let root_prefix = root.split_once(':').map_or("", |(p, _)| p);
        for (prefix, ns) in [("w", W), ("", X), ("p", P), ("a", A), ("m", M)] {
            if prefix == root_prefix || uses(t, i, prefix) {
                out.push(" xmlns");
                if !prefix.is_empty() {
                    out.byte(b':');
                    out.push(prefix);
                }
                out.push("=\"");
                out.push(ns);
                out.byte(b'"');
            }
        }
        out.byte(b'>');
        let mut ids = Ids::default();
        emit(t, i, &mut ids, &mut out)?;
        out.push("</");
        out.push(root);
        out.byte(b'>');
        let xml = out.finish()?;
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
        push_part(&mut parts, name, xml, ty, rel, f)?;
    }
    if needs_styles && !styles || needs_shared && !shared || t.format != Format::Docx && pages == 0
    {
        return Err(Unsafe);
    }
    let mut rels = Output::new(f);
    rels.push(REL_START);
    let mut has_links = false;
    for (i, p) in parts.iter().enumerate() {
        if !matches!(p.rel, "" | "slideLayout") {
            let target = p.name.split_once('/').ok_or(Unsafe)?.1;
            push_rel(&mut rels, i + 1, p.rel, target);
            has_links = true;
        }
    }
    rels.push("</Relationships>");
    let rels = rels.finish()?;
    if t.format != Format::Docx {
        let mut out = Output::new(f);
        if t.format == Format::Xlsx {
            out.push("<workbook xmlns=\"");
            out.push(X);
            out.push("\" xmlns:r=\"");
            out.push(REL);
            out.push("\"><sheets>");
        } else {
            out.push("<p:presentation xmlns:p=\"");
            out.push(P);
            out.push("\" xmlns:r=\"");
            out.push(REL);
            out.push("\"><p:sldIdLst>");
        }
        let mut page = 0;
        for (i, p) in parts.iter().enumerate() {
            if p.rel == "worksheet" {
                page += 1;
                out.push("<sheet name=\"t");
                out.uint(page);
                out.push("\" sheetId=\"");
                out.uint(page);
                out.push("\" r:id=\"r");
                out.uint(i + 1);
                out.push("\"/>");
            }
            if p.rel == "slide" {
                page += 1;
                out.push("<p:sldId id=\"");
                out.uint(255 + page);
                out.push("\" r:id=\"r");
                out.uint(i + 1);
                out.push("\"/>");
            }
        }
        out.push(if t.format == Format::Xlsx {
            "</sheets></workbook>"
        } else {
            "</p:sldIdLst></p:presentation>"
        });
        let data = out.finish()?;
        push_part(&mut parts, Cow::Borrowed(main), data, main_type, "", f)?;
    }
    let mut types = Output::new(f);
    types.push(concat!(r#"<Types xmlns=""#,schema!("package/2006/content-types"),r#""><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#));
    if generic {
        types.push(r#"<Default Extension="xml" ContentType="application/xml"/>"#);
    } else {
        for p in parts.iter() {
            types.push("<Override PartName=\"/");
            types.push(&p.name);
            types.push("\" ContentType=\"application/vnd.openxmlformats-officedocument.");
            types.push(p.ty);
            types.push("+xml\"/>");
        }
    }
    types.push("</Types>");
    let data = types.finish()?;
    push_part(
        &mut parts,
        Cow::Borrowed("[Content_Types].xml"),
        data,
        "",
        "",
        f,
    )?;
    if has_links {
        push_part(&mut parts, Cow::Borrowed(rel_name), rels, "", "", f)?;
    }
    if layouts > 0 {
        for slide in 1..=pages {
            let layout = (slide - 1) % layouts + 1;
            let path = numbered("ppt/slides/_rels/slide", slide, ".xml.rels", f)?;
            let target = numbered("../slideLayouts/slideLayout", layout, ".xml", f)?;
            push_single_rel(&mut parts, Cow::Owned(path), "slideLayout", &target, f)?;
        }
    }
    push_single_rel(
        &mut parts,
        Cow::Borrowed("_rels/.rels"),
        "officeDocument",
        main,
        f,
    )?;
    let mut entries: BoundedVec<(&str, &[u8])> = BoundedVec::new();
    for p in parts.iter() {
        entries.push((p.name.as_ref(), p.data.as_slice()), f)?;
    }
    let archive = crate::archive::write_entries(&mut entries, f, codec)?;
    if let Some(largest) = parts
        .into_vec()
        .into_iter()
        .map(|p| p.data)
        .max_by_key(Vec::capacity)
    {
        *reusable = largest;
    }
    Ok(archive)
}
