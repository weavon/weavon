use super::*;
use crate::reader::parser::Stream;

/// The structure types of PDF 1.7 (ISO 32000-1, 14.8.4).
const STANDARD_TYPES: &str = "Document Part Art Sect Div BlockQuote Caption TOC TOCI Index \
    NonStruct Private P H H1 H2 H3 H4 H5 H6 L LI Lbl LBody Table TR TH TD THead TBody TFoot \
    Span Quote Note Reference BibEntry Code Link Annot Ruby RB RT RP Warichu WT WP Figure \
    Formula Form";

fn is_standard(tag: &str) -> bool {
    STANDARD_TYPES.split(' ').any(|standard| standard == tag)
}

fn each_tag(doc: &mut Document<'_>, root: &Dict, mut visit: impl FnMut(&str)) -> bool {
    let mut visited: HashSet<u32> = HashSet::new();
    let mut nodes = 0usize;
    let mut stack: Vec<Object> = root.get("K").cloned().into_iter().collect();
    while let Some(item) = stack.pop() {
        nodes += 1;
        if nodes > MAX_STRUCT_NODES {
            doc.limited = true;
            return false;
        }
        if let Some(id) = item.ref_id()
            && !visited.insert(id)
        {
            continue;
        }
        let Ok(resolved) = doc.resolve(&item) else {
            continue;
        };
        match resolved {
            Object::Array(kids) => {
                if nodes + stack.len() + kids.len() > MAX_STRUCT_NODES {
                    doc.limited = true;
                    return false;
                }
                stack.extend(kids.iter().rev().cloned());
            }
            Object::Dict(dict) => {
                if let Ok(Object::Name(tag)) = doc.lookup(&dict, "S") {
                    visit(&tag);
                }
                stack.extend(dict.get("K").cloned());
            }
            _ => {}
        }
    }
    true
}

pub(super) fn check_struct_tree_root(doc: &mut Document<'_>, catalog: &Dict) -> (bool, String) {
    let Ok(root_obj) = doc.lookup(catalog, "StructTreeRoot") else {
        return (
            false,
            "Catalog /StructTreeRoot could not be resolved.".to_owned(),
        );
    };
    let Some(root) = root_obj.as_dict() else {
        return (
            false,
            "Catalog is missing /StructTreeRoot dictionary.".to_owned(),
        );
    };
    if !matches!(doc.lookup(root, "ParentTree"), Ok(tree) if tree.as_dict().is_some()) {
        return (
            false,
            "/StructTreeRoot is missing /ParentTree dictionary.".to_owned(),
        );
    }
    let role_map = doc.lookup_dict(root, "RoleMap").unwrap_or_default();
    let mut wrong: Vec<String> = Vec::new();
    let is_complete = each_tag(doc, root, |tag| {
        let is_mapped = role_map.contains_key(tag);
        let is_permitted = is_standard(resolve_role(&role_map, tag));
        if (is_mapped && is_standard(tag) || !is_permitted) && !wrong.iter().any(|old| old == tag) {
            list(&mut wrong, tag.to_owned());
        }
    });
    if !is_complete {
        return (false, "The structure tree has too many nodes.".to_owned());
    }
    if !wrong.is_empty() {
        let types = shown(&wrong, ", /");
        let message = weavon_ast::join_text!(
            "The /RoleMap does not map these structure types to one standard type: /",
            types,
            "."
        );
        return (false, message);
    }
    (
        true,
        "Catalog contains /StructTreeRoot with /ParentTree.".to_owned(),
    )
}

pub(super) fn resolve_role<'a>(role_map: &'a Dict, tag: &'a str) -> &'a str {
    let mut current = tag;
    for _ in 0..8 {
        match role_map.get(current).and_then(Object::as_name) {
            Some(next) if next != current => current = next,
            _ => break,
        }
    }
    current
}

pub(super) fn numbered_heading_level(tag: &str) -> Option<u8> {
    weavon_ast::match_name! { tag,
        "H1" => Some(1),
        "H2" => Some(2),
        "H3" => Some(3),
        "H4" => Some(4),
        "H5" => Some(5),
        "H6" => Some(6),
        _ => None,
    }
}

pub(super) fn check_heading_hierarchy(doc: &mut Document<'_>, catalog: &Dict) -> (bool, String) {
    let Ok(root_obj) = doc.lookup(catalog, "StructTreeRoot") else {
        return (
            false,
            "Missing /StructTreeRoot; cannot verify heading hierarchy.".to_owned(),
        );
    };
    let Some(root) = root_obj.as_dict() else {
        return (
            false,
            "Missing /StructTreeRoot; cannot verify heading hierarchy.".to_owned(),
        );
    };
    let role_map = doc.lookup_dict(root, "RoleMap").unwrap_or_default();
    let mut prev_level: Option<u8> = None;
    let mut heading_count = 0usize;
    let mut skips: Vec<String> = Vec::new();
    let is_complete = each_tag(doc, root, |tag| {
        let Some(level) = numbered_heading_level(resolve_role(&role_map, tag)) else {
            return;
        };
        heading_count += 1;
        match prev_level {
            Some(prev) if level > prev + 1 => {
                skips.push(weavon_ast::join_text!("H", prev, " -> H", level));
            }
            None if level > 1 => skips.push(weavon_ast::join_text!(
                "first heading is H",
                level,
                " (expected H1)"
            )),
            _ => {}
        }
        prev_level = Some(level);
    });

    if !is_complete {
        return (
            false,
            weavon_ast::join_text!(
                "Structure tree exceeded ",
                MAX_STRUCT_NODES,
                "-node limit; heading hierarchy audit is incomplete."
            ),
        );
    }

    if skips.is_empty() {
        (
            true,
            weavon_ast::join_text!(
                "Heading hierarchy is sequential across ",
                heading_count,
                " numbered heading(s)."
            ),
        )
    } else {
        (
            false,
            weavon_ast::join_text!(
                "Invalid heading hierarchy (PDF/UA-1 checkpoints 14-002/14-003): ",
                shown(&skips, ", "),
                "."
            ),
        )
    }
}

pub(super) fn skip_inline_image_data(lexer: &mut Lexer<'_>) {
    let data = lexer.data;
    let mut position = lexer.pos + 1;
    while position + 2 <= data.len() {
        if data.get(position - 1).is_some_and(|&b| is_white(b))
            && data.get(position..).is_some_and(|s| s.starts_with(b"EI"))
            && data
                .get(position + 2)
                .is_none_or(|&b| is_white(b) || is_delimiter(b))
        {
            lexer.pos = position + 2;
            return;
        }
        position += 1;
    }
    lexer.pos = data.len();
}

#[derive(Default)]
struct MarkedContent {
    issues: Vec<String>,
    forms: HashSet<u32>,
}

impl MarkedContent {
    /// A form that the stream draws outside a marked-content sequence must
    /// mark its own content.
    fn scan(
        &mut self,
        doc: &mut Document<'_>,
        content: &[u8],
        resources: &Rc<Dict>,
        place: &str,
        level: usize,
    ) {
        if level > MAX_XOBJECT_DEPTH {
            doc.limited = true;
            self.issues.push(weavon_ast::join_text!(
                place,
                ": form XObject nesting exceeded limit"
            ));
            return;
        }
        let mut depth: isize = 0;
        let mut untagged_op: Option<String> = None;
        let mut in_inline_dict = false;
        let mut name = String::new();
        let mut forms = Vec::new();
        let mut lexer = Lexer::new(content, 0);
        lexer.max_tokens = 2_000_000;
        loop {
            match lexer.next() {
                Ok(Some(Token::Keyword(word))) => {
                    if in_inline_dict {
                        if word == b"ID" {
                            in_inline_dict = false;
                            skip_inline_image_data(&mut lexer);
                        }
                        continue;
                    }
                    match word {
                        b"BMC" | b"BDC" => depth += 1,
                        b"EMC" => {
                            depth -= 1;
                            if depth < 0 {
                                break;
                            }
                        }
                        b"BI" => {
                            if depth == 0 && untagged_op.is_none() {
                                untagged_op = Some("BI".to_owned());
                            }
                            in_inline_dict = true;
                        }
                        b"Do" if depth == 0 => match form_of(doc, resources, &name) {
                            Some((id, form)) if self.forms.insert(id) => {
                                forms.push((std::mem::take(&mut name), form));
                            }
                            Some(_) => {}
                            None => untagged_op = untagged_op.or_else(|| Some("Do".to_owned())),
                        },
                        b"Tj" | b"TJ" | b"'" | b"\"" | b"S" | b"s" | b"f" | b"F" | b"f*" | b"B"
                        | b"B*" | b"b" | b"b*" | b"sh"
                            if depth == 0 && untagged_op.is_none() =>
                        {
                            untagged_op = Some(String::from_utf8_lossy(word).into_owned());
                        }
                        _ => {}
                    }
                }
                Ok(Some(Token::Name(operand))) => name = operand,
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => {
                    doc.limited |= lexer.at_token_limit();
                    self.issues.push(weavon_ast::join_text!(
                        place,
                        ": content stream tokenization exceeded limit"
                    ));
                    break;
                }
            }
        }
        if depth < 0 {
            self.issues.push(weavon_ast::join_text!(
                place,
                ": unmatched EMC (closed without matching BDC/BMC)"
            ));
        } else if depth != 0 {
            self.issues
                .push(format!("{place}: {depth} unclosed BDC/BMC sequence(s)"));
        }
        if let Some(op) = untagged_op {
            self.issues.push(format!(
                "{place}: untagged content operator '{op}' outside BDC/BMC or /Artifact sequence"
            ));
        }
        for (name, form) in forms {
            let place = weavon_ast::join_text!(place, " form /", name);
            match doc.decode_stream(&form) {
                Ok(Ok(content)) => {
                    let own = doc.lookup(&form.dict, "Resources").ok();
                    let own = own.and_then(|own| own.shared_dict().cloned());
                    let resources = own.as_ref().unwrap_or(resources);
                    self.scan(doc, &content, resources, &place, level + 1);
                }
                Ok(Err(reason)) => self.issues.push(weavon_ast::join_text!(
                    place,
                    ": stream decode failed: ",
                    reason
                )),
                Err(error) => self.issues.push(weavon_ast::join_text!(
                    place,
                    ": stream budget error: ",
                    error
                )),
            }
        }
    }
}

fn form_of(doc: &mut Document<'_>, resources: &Dict, name: &str) -> Option<(u32, Rc<Stream>)> {
    let xobjects = doc.lookup_dict(resources, "XObject").ok()?;
    let xobject = xobjects.get(name)?;
    let id = xobject.ref_id()?;
    let Ok(Object::Stream(stream)) = doc.resolve(xobject) else {
        return None;
    };
    let subtype = doc.lookup(&stream.dict, "Subtype").ok()?;
    (subtype.as_name() == Some("Form")).then_some((id, stream))
}

pub(super) fn check_balanced_marked_content(
    doc: &mut Document<'_>,
    pages: &[Page],
) -> (bool, String) {
    let mut marked = MarkedContent::default();
    for (page_idx, page) in pages.iter().enumerate() {
        let place = weavon_ast::join_text!("page ", page_idx + 1);
        match page_content_bytes(doc, page) {
            Ok(content) => marked.scan(doc, &content, &page.resources, &place, 0),
            Err(reason) => marked
                .issues
                .push(weavon_ast::join_text!(place, ": ", reason)),
        }
    }
    let issues = marked.issues;

    if issues.is_empty() {
        (
            true,
            weavon_ast::join_text!(
                "Marked-content BDC/BMC/EMC operators are balanced and cover all page content across ",
                pages.len(),
                " page(s)."
            ),
        )
    } else {
        (
            false,
            weavon_ast::join_text!(
                "Marked-content/tagging issue(s): ",
                shown(&issues, "; "),
                "."
            ),
        )
    }
}

pub(super) fn page_content_bytes(
    doc: &mut Document<'_>,
    page: &Page,
) -> std::result::Result<Vec<u8>, String> {
    let contents = match doc.lookup(&page.dict, "Contents") {
        Ok(obj) => obj,
        Err(err) => return Err(weavon_ast::join_text!("could not resolve /Contents: ", err)),
    };
    let mut out = Vec::new();
    match contents {
        Object::Null => {}
        Object::Stream(stream) => match doc.decode_stream(&stream) {
            Ok(Ok(data)) => out.extend_from_slice(&data),
            Ok(Err(msg)) => return Err(weavon_ast::join_text!("stream decode failed: ", msg)),
            Err(err) => return Err(weavon_ast::join_text!("stream budget error: ", err)),
        },
        Object::Array(items) => {
            for item in items.iter() {
                let Ok(Object::Stream(stream)) = doc.resolve(item) else {
                    continue;
                };
                match doc.decode_stream(&stream) {
                    Ok(Ok(data)) => {
                        out.extend_from_slice(&data);
                        out.push(b'\n');
                    }
                    Ok(Err(msg)) => {
                        return Err(weavon_ast::join_text!("stream decode failed: ", msg));
                    }
                    Err(err) => return Err(weavon_ast::join_text!("stream budget error: ", err)),
                }
            }
        }
        _ => {}
    }
    Ok(out)
}
