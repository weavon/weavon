use super::*;

#[derive(Clone, Copy)]
pub(super) struct McFrame {
    pub(super) is_artifact: bool,
    pub(super) is_figure: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct FigureMcid {
    pub(super) pg: Option<u32>,
    pub(super) stm: Option<u32>,
    pub(super) mcid: i64,
}

#[derive(Clone, Copy)]
pub(super) enum StreamScope {
    Page,
    Form(Option<u32>),
}

#[derive(Default)]
pub(super) struct FigureScanState {
    pub(super) active_forms: Vec<u32>,
    pub(super) visited_forms: HashSet<(u32, Option<u32>, bool, bool)>,
    pub(super) untagged: Vec<String>,
    pub(super) incomplete: Option<String>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "content stream image audit needs document, page id, stream scope, figure mcids, recursion state, and results"
)]
pub(super) fn scan_stream_untagged_images(
    doc: &mut Document<'_>,
    stream: &[u8],
    resources: &Rc<Dict>,
    page_idx: usize,
    page_obj_id: Option<u32>,
    stream_scope: StreamScope,
    figure_mcids: &HashSet<FigureMcid>,
    initial_artifact: bool,
    initial_figure: bool,
    depth: usize,
    state: &mut FigureScanState,
) {
    if depth > MAX_XOBJECT_DEPTH {
        state.incomplete.get_or_insert_with(|| {
            say!(
                "Form XObject nesting exceeded {}-level limit during /Figure audit",
                MAX_XOBJECT_DEPTH
            )
        });
        return;
    }
    let max_depth = doc.max_depth();
    let mut parser = Parser::new(stream, 0, max_depth);
    parser.lexer.max_tokens = MAX_CONTENT_TOKENS;
    let mut operands: Vec<Object> = Vec::new();
    let mut in_inline_dict = false;
    let mut mc_stack: Vec<McFrame> = Vec::new();

    let props_dict = doc.entry_dict(resources, "Properties");
    let xobj_dict = doc.entry_dict(resources, "XObject");

    loop {
        let token = match parser.lexer.next() {
            Ok(Some(tok)) => tok,
            Ok(None) | Err(_) => {
                doc.limited |= parser.lexer.at_token_limit();
                break;
            }
        };
        if in_inline_dict {
            if matches!(token, Token::Keyword(b"ID")) {
                in_inline_dict = false;
                skip_inline_image_data(&mut parser.lexer);
            }
            continue;
        }
        let Token::Keyword(op) = token else {
            if let Ok(obj) = parser.object_from(token, 0)
                && operands.len() < 256
            {
                operands.push(obj);
            }
            continue;
        };
        match op {
            b"BMC" => {
                let tag = operands.first().and_then(Object::as_name).unwrap_or("");
                // BMC carries no property dictionary and cannot reference a /StructTreeRoot /MCID.
                mc_stack.push(McFrame {
                    is_artifact: tag == "Artifact",
                    is_figure: false,
                });
            }
            b"BDC" => {
                let tag = operands.first().and_then(Object::as_name).unwrap_or("");
                let mcid = operands
                    .get(1)
                    .and_then(|o| marked_content_id(doc, props_dict.as_deref(), o));
                let mcid_in_fig = mcid
                    .is_some_and(|m| is_figure_mcid(figure_mcids, stream_scope, page_obj_id, m));
                mc_stack.push(McFrame {
                    is_artifact: tag == "Artifact",
                    is_figure: mcid_in_fig,
                });
            }
            b"EMC" => {
                mc_stack.pop();
            }
            b"BI" => {
                let in_artifact = initial_artifact || mc_stack.iter().any(|f| f.is_artifact);
                let in_figure = initial_figure || mc_stack.iter().any(|f| f.is_figure);
                if !in_artifact && !in_figure {
                    let image = say!("page {} inline image", page_idx + 1);
                    list(&mut state.untagged, image);
                }
                in_inline_dict = true;
            }
            b"Do" => {
                if let Some(name) = operands.last().and_then(Object::as_name)
                    && let Some(xobj_ref) = xobj_dict.as_ref().and_then(|d| d.get(name))
                {
                    let in_artifact = initial_artifact || mc_stack.iter().any(|f| f.is_artifact);
                    let in_figure = initial_figure || mc_stack.iter().any(|f| f.is_figure);
                    let ref_id = xobj_ref.ref_id();
                    if let Object::Stream(xstream) = doc.value(xobj_ref) {
                        let subtype = doc.entry(&xstream.dict, "Subtype");
                        match subtype.as_name() {
                            Some("Image") => {
                                if !in_artifact && !in_figure {
                                    let image = weavon_ast::join_text!(
                                        "page ",
                                        page_idx + 1,
                                        " image /",
                                        name
                                    );
                                    list(&mut state.untagged, image);
                                }
                            }
                            Some("Form") => {
                                let cyclic =
                                    ref_id.is_some_and(|id| state.active_forms.contains(&id));
                                let already_visited = ref_id.is_some_and(|id| {
                                    state.visited_forms.contains(&(
                                        id,
                                        page_obj_id,
                                        in_artifact,
                                        in_figure,
                                    ))
                                });
                                if !cyclic && !already_visited {
                                    if state.visited_forms.len() >= MAX_RESOURCE_NODES {
                                        state.incomplete.get_or_insert_with(|| {
                                            say!("Form XObject traversal exceeded {}-node limit during /Figure audit", MAX_RESOURCE_NODES)
                                        });
                                    } else {
                                        if let Some(id) = ref_id {
                                            state.visited_forms.insert((
                                                id,
                                                page_obj_id,
                                                in_artifact,
                                                in_figure,
                                            ));
                                        }
                                        if let Ok(Ok(form_bytes)) = doc.decode_stream(&xstream) {
                                            let sub_res = doc
                                                .entry_dict(&xstream.dict, "Resources")
                                                .unwrap_or_else(|| Rc::clone(resources));
                                            if let Some(id) = ref_id {
                                                state.active_forms.push(id);
                                            }
                                            scan_stream_untagged_images(
                                                doc,
                                                &form_bytes,
                                                &sub_res,
                                                page_idx,
                                                page_obj_id,
                                                StreamScope::Form(ref_id),
                                                figure_mcids,
                                                in_artifact,
                                                in_figure,
                                                depth + 1,
                                                state,
                                            );
                                            if ref_id.is_some() {
                                                state.active_forms.pop();
                                            }
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
        operands.clear();
    }
}

fn marked_content_id(
    doc: &mut Document<'_>,
    props_dict: Option<&Dict>,
    obj: &Object,
) -> Option<i64> {
    let properties = match obj {
        Object::Dict(properties) => Rc::clone(properties),
        Object::Name(name) => doc.entry_dict(props_dict?, name)?,
        _ => return None,
    };
    doc.entry(&properties, "MCID").as_i64()
}

fn is_figure_mcid(
    figure_mcids: &HashSet<FigureMcid>,
    stream_scope: StreamScope,
    page_obj_id: Option<u32>,
    mcid: i64,
) -> bool {
    let stm = match stream_scope {
        StreamScope::Page => None,
        StreamScope::Form(None) => return false,
        StreamScope::Form(form) => form,
    };
    [page_obj_id, None]
        .into_iter()
        .any(|pg| figure_mcids.contains(&FigureMcid { pg, stm, mcid }))
}

pub(super) fn check_figure_alt(
    doc: &mut Document<'_>,
    catalog: &Dict,
    pages: &[Page],
) -> (bool, String) {
    let Some(root) = doc.entry_dict(catalog, "StructTreeRoot") else {
        return (
            false,
            say!("Missing /StructTreeRoot; cannot verify Figure /Alt text."),
        );
    };
    let mut role_map = RoleMap::read(doc, &root);

    let mut figure_count = 0usize;
    let mut missing_alt = 0usize;
    let mut figure_mcids: HashSet<FigureMcid> = HashSet::new();
    let mut visited: HashSet<u32> = HashSet::new();
    let mut nodes = 0usize;
    let mut truncated = false;
    let mut stack: Vec<(Object, bool, Option<u32>)> = root
        .get("K")
        .cloned()
        .into_iter()
        .map(|k| (k, false, None))
        .collect();

    while let Some((item, in_figure, inherited_pg)) = stack.pop() {
        nodes += 1;
        if nodes > MAX_STRUCT_NODES {
            truncated = true;
            break;
        }
        if let Some(id) = item.ref_id()
            && !visited.insert(id)
        {
            continue;
        }
        match doc.value(&item) {
            Object::Int(mcid) if in_figure => {
                figure_mcids.insert(FigureMcid {
                    pg: inherited_pg,
                    stm: None,
                    mcid,
                });
            }
            Object::Array(kids) => {
                if nodes + stack.len() + kids.len() > MAX_STRUCT_NODES {
                    truncated = true;
                    break;
                }
                for kid in kids.iter().rev() {
                    stack.push((kid.clone(), in_figure, inherited_pg));
                }
            }
            Object::Dict(dict) => {
                if dict.get("Type").and_then(Object::as_name) == Some("MCR") {
                    if in_figure && let Some(mcid) = dict.get("MCID").and_then(Object::as_i64) {
                        let pg = dict.get("Pg").and_then(Object::ref_id).or(inherited_pg);
                        let stm = dict.get("Stm").and_then(Object::ref_id);
                        figure_mcids.insert(FigureMcid { pg, stm, mcid });
                    }
                    continue;
                }
                let pg = dict.get("Pg").and_then(Object::ref_id).or(inherited_pg);
                let mut child_in_figure = in_figure;
                if let Object::Name(tag) = doc.entry(&dict, "S")
                    && role_map.role(&tag) == Some("Figure")
                {
                    figure_count += 1;
                    child_in_figure = true;
                    let has_alt = has_non_empty_pdf_string(doc, &dict, "Alt")
                        || has_non_empty_pdf_string(doc, &dict, "ActualText");
                    if !has_alt {
                        missing_alt += 1;
                    }
                }
                if let Some(k) = dict.get("K") {
                    stack.push((k.clone(), child_in_figure, pg));
                }
            }
            _ => {}
        }
    }

    if truncated {
        doc.limited = true;
        return (
            false,
            say!(
                "Structure tree exceeded {}-node limit; /Figure /Alt audit is incomplete.",
                MAX_STRUCT_NODES
            ),
        );
    }

    let mut scan_state = FigureScanState::default();
    for (page_idx, page) in pages.iter().enumerate() {
        let Ok(stream) = page_content_bytes(doc, page) else {
            continue;
        };
        scan_stream_untagged_images(
            doc,
            &stream,
            &page.resources,
            page_idx,
            page.id,
            StreamScope::Page,
            &figure_mcids,
            false,
            false,
            0,
            &mut scan_state,
        );
    }

    if let Some(reason) = scan_state.incomplete {
        doc.limited = true;
        return (false, say!("{}; /Figure /Alt audit is incomplete.", reason));
    }

    if !scan_state.untagged.is_empty() {
        let shown = shown(&scan_state.untagged, ", ");
        let detail = if missing_alt > 0 {
            say!(
                "{} of {} /Figure structure element(s) are missing /Alt text, and visible content image(s) lack a /Figure tag: {}.",
                missing_alt,
                figure_count,
                shown
            )
        } else {
            say!(
                "Visible content image(s) lack a /Figure structure tag and /Alt text: {}.",
                shown
            )
        };
        return (false, detail);
    }

    if missing_alt == 0 {
        if figure_count == 0 {
            (true, say!("No /Figure structure elements found."))
        } else {
            (
                true,
                say!(
                    "All {} /Figure structure element(s) have non-empty /Alt text.",
                    figure_count
                ),
            )
        }
    } else {
        (
            false,
            say!(
                "{} of {} /Figure structure element(s) are missing non-empty /Alt text.",
                missing_alt,
                figure_count
            ),
        )
    }
}

pub(super) fn has_non_empty_pdf_string(doc: &mut Document<'_>, dict: &Dict, key: &str) -> bool {
    let value = doc.entry(dict, key);
    value
        .as_bytes()
        .is_some_and(|bytes| !text_string(bytes).trim().is_empty())
}
