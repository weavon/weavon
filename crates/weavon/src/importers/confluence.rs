//! Native `-f confluence` reader for Confluence Storage Format XML and HTML exports.
//!
//! Handles:
//! - Confluence Storage Format XML (`<ac:structured-macro>`, `<ac:task-list>`,
//!   `<ac:link>`, `<ac:image>`, `<ri:page>`, `<ri:attachment>`, `<ri:url>`),
//! - Confluence HTML space and page exports (`.confluence-information-macro`,
//!   `.code.panel`, `.expand-container`, `.confluenceTable`,
//!   `.confluence-embedded-file-wrapper`, `.inline-task-list`, chrome stripping
//!   of `#breadcrumb-section`, `#footer`, `.page-metadata` -> `Meta`),
//! - Confluence HTML/XML ZIP exports with strict ZIP-bomb & path-traversal checks
//!   and content-deduplicated attachments in `context.media`.

use std::collections::HashMap;
use weavon_ast::SortCold as _;

use weavon_archive::xml::{XmlElement, XmlLimits, XmlNode, XmlOptions};
use weavon_ast::callout::CalloutKind;
use weavon_ast::walk::walk_inlines_mut;
use weavon_ast::{Block, Inline, Meta, MetaValue, Pandoc, Text};
use weavon_core::shared::{stringify, stringify_meta};
use weavon_core::{Context, ReaderOptions, Result};
use weavon_tagsoup::{BorrowedTokenKind, BorrowedTokens, escape_into, render_close, render_open};

use super::{
    SlugPool, ZipBudget, decode_text, ensure_page_anchor, escape_html_attr, escape_html_text,
    init_media_dedup, is_external_or_special_url, is_html_void, is_zip_bytes, merge_page_into,
    meta_inlines, percent_decode_str, read_html_fragment, resolve_virtual_path, slugify,
    store_dedup_media, unpack_zip_entries, warn_escaping_archive_image,
};

/// Maximum recursion depth when walking Confluence XML DOM trees.
const MAX_XML_WALK_DEPTH: usize = 256;

/// Reads a Confluence export (Storage Format XML, HTML export, or ZIP export)
/// into a Pandoc AST.
///
/// # Errors
///
/// Returns [`weavon_core::Error::Parse`] if a ZIP archive is corrupt or violates archive
/// safety limits, or if HTML parsing exceeds configured limits.
pub fn read_confluence(
    bytes: &[u8],
    options: &ReaderOptions,
    context: &mut Context,
) -> Result<Pandoc> {
    if is_zip_bytes(bytes) {
        read_confluence_zip(bytes, options, context)
    } else {
        let text = decode_text(bytes);
        read_confluence_text(&text, options, context)
    }
}

/// Reads a Confluence Storage Format XML or HTML text document into a Pandoc AST.
pub fn read_confluence_text(
    text: &str,
    options: &ReaderOptions,
    context: &mut Context,
) -> Result<Pandoc> {
    if is_storage_format_xml(text) {
        parse_storage_xml(text, options, context)
    } else {
        parse_confluence_html(text, options, context)
    }
}

/// Returns `true` when `text` contains Confluence Storage Format XML tags.
pub fn is_storage_format_xml(text: &str) -> bool {
    text.contains("<ac:") || text.contains("<ri:")
}

fn read_confluence_zip(
    bytes: &[u8],
    options: &ReaderOptions,
    context: &mut Context,
) -> Result<Pandoc> {
    let mut budget = ZipBudget::from_limits(&context.limits);
    let mut entries = Vec::new();
    unpack_zip_entries(bytes, "", 0, &context.limits, &mut budget, &mut entries)?;

    let mut pages: Vec<(String, Vec<u8>)> = Vec::new();
    let mut media_entries: Vec<(String, Vec<u8>)> = Vec::new();

    for (path, data) in entries {
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".html")
            || lower.ends_with(".htm")
            || lower.ends_with(".xml")
            || lower.ends_with(".xhtml")
        {
            pages.push((path, data));
        } else if !lower.ends_with(".css") && !lower.ends_with(".js") {
            media_entries.push((path, data));
        }
    }

    // Place `index.html` first, then shallower paths, then lexicographical.
    pages.sort_cold_by(|a, b| {
        let a_idx = a.0.eq_ignore_ascii_case("index.html");
        let b_idx = b.0.eq_ignore_ascii_case("index.html");
        b_idx
            .cmp(&a_idx)
            .then_with(|| {
                a.0.bytes()
                    .filter(|&c| c == b'/')
                    .count()
                    .cmp(&b.0.bytes().filter(|&c| c == b'/').count())
            })
            .then_with(|| a.0.cmp(&b.0))
    });

    media_entries.sort_cold_by(|a, b| a.0.cmp(&b.0));
    let (mut hash_to_key, mut used_keys) = init_media_dedup(context);
    let mut media_lookup: HashMap<String, String> = HashMap::new();
    for (raw_path, data) in media_entries {
        let filename = raw_path.rsplit('/').next().unwrap_or(&raw_path);
        let (stem, ext) = match filename.rsplit_once('.') {
            Some((s, e)) => (s, Some(e)),
            None => (filename, None),
        };
        let key = store_dedup_media(context, stem, ext, data, &mut hash_to_key, &mut used_keys)
            .into_string();
        media_lookup.insert(raw_path.clone(), key.clone());
        media_lookup.insert(raw_path.to_ascii_lowercase(), key.clone());
        media_lookup
            .entry(filename.to_owned())
            .or_insert_with(|| key.clone());
        media_lookup
            .entry(format!("attachments/{}", filename))
            .or_insert(key);
    }

    struct ParsedPage {
        path: String,
        title: String,
        slug: String,
        doc: Pandoc,
    }

    let mut parsed_pages = Vec::with_capacity(pages.len());
    let mut used_slugs = SlugPool::default();
    let mut page_lookup: HashMap<String, String> = HashMap::new();

    for (path, data) in &pages {
        let text = decode_text(data);
        let doc = read_confluence_text(&text, options, context)?;
        let title = confluence_page_title(path, &doc);
        let slug = used_slugs.allocate(&slugify(&title));
        let anchor = format!("#{}", slug);
        page_lookup.insert(path.clone(), anchor.clone());
        page_lookup.insert(path.to_ascii_lowercase(), anchor.clone());
        if let Some(base_name) = path.rsplit('/').next() {
            page_lookup
                .entry(base_name.to_owned())
                .or_insert_with(|| anchor.clone());
            page_lookup
                .entry(base_name.to_ascii_lowercase())
                .or_insert(anchor);
        }
        parsed_pages.push(ParsedPage {
            path: path.clone(),
            title,
            slug,
            doc,
        });
    }

    let mut combined = Pandoc::default();
    for (idx, mut page) in parsed_pages.into_iter().enumerate() {
        let base_dir = match page.path.rsplit_once('/') {
            Some((d, _)) => d,
            None => "",
        };
        rewrite_confluence_links(
            &mut page.doc,
            base_dir,
            &page_lookup,
            &media_lookup,
            context,
        );
        ensure_page_anchor(&mut page.doc, &page.title, &page.slug);
        merge_page_into(&mut combined, page.doc, idx == 0);
    }

    Ok(combined)
}

fn confluence_page_title(path: &str, doc: &Pandoc) -> String {
    if let Some(Block::Header(h)) = doc.blocks.first() {
        let text = stringify(&h.2).into_string();
        if !text.trim().is_empty() {
            return text.trim().to_owned();
        }
    }
    if let Some(meta_title) = doc.meta.get("title") {
        let text = stringify_meta(meta_title).into_string();
        if !text.trim().is_empty() {
            return text.trim().to_owned();
        }
    }
    let filename = path.rsplit('/').next().unwrap_or(path);
    filename
        .rsplit_once('.')
        .map_or(filename, |(s, _)| s)
        .to_owned()
}

fn rewrite_confluence_links(
    doc: &mut Pandoc,
    base_dir: &str,
    page_lookup: &HashMap<String, String>,
    media_lookup: &HashMap<String, String>,
    context: &mut Context,
) {
    #[inline(never)]
    fn lookup_ci<'a>(
        map: &'a HashMap<String, String>,
        resolved: &str,
        decoded: &str,
    ) -> Option<&'a String> {
        map.get(resolved)
            .or_else(|| map.get(&resolved.to_ascii_lowercase()))
            .or_else(|| map.get(decoded))
            .or_else(|| map.get(&decoded.to_ascii_lowercase()))
    }
    #[inline(never)]
    fn visit(
        inline: &mut Inline,
        base_dir: &str,
        media_lookup: &HashMap<String, String>,
        page_lookup: &HashMap<String, String>,
        context: &mut Context,
    ) {
        match inline {
            Inline::Image(b) => {
                let (_, _, target) = &mut **b;
                let raw_url = target.url.to_string();
                if is_external_or_special_url(&raw_url) {
                    return;
                }
                let path_part = raw_url.split(['?', '#']).next().unwrap_or(&raw_url);
                let decoded = percent_decode_str(path_part);
                let Some(resolved) = resolve_virtual_path(base_dir, &decoded) else {
                    warn_escaping_archive_image(context, &raw_url);
                    target.url = Text::default();
                    return;
                };
                if let Some(key) = lookup_ci(media_lookup, &resolved, &decoded) {
                    target.url = weavon_core::shared::text_from(key.as_str());
                }
            }
            Inline::Link(b) => {
                let (_, _, target) = &mut **b;
                let raw_url = target.url.to_string();
                if is_external_or_special_url(&raw_url) {
                    return;
                }
                let (path_part, frag) = match raw_url.split_once('#') {
                    Some((p, f)) => (p, Some(f)),
                    None => (raw_url.as_str(), None),
                };
                let decoded = percent_decode_str(path_part);
                let Some(resolved) = resolve_virtual_path(base_dir, &decoded) else {
                    return;
                };
                if let Some(key) = lookup_ci(media_lookup, &resolved, &decoded) {
                    target.url = weavon_core::shared::text_from(key.as_str());
                    return;
                }
                if let Some(anchor) = lookup_ci(page_lookup, &resolved, &decoded) {
                    target.url = match frag {
                        Some(f) if !f.is_empty() => weavon_core::shared::text_owned(format!(
                            "#{}",
                            slugify(&percent_decode_str(f))
                        )),
                        _ => weavon_core::shared::text_from(anchor.as_str()),
                    };
                }
            }
            _ => {}
        }
    }
    walk_inlines_mut(doc, |inline| {
        visit(inline, base_dir, media_lookup, page_lookup, context);
    });
}

// ---------------------------------------------------------------------------
// Confluence Storage Format XML
// ---------------------------------------------------------------------------

fn parse_storage_xml(xml: &str, options: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
    let wrapped = wrap_storage_fragment(xml);
    let limits = XmlLimits::for_document(context);
    let xml_opts = XmlOptions {
        html_entities: true,
        extra_entities: None,
    };
    let html = match weavon_archive::xml::parse(&wrapped, &limits, xml_opts) {
        Ok(doc) => {
            let mut out = String::with_capacity(xml.len());
            render_storage_children(&doc.root.children, 0, &mut out);
            out
        }
        Err(error) => {
            if let Some(refusal) = error.native_refusal("Confluence") {
                return Err(refusal);
            }
            // Lenient fallback for slightly malformed XHTML Storage Format fragments.
            storage_fallback_tagsoup(xml)
        }
    };
    read_html_fragment(&html, options, context)
}

fn wrap_storage_fragment(xml: &str) -> String {
    let mut body = xml.trim_start();
    // Strip leading `<?xml ... ?>` and `<!DOCTYPE ...>` declarations so HTML-wrapped
    // Confluence Storage Format fragments parse cleanly inside a namespace root.
    loop {
        if body
            .get(..5)
            .is_some_and(|head| head.eq_ignore_ascii_case("<?xml"))
            && let Some((_, tail)) = body.split_once("?>")
        {
            body = tail.trim_start();
            continue;
        }
        if body
            .get(..9)
            .is_some_and(|head| head.eq_ignore_ascii_case("<!doctype"))
            && let Some((_, tail)) = body.split_once('>')
        {
            body = tail.trim_start();
            continue;
        }
        break;
    }
    let normalized = self_close_html_void_tags(body);
    crate::util::cat3(
        r#"<confluence-root xmlns:ac="urn:atlassian:ac" xmlns:ri="urn:atlassian:ri" xmlns:at="urn:atlassian:at">"#,
        &normalized,
        "</confluence-root>",
    )
}

/// Self-closes unclosed HTML5 void tags (such as `<meta ...>`, `<br>`, `<hr>`, `<img>`)
/// outside CDATA sections and comments so HTML documents embedding `<ac:*>` macros parse
/// cleanly as XML.
fn self_close_html_void_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let rest = &input[i..];
        if rest.starts_with("<![CDATA[") {
            let end = rest.find("]]>").map_or(rest.len(), |pos| pos + 3);
            out.push_str(&rest[..end]);
            i += end;
            continue;
        }
        if rest.starts_with("<!--") {
            let end = rest.find("-->").map_or(rest.len(), |pos| pos + 3);
            out.push_str(&rest[..end]);
            i += end;
            continue;
        }
        if bytes[i] == b'<' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_alphabetic() {
            let name_start = i + 1;
            let mut name_end = name_start;
            while name_end < bytes.len()
                && (bytes[name_end].is_ascii_alphanumeric()
                    || matches!(bytes[name_end], b'-' | b':' | b'_'))
            {
                name_end += 1;
            }
            let tag_name = &input[name_start..name_end];
            // Scan to matching `>` respecting quoted attribute values and stopping at an unquoted `<`.
            let mut j = name_end;
            let mut quote: Option<(u8, usize)> = None;
            while j < bytes.len() {
                let b = bytes[j];
                match quote {
                    Some((q, _)) if b == q => quote = None,
                    Some(_) => {}
                    None if b == b'"' || b == b'\'' => quote = Some((b, j)),
                    None if b == b'>' || b == b'<' => break,
                    None => {}
                }
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'>' {
                let raw_tag = &input[i..=j];
                let lower = tag_name.to_ascii_lowercase();
                let already_closed = input[name_end..j].trim_end().ends_with('/');
                if is_xhtml_void(&lower) && !already_closed {
                    out.push_str(&input[i..j]);
                    out.push_str(" />");
                } else {
                    out.push_str(raw_tag);
                }
                i = j + 1;
                continue;
            }
            if j < bytes.len() && bytes[j] == b'<' {
                out.push_str(&input[i..j]);
                i = j;
                continue;
            }
            if let Some((_, quote_pos)) = quote {
                out.push_str(&input[i..=quote_pos]);
                i = quote_pos + 1;
                continue;
            }
            out.push_str(rest);
            break;
        }
        if let Some(ch) = rest.chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn render_storage_children(nodes: &[XmlNode], depth: usize, out: &mut String) {
    if depth >= MAX_XML_WALK_DEPTH {
        return;
    }
    for node in nodes {
        match node {
            XmlNode::Text(t) => out.push_str(&escape_html_text(t)),
            XmlNode::Element(el) => render_storage_element(el, depth + 1, out),
        }
    }
}

fn render_storage_element(el: &XmlElement, depth: usize, out: &mut String) {
    if depth >= MAX_XML_WALK_DEPTH {
        return;
    }
    let prefix = el.name.prefix.as_deref().unwrap_or("");
    let local = el.name.local.as_str();

    if prefix.eq_ignore_ascii_case("ac") {
        match local {
            "structured-macro" | "macro" => {
                render_structured_macro(el, depth, out);
                return;
            }
            "task-list" => {
                out.push_str(r#"<ul class="task-list">"#);
                for child in &el.children {
                    if let XmlNode::Element(task) = child
                        && task.name.local == "task"
                    {
                        render_ac_task(task, depth + 1, out);
                    }
                }
                out.push_str("</ul>");
                return;
            }
            "task" => {
                out.push_str(r#"<ul class="task-list">"#);
                render_ac_task(el, depth + 1, out);
                out.push_str("</ul>");
                return;
            }
            "link" => {
                render_ac_link(el, depth, out);
                return;
            }
            "image" => {
                render_ac_image(el, out);
                return;
            }
            "layout" | "layout-section" | "layout-cell" | "rich-text-body" => {
                render_storage_children(&el.children, depth + 1, out);
                return;
            }
            "emoticon" => {
                if let Some(name) = xml_attr(el, "name") {
                    out.push_str(emoticon_text(name));
                }
                return;
            }
            _ => {
                render_storage_children(&el.children, depth + 1, out);
                return;
            }
        }
    }

    if prefix.eq_ignore_ascii_case("ri") {
        // Standalone `<ri:*>` outside `<ac:link>` / `<ac:image>`.
        if local == "attachment"
            && let Some(file) = xml_attr(el, "filename")
        {
            let href = safe_attachment_href(file);
            crate::util::push_parts(
                out,
                &[
                    r#"<a href=""#,
                    &escape_html_attr(&href),
                    r#"">"#,
                    &escape_html_text(file),
                    "</a>",
                ],
            );
        } else if local == "page"
            && let Some(title) = xml_attr(el, "content-title")
        {
            let href = crate::util::cat2(&slugify(title), ".html");
            crate::util::push_parts(
                out,
                &[
                    r#"<a href=""#,
                    &escape_html_attr(&href),
                    r#"">"#,
                    &escape_html_text(title),
                    "</a>",
                ],
            );
        } else if local == "user"
            && let Some(ident) = user_mention_ident(el)
        {
            push_user_mention(out, ident);
        }
        return;
    }

    if local == "confluence-root" {
        render_storage_children(&el.children, depth + 1, out);
        return;
    }

    // Standard XHTML element pass-through.
    let lower = local.to_ascii_lowercase();
    out.push('<');
    out.push_str(&lower);
    for (k, v) in &el.attrs {
        if k.prefix.is_some() {
            continue;
        }
        let k_lower = k.local.to_ascii_lowercase();
        if k_lower == "style" {
            continue;
        }
        out.push(' ');
        out.push_str(&k_lower);
        out.push_str("=\"");
        out.push_str(&escape_html_attr(v));
        out.push('"');
    }
    if is_xhtml_void(&lower) && el.children.is_empty() {
        out.push_str(" />");
        return;
    }
    out.push('>');
    if lower == "time"
        && xml_text_content(el).trim().is_empty()
        && let Some(dt) = xml_attr(el, "datetime")
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        out.push_str(&escape_html_text(dt));
    } else {
        render_storage_children(&el.children, depth + 1, out);
    }
    out.push_str("</");
    out.push_str(&lower);
    out.push('>');
}

fn render_structured_macro(el: &XmlElement, depth: usize, out: &mut String) {
    let macro_name = xml_attr(el, "name").unwrap_or("").to_ascii_lowercase();
    let mut params: HashMap<String, String> = HashMap::new();
    let mut rich_body: Option<&XmlElement> = None;
    let mut plain_body: Option<String> = None;

    for child in &el.children {
        if let XmlNode::Element(ch) = child {
            match ch.name.local.as_str() {
                "parameter" => {
                    if let Some(pname) = xml_attr(ch, "name") {
                        params.insert(pname.to_ascii_lowercase(), xml_text_content(ch));
                    }
                }
                "rich-text-body" => rich_body = Some(ch),
                "plain-text-body" => plain_body = Some(xml_text_content(ch)),
                _ => {}
            }
        }
    }

    match macro_name.as_str() {
        "info" | "note" | "warning" | "tip" | "caution" | "important" | "error" => {
            let kind = confluence_macro_to_callout_kind(&macro_name);
            let title = params
                .get("title")
                .map(|t| t.trim())
                .filter(|t| !t.is_empty());
            push_callout_open(out, kind.as_str(), title);
            if let Some(body) = rich_body {
                render_storage_children(&body.children, depth + 1, out);
            } else if let Some(text) = plain_body {
                crate::util::push_parts(out, &["<p>", &escape_html_text(&text), "</p>"]);
            }
            out.push_str("</div>");
        }
        "code" | "noformat" => {
            let lang = params
                .get("language")
                .map(|l| normalize_code_lang(l))
                .filter(|l| !l.is_empty());
            let code_text = plain_body
                .or_else(|| rich_body.map(xml_text_content))
                .unwrap_or_default();
            out.push_str("<pre>");
            push_code_open(out, lang.as_deref());
            crate::util::push_parts(out, &[&escape_html_text(&code_text), "</code></pre>"]);
        }
        "expand" => {
            let title = params
                .get("title")
                .map(|t| t.trim())
                .filter(|t| !t.is_empty())
                .unwrap_or("Details");
            crate::util::push_parts(
                out,
                &[
                    r#"<div class="expand" title=""#,
                    &escape_html_attr(title),
                    r#"">"#,
                ],
            );
            if let Some(body) = rich_body {
                render_storage_children(&body.children, depth + 1, out);
            } else if let Some(text) = plain_body {
                crate::util::push_parts(out, &["<p>", &escape_html_text(&text), "</p>"]);
            }
            out.push_str("</div>");
        }
        "toc" | "children" | "pagetree" | "recently-updated" => {
            // Navigation/TOC macros are stripped as boilerplate.
        }
        "panel" => {
            out.push_str(r#"<div class="panel""#);
            if let Some(t) = params
                .get("title")
                .map(|t| t.trim())
                .filter(|t| !t.is_empty())
            {
                crate::util::push_parts(out, &[r#" title=""#, &escape_html_attr(t), "\""]);
            }
            out.push('>');
            if let Some(body) = rich_body {
                render_storage_children(&body.children, depth + 1, out);
            }
            out.push_str("</div>");
        }
        "anchor" => {
            if let Some(name) = params.get("").or_else(|| params.get("name")) {
                let id = slugify(name);
                crate::util::push_parts(
                    out,
                    &[r#"<span id=""#, &escape_html_attr(&id), r#""></span>"#],
                );
            }
        }
        "status" => {
            if let Some(label) = params
                .get("title")
                .map(|t| t.trim())
                .filter(|t| !t.is_empty())
            {
                let colour = params
                    .get("colour")
                    .or_else(|| params.get("color"))
                    .map(|c| slugify(c))
                    .filter(|c| !c.is_empty());
                push_status_span(out, label, colour.as_deref());
            }
        }
        _ => {
            if let Some(body) = rich_body {
                render_storage_children(&body.children, depth + 1, out);
            } else if let Some(text) = plain_body {
                out.push_str("<pre><code>");
                out.push_str(&escape_html_text(&text));
                out.push_str("</code></pre>");
            }
        }
    }
}

fn render_ac_task(task: &XmlElement, depth: usize, out: &mut String) {
    let mut complete = false;
    let mut body: Option<&XmlElement> = None;
    for child in &task.children {
        if let XmlNode::Element(ch) = child {
            match ch.name.local.as_str() {
                "task-status" => {
                    let status = xml_text_content(ch);
                    complete = status.trim().eq_ignore_ascii_case("complete");
                }
                "task-body" => body = Some(ch),
                _ => {}
            }
        }
    }
    out.push_str("<li>");
    out.push_str(if complete { "☒ " } else { "☐ " });
    if let Some(body_el) = body {
        render_storage_children(&body_el.children, depth + 1, out);
    }
    out.push_str("</li>");
}

fn user_mention_ident(el: &XmlElement) -> Option<&str> {
    xml_attr(el, "username")
        .or_else(|| xml_attr(el, "userkey"))
        .or_else(|| xml_attr(el, "account-id"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn push_user_mention(out: &mut String, ident: &str) {
    if !ident.starts_with('@') {
        out.push('@');
    }
    out.push_str(&escape_html_text(ident));
}

fn render_ac_link(el: &XmlElement, depth: usize, out: &mut String) {
    let anchor = xml_attr(el, "anchor");
    let mut href = String::new();
    let mut default_label = String::new();
    let mut custom_plain: Option<String> = None;
    let mut custom_rich: Option<&XmlElement> = None;
    let mut is_user_mention = false;
    let mut user_ident: Option<String> = None;

    for child in &el.children {
        if let XmlNode::Element(ch) = child {
            match ch.name.local.as_str() {
                "page" => {
                    if let Some(title) = xml_attr(ch, "content-title") {
                        href = format!("{}.html", slugify(title));
                        default_label = title.to_owned();
                    }
                }
                "attachment" => {
                    if let Some(file) = xml_attr(ch, "filename") {
                        href = safe_attachment_href(file);
                        default_label = file.to_owned();
                    }
                }
                "url" => {
                    if let Some(val) = xml_attr(ch, "value")
                        && !is_unsafe_url(val)
                    {
                        href = val.to_owned();
                        default_label = val.to_owned();
                    }
                }
                "user" => {
                    is_user_mention = true;
                    if let Some(ident) = user_mention_ident(ch) {
                        user_ident = Some(ident.to_owned());
                    }
                }
                "plain-text-link-body" => {
                    let txt = xml_text_content(ch);
                    if !txt.trim().is_empty() {
                        custom_plain = Some(txt);
                    }
                }
                "link-body" => custom_rich = Some(ch),
                _ => {}
            }
        }
    }

    if is_user_mention && href.is_empty() && anchor.is_none_or(str::is_empty) {
        if let Some(rich) = custom_rich {
            render_storage_children(&rich.children, depth + 1, out);
        } else if let Some(plain) = custom_plain {
            out.push_str(&escape_html_text(&plain));
        } else if let Some(ident) = user_ident {
            push_user_mention(out, &ident);
        }
        return;
    }

    if let Some(anc) = anchor.filter(|a| !a.is_empty()) {
        href.push('#');
        href.push_str(&slugify(anc));
        if default_label.is_empty() {
            default_label = anc.to_owned();
        }
    }
    if href.is_empty() {
        href = "#".to_owned();
    }

    crate::util::push_parts(out, &[r#"<a href=""#, &escape_html_attr(&href), r#"">"#]);
    if let Some(rich) = custom_rich {
        render_storage_children(&rich.children, depth + 1, out);
    } else if let Some(plain) = custom_plain {
        out.push_str(&escape_html_text(&plain));
    } else {
        out.push_str(&escape_html_text(&default_label));
    }
    out.push_str("</a>");
}

fn render_ac_image(el: &XmlElement, out: &mut String) {
    let mut src = String::new();
    let mut default_alt = String::new();

    for child in &el.children {
        if let XmlNode::Element(ch) = child {
            match ch.name.local.as_str() {
                "attachment" => {
                    if let Some(file) = xml_attr(ch, "filename") {
                        src = safe_attachment_href(file);
                        default_alt = file.to_owned();
                    }
                }
                "url" => {
                    if let Some(val) = xml_attr(ch, "value")
                        && !is_unsafe_url(val)
                    {
                        src = val.to_owned();
                    }
                }
                _ => {}
            }
        }
    }

    if src.is_empty() {
        return;
    }
    let alt = xml_attr(el, "alt")
        .or_else(|| xml_attr(el, "title"))
        .unwrap_or(&default_alt);
    crate::util::push_parts(
        out,
        &[
            r#"<img src=""#,
            &escape_html_attr(&src),
            r#"" alt=""#,
            &escape_html_attr(alt),
            r#"" />"#,
        ],
    );
}

#[inline(never)]
fn push_callout_open(out: &mut String, kind_str: &str, title: Option<&str>) {
    crate::util::push_parts(
        out,
        &[
            r#"<div class="callout callout-"#,
            kind_str,
            r#"" kind=""#,
            kind_str,
            "\"",
        ],
    );
    if let Some(t) = title {
        crate::util::push_parts(out, &[r#" title=""#, &escape_html_attr(t), "\""]);
    }
    out.push('>');
}

#[inline(never)]
fn push_code_open(out: &mut String, lang: Option<&str>) {
    match lang {
        Some(l) => crate::util::push_parts(
            out,
            &[r#"<code class="language-"#, &escape_html_attr(l), r#"">"#],
        ),
        None => out.push_str("<code>"),
    }
}

#[inline(never)]
fn push_status_span(out: &mut String, label: &str, colour: Option<&str>) {
    match colour {
        Some(c) if !c.is_empty() => crate::util::push_parts(
            out,
            &[
                r#"<span class="status status-"#,
                &escape_html_attr(c),
                r#"">"#,
                &escape_html_text(label),
                "</span>",
            ],
        ),
        _ => crate::util::push_parts(
            out,
            &[
                r#"<span class="status">"#,
                &escape_html_text(label),
                "</span>",
            ],
        ),
    }
}

fn storage_fallback_tagsoup(xml: &str) -> String {
    // Strip `<ac:...>` and `<ri:...>` wrappers gracefully while skipping `<ac:parameter>` metadata,
    // except preserving `<ac:structured-macro ac:name="status">` title/colour badges.
    #[derive(Default)]
    struct StatusMacro {
        title: String,
        colour: String,
    }
    enum MacroFrame {
        Status(StatusMacro),
        Other,
    }
    enum ParamCapture {
        Skip,
        StatusTitle,
        StatusColour,
    }
    let emit_status = |status: StatusMacro, out: &mut String| {
        let label = status.title.trim();
        if label.is_empty() {
            return;
        }
        let colour = slugify(&status.colour);
        push_status_span(out, label, Some(&colour));
    };

    let tokens = weavon_tagsoup::tokenize_borrowed(xml);
    let mut out = String::with_capacity(xml.len());
    let mut macros: Vec<MacroFrame> = Vec::new();
    let mut params: Vec<ParamCapture> = Vec::new();
    for token in &tokens.tokens {
        match &token.kind {
            BorrowedTokenKind::Text(t) => match params.last() {
                None => escape_into(t, &mut out),
                Some(ParamCapture::Skip) => {}
                Some(ParamCapture::StatusTitle) => {
                    if let Some(MacroFrame::Status(status)) = macros.last_mut() {
                        status.title.push_str(t);
                    }
                }
                Some(ParamCapture::StatusColour) => {
                    if let Some(MacroFrame::Status(status)) = macros.last_mut() {
                        status.colour.push_str(t);
                    }
                }
            },
            BorrowedTokenKind::Open(name, range) => {
                let raw_attrs = tokens.attrs.get(range.as_range()).unwrap_or(&[]);
                let ac_name = || {
                    raw_attrs
                        .iter()
                        .find(|(k, _)| {
                            k.eq_ignore_ascii_case("ac:name") || k.eq_ignore_ascii_case("name")
                        })
                        .map(|(_, v)| v.as_ref())
                };
                if name.eq_ignore_ascii_case("ac:structured-macro") {
                    if ac_name().is_some_and(|v| v.eq_ignore_ascii_case("status")) {
                        macros.push(MacroFrame::Status(StatusMacro::default()));
                    } else {
                        macros.push(MacroFrame::Other);
                    }
                    continue;
                }
                if name.eq_ignore_ascii_case("ac:parameter") {
                    let capture = if params.is_empty()
                        && matches!(macros.last(), Some(MacroFrame::Status(_)))
                    {
                        match ac_name() {
                            Some(n) if n.eq_ignore_ascii_case("title") => ParamCapture::StatusTitle,
                            Some(n)
                                if n.eq_ignore_ascii_case("colour")
                                    || n.eq_ignore_ascii_case("color") =>
                            {
                                ParamCapture::StatusColour
                            }
                            _ => ParamCapture::Skip,
                        }
                    } else {
                        ParamCapture::Skip
                    };
                    params.push(capture);
                    continue;
                }
                if !params.is_empty() || name.contains(':') {
                    continue;
                }
                let attrs: Vec<(Text, Text)> = raw_attrs
                    .iter()
                    .map(|(k, v)| {
                        (
                            weavon_core::shared::text_from(k.as_ref()),
                            weavon_core::shared::text_from(v.as_ref()),
                        )
                    })
                    .collect();
                render_open(name, &attrs, &mut out);
            }
            BorrowedTokenKind::Close(name) => {
                if name.eq_ignore_ascii_case("ac:parameter") {
                    params.pop();
                    continue;
                }
                if name.eq_ignore_ascii_case("ac:structured-macro") {
                    if let Some(MacroFrame::Status(status)) = macros.pop() {
                        emit_status(status, &mut out);
                    }
                    continue;
                }
                if params.is_empty() && !name.contains(':') {
                    render_close(name, &mut out);
                }
            }
            BorrowedTokenKind::Comment(_) => {}
        }
    }
    while let Some(frame) = macros.pop() {
        if let MacroFrame::Status(status) = frame {
            emit_status(status, &mut out);
        }
    }
    out
}

fn xml_attr<'a>(el: &'a XmlElement, local: &str) -> Option<&'a str> {
    el.attrs
        .iter()
        .find(|(k, _)| k.local.eq_ignore_ascii_case(local))
        .map(|(_, v)| v.as_str())
}

fn xml_text_content(el: &XmlElement) -> String {
    let mut out = String::new();
    let mut stack: Vec<&XmlNode> = el.children.iter().rev().collect();
    let mut steps = 0usize;
    while let Some(node) = stack.pop() {
        steps += 1;
        if steps > 100_000 {
            break;
        }
        match node {
            XmlNode::Text(t) => out.push_str(t),
            XmlNode::Element(ch) => {
                for grand in ch.children.iter().rev() {
                    stack.push(grand);
                }
            }
        }
    }
    out
}

fn safe_attachment_href(filename: &str) -> String {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    let clean: String = base
        .chars()
        .filter(|&c| c != '\0' && c != '/' && c != '\\' && c != ':')
        .collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        "attachments/file".to_owned()
    } else {
        format!("attachments/{}", clean)
    }
}

fn is_unsafe_url(url: &str) -> bool {
    let compact: String = url
        .chars()
        .filter(|c| !c.is_ascii_control() && !c.is_ascii_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    compact.starts_with("javascript:") || compact.starts_with("vbscript:")
}

fn is_xhtml_void(lower: &str) -> bool {
    is_html_void(lower)
}

fn confluence_macro_to_callout_kind(name: &str) -> CalloutKind {
    match name {
        "info" | "information" => CalloutKind::Info,
        "note" => CalloutKind::Note,
        "warning" => CalloutKind::Warning,
        "tip" | "hint" => CalloutKind::Tip,
        "caution" => CalloutKind::Caution,
        "important" => CalloutKind::Important,
        "error" | "danger" => CalloutKind::Danger,
        other => CalloutKind::parse(other),
    }
}

fn normalize_code_lang(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "py" => "python".to_owned(),
        "js" => "javascript".to_owned(),
        "ts" => "typescript".to_owned(),
        "sh" | "shell" => "bash".to_owned(),
        "rs" => "rust".to_owned(),
        "yml" => "yaml".to_owned(),
        "none" | "text" | "plain" => String::new(),
        other => other
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '#'))
            .collect(),
    }
}

fn emoticon_text(name: &str) -> &'static str {
    match name {
        "tick" => "✅",
        "cross" => "❌",
        "warning" => "⚠️",
        "information" => "ℹ️",
        "light-on" => "💡",
        "question" => "❓",
        _ => "",
    }
}

// ---------------------------------------------------------------------------
// Confluence HTML space/page export
// ---------------------------------------------------------------------------

fn parse_confluence_html(
    html: &str,
    options: &ReaderOptions,
    context: &mut Context,
) -> Result<Pandoc> {
    let rewritten = rewrite_confluence_html(html);
    let mut doc = read_html_fragment(&rewritten.html, options, context)?;
    apply_confluence_meta(&rewritten, &mut doc.meta);
    Ok(doc)
}

struct RewrittenConfluenceHtml {
    html: String,
    title: Option<String>,
    author: Option<String>,
    date: Option<String>,
}

fn apply_confluence_meta(info: &RewrittenConfluenceHtml, meta: &mut Meta) {
    if let Some(title) = &info.title
        && doc_meta_missing(meta, "title")
    {
        meta.insert("title", meta_inlines(title));
    }
    if let Some(author) = &info.author
        && doc_meta_missing(meta, "author")
    {
        meta.insert("author", MetaValue::MetaList(vec![meta_inlines(author)]));
    }
    if let Some(date) = &info.date
        && doc_meta_missing(meta, "date")
    {
        meta.insert("date", meta_inlines(date));
    }
}

fn doc_meta_missing(meta: &Meta, key: &str) -> bool {
    meta.get(key).is_none()
}

fn rewrite_confluence_html(input: &str) -> RewrittenConfluenceHtml {
    let tokens = weavon_tagsoup::tokenize_borrowed(input);
    let mut out = String::with_capacity(input.len());
    let mut title: Option<String> = None;
    let mut author: Option<String> = None;
    let mut date: Option<String> = None;

    enum Frame {
        Normal(String),
        CloseTags {
            source: String,
            close: Vec<&'static str>,
        },
        Unwrap(String),
        Skip(String),
    }

    let mut stack: Vec<Frame> = Vec::new();
    let mut skip_depth = 0usize;
    let mut in_task_list = false;
    let mut i = 0usize;

    while let Some(token) = tokens.tokens.get(i) {
        match &token.kind {
            BorrowedTokenKind::Text(t) => {
                if skip_depth == 0 {
                    escape_into(t, &mut out);
                }
            }
            BorrowedTokenKind::Comment(_) => {}
            BorrowedTokenKind::Open(name, range) => {
                let lower = name.to_ascii_lowercase();
                let attrs = tokens.attrs.get(range.as_range()).unwrap_or(&[]);
                let id_attr = find_attr(attrs, "id").unwrap_or("");
                let class_attr = find_attr(attrs, "class").unwrap_or("");

                if skip_depth > 0 {
                    if !is_xhtml_void(&lower) && !lower.starts_with(['!', '?']) && stack.len() < 512
                    {
                        stack.push(Frame::Skip(lower));
                        skip_depth += 1;
                    }
                    i += 1;
                    continue;
                }

                // Strip navigation, breadcrumb, footer, script, style chrome.
                if matches!(lower.as_str(), "style" | "script")
                    || matches!(
                        id_attr,
                        "breadcrumb-section"
                            | "breadcrumbs"
                            | "footer"
                            | "footer-logo"
                            | "navigation"
                    )
                    || has_cls(class_attr, "breadcrumbs")
                    || has_cls(class_attr, "footer-body")
                    || has_cls(class_attr, "page-navigation")
                    || has_cls(class_attr, "noprint")
                    || has_cls(class_attr, "aui-icon")
                    || has_cls(class_attr, "expand-control")
                    || has_cls(class_attr, "codeHeader")
                {
                    if !is_xhtml_void(&lower) && !lower.starts_with(['!', '?']) && stack.len() < 512
                    {
                        stack.push(Frame::Skip(lower));
                        skip_depth = 1;
                    }
                    i += 1;
                    continue;
                }

                // Extract author/date from `.page-metadata`, then strip chrome.
                if has_cls(class_attr, "page-metadata") {
                    let meta_text = collect_elem_text(&tokens, i, &lower);
                    let (parsed_author, parsed_date) = parse_confluence_page_metadata(&meta_text);
                    if author.is_none() {
                        author = parsed_author;
                    }
                    if date.is_none() {
                        date = parsed_date;
                    }
                    if stack.len() < 512 {
                        stack.push(Frame::Skip(lower));
                        skip_depth = 1;
                    }
                    i += 1;
                    continue;
                }

                // Capture `#title-heading` as document title (still render as H1).
                if id_attr == "title-heading" && title.is_none() {
                    let t = collect_elem_text(&tokens, i, &lower);
                    if !t.is_empty() {
                        title = Some(t);
                    }
                }

                // Confluence callout macro div:
                // `<div class="confluence-information-macro confluence-information-macro-warning">`
                if lower == "div"
                    && let Some(kind) = detect_confluence_callout_class(class_attr)
                {
                    let macro_title = peek_child_with_class_text(&tokens, i, "div", "title");
                    push_callout_open(&mut out, kind.as_str(), macro_title.as_deref());
                    if stack.len() < 512 {
                        stack.push(Frame::CloseTags {
                            source: lower,
                            close: vec!["div"],
                        });
                    }
                    i += 1;
                    continue;
                }

                // Skip redundant `.title` paragraph inside callout macro (already moved to `title="..."`).
                if (lower == "p" || lower == "div")
                    && has_cls(class_attr, "title")
                    && stack.iter().any(|f| {
                        matches!(f, Frame::CloseTags { close, .. } if close.as_slice() == ["div"])
                    })
                {
                    if stack.len() < 512 {
                        stack.push(Frame::Skip(lower));
                        skip_depth = 1;
                    }
                    i += 1;
                    continue;
                }

                // Confluence expand container: `<div class="expand-container">`.
                if lower == "div" && has_cls(class_attr, "expand-container") {
                    let expand_title =
                        peek_child_with_class_text(&tokens, i, "div", "expand-control-text")
                            .unwrap_or_else(|| "Details".to_owned());
                    crate::util::push_parts(
                        &mut out,
                        &[
                            r#"<div class="expand" title=""#,
                            &escape_html_attr(&expand_title),
                            r#"">"#,
                        ],
                    );
                    if stack.len() < 512 {
                        stack.push(Frame::CloseTags {
                            source: lower,
                            close: vec!["div"],
                        });
                    }
                    i += 1;
                    continue;
                }

                // Confluence code block `<pre class="syntaxhighlighter-pre" data-syntaxhighlighter-params="brush: rust; ...">`.
                if lower == "pre"
                    && (has_cls(class_attr, "syntaxhighlighter-pre")
                        || find_attr(attrs, "data-syntaxhighlighter-params").is_some())
                {
                    let lang = find_attr(attrs, "data-syntaxhighlighter-params")
                        .and_then(parse_syntaxhighlighter_brush)
                        .or_else(|| {
                            class_attr
                                .split_whitespace()
                                .find_map(|c| c.strip_prefix("language-"))
                                .map(normalize_code_lang)
                        })
                        .filter(|l| !l.is_empty());
                    out.push_str("<pre>");
                    push_code_open(&mut out, lang.as_deref());
                    if stack.len() < 512 {
                        stack.push(Frame::CloseTags {
                            source: lower,
                            close: vec!["code", "pre"],
                        });
                    }
                    i += 1;
                    continue;
                }

                // Unwrap noisy Confluence layout/wrapper divs and spans.
                if (lower == "div"
                    && (has_cls(class_attr, "confluence-information-macro-body")
                        || has_cls(class_attr, "code")
                        || has_cls(class_attr, "codeContent")
                        || has_cls(class_attr, "table-wrap")
                        || has_cls(class_attr, "expand-content")
                        || id_attr == "main-content"
                        || id_attr == "main"
                        || id_attr == "content"
                        || id_attr == "page"))
                    || (lower == "span"
                        && (has_cls(class_attr, "confluence-embedded-file-wrapper")
                            || id_attr == "title-text"))
                {
                    if stack.len() < 512 {
                        stack.push(Frame::Unwrap(lower));
                    }
                    i += 1;
                    continue;
                }

                // Confluence inline task lists `<ul class="inline-task-list">`.
                if lower == "ul" && has_cls(class_attr, "inline-task-list") {
                    in_task_list = true;
                    out.push_str(r#"<ul class="task-list">"#);
                    if stack.len() < 512 {
                        stack.push(Frame::Normal(lower));
                    }
                    i += 1;
                    continue;
                }

                if lower == "li" && in_task_list {
                    out.push_str("<li>");
                    let checked = has_cls(class_attr, "checked")
                        || find_attr(attrs, "data-inline-task-checked")
                            .is_some_and(|v| v.eq_ignore_ascii_case("true"));
                    out.push_str(if checked { "☒ " } else { "☐ " });
                    if stack.len() < 512 {
                        stack.push(Frame::Normal(lower));
                    }
                    i += 1;
                    continue;
                }

                // Preserve Confluence `<time datetime="..."></time>` date lozenges when empty.
                if lower == "time"
                    && let Some(dt) = find_attr(attrs, "datetime")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    && is_empty_element_next(&tokens, i, "time")
                {
                    let cleaned = clean_confluence_html_attrs(attrs);
                    render_open(name, &cleaned, &mut out);
                    out.push_str(&escape_html_text(dt));
                    if stack.len() < 512 {
                        stack.push(Frame::Normal(lower));
                    }
                    i += 1;
                    continue;
                }

                // Pass through with cleaned Confluence table/style noise removed.
                let cleaned = clean_confluence_html_attrs(attrs);
                render_open(name, &cleaned, &mut out);
                if !is_xhtml_void(&lower) && !lower.starts_with(['!', '?']) && stack.len() < 512 {
                    stack.push(Frame::Normal(lower));
                }
            }
            BorrowedTokenKind::Close(name) => {
                let lower = name.to_ascii_lowercase();
                if lower == "ul" {
                    in_task_list = false;
                }
                if let Some(pos) = stack.iter().rposition(|f| match f {
                    Frame::Normal(t)
                    | Frame::CloseTags { source: t, .. }
                    | Frame::Unwrap(t)
                    | Frame::Skip(t) => t == &lower,
                }) {
                    while stack.len() > pos {
                        if let Some(frame) = stack.pop() {
                            match frame {
                                Frame::Skip(_) => {
                                    skip_depth = skip_depth.saturating_sub(1);
                                }
                                Frame::Unwrap(_) => {}
                                Frame::CloseTags { close, .. } if skip_depth == 0 => {
                                    for tag in close {
                                        render_close(tag, &mut out);
                                    }
                                }
                                Frame::Normal(tag) if skip_depth == 0 => {
                                    render_close(&tag, &mut out);
                                }
                                _ => {}
                            }
                        }
                    }
                } else if skip_depth == 0 && !is_xhtml_void(&lower) {
                    render_close(name, &mut out);
                }
            }
        }
        i += 1;
    }

    RewrittenConfluenceHtml {
        html: out,
        title,
        author,
        date,
    }
}

fn find_attr<'a>(
    attrs: &'a [(std::borrow::Cow<'a, str>, std::borrow::Cow<'a, str>)],
    key: &str,
) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_ref())
}

fn has_cls(class_attr: &str, target: &str) -> bool {
    class_attr
        .split_whitespace()
        .any(|c| c.eq_ignore_ascii_case(target))
}

fn detect_confluence_callout_class(class_attr: &str) -> Option<CalloutKind> {
    if has_cls(class_attr, "confluence-information-macro") {
        for cls in class_attr.split_whitespace() {
            if let Some(suffix) = cls.strip_prefix("confluence-information-macro-") {
                return Some(confluence_macro_to_callout_kind(
                    &suffix.to_ascii_lowercase(),
                ));
            }
        }
        return Some(CalloutKind::Info);
    }
    if has_cls(class_attr, "aui-message") {
        for cls in class_attr.split_whitespace() {
            if let Some(suffix) = cls.strip_prefix("aui-message-") {
                return Some(confluence_macro_to_callout_kind(
                    &suffix.to_ascii_lowercase(),
                ));
            }
        }
        return Some(CalloutKind::Info);
    }
    None
}

fn parse_syntaxhighlighter_brush(params: &str) -> Option<String> {
    for part in params.split(';') {
        if let Some((k, v)) = part.split_once(':')
            && k.trim().eq_ignore_ascii_case("brush")
        {
            let lang = normalize_code_lang(v);
            if !lang.is_empty() {
                return Some(lang);
            }
        }
    }
    None
}

fn clean_confluence_html_attrs(
    attrs: &[(std::borrow::Cow<'_, str>, std::borrow::Cow<'_, str>)],
) -> Vec<(Text, Text)> {
    const NOISE_CLASSES: &str = "confluenceTable confluenceTh confluenceTd confluenceTr confluence-embedded-image relative-table wrapped";
    let mut out = Vec::with_capacity(attrs.len());
    for (k, v) in attrs {
        let lower = k.to_ascii_lowercase();
        if lower == "style"
            || lower.starts_with("data-confluence")
            || lower.starts_with("data-linked-resource")
        {
            continue;
        }
        if lower == "class" {
            let kept: Vec<&str> = v
                .split_whitespace()
                .filter(|cls| {
                    !NOISE_CLASSES
                        .split(' ')
                        .any(|n| n.eq_ignore_ascii_case(cls))
                })
                .collect();
            if !kept.is_empty() {
                out.push((
                    weavon_core::shared::text_from("class"),
                    weavon_core::shared::text_owned(kept.join(" ")),
                ));
            }
            continue;
        }
        out.push((
            weavon_core::shared::text_from(k.as_ref()),
            weavon_core::shared::text_from(v.as_ref()),
        ));
    }
    out
}

fn collect_elem_text(tokens: &BorrowedTokens<'_>, start: usize, tag_lower: &str) -> String {
    let mut out = String::new();
    let mut depth = 1usize;
    let mut i = start + 1;
    while depth > 0
        && let Some(tok) = tokens.tokens.get(i)
    {
        match &tok.kind {
            BorrowedTokenKind::Open(n, _) if n.eq_ignore_ascii_case(tag_lower) => depth += 1,
            BorrowedTokenKind::Close(n) if n.eq_ignore_ascii_case(tag_lower) => depth -= 1,
            BorrowedTokenKind::Text(t) => out.push_str(t),
            _ => {}
        }
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn peek_child_with_class_text(
    tokens: &BorrowedTokens<'_>,
    start: usize,
    parent_tag: &str,
    target_class: &str,
) -> Option<String> {
    let mut depth = 1usize;
    let mut i = start + 1;
    while depth > 0
        && let Some(tok) = tokens.tokens.get(i)
    {
        match &tok.kind {
            BorrowedTokenKind::Open(n, range) => {
                let attrs = tokens.attrs.get(range.as_range()).unwrap_or(&[]);
                let cls = find_attr(attrs, "class").unwrap_or("");
                if has_cls(cls, target_class) {
                    let lower = n.to_ascii_lowercase();
                    let txt = collect_elem_text(tokens, i, &lower);
                    if !txt.is_empty() {
                        return Some(txt);
                    }
                }
                if n.eq_ignore_ascii_case(parent_tag) {
                    depth += 1;
                }
            }
            BorrowedTokenKind::Close(n) if n.eq_ignore_ascii_case(parent_tag) => {
                depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Extracts `(author, date)` from Confluence export `.page-metadata` text,
/// such as `"Created by Alice Smith, last modified by Bob on Jan 15, 2026"`.
fn parse_confluence_page_metadata(text: &str) -> (Option<String>, Option<String>) {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = normalized.to_ascii_lowercase();

    let author = lower.find("created by ").and_then(|pos| {
        let rest = normalized.get(pos + "created by ".len()..)?;
        let rest_lower = rest.to_ascii_lowercase();
        let end = [rest_lower.find(" on "), rest.find(',')]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(rest.len());
        let name = rest.get(..end)?.trim();
        (!name.is_empty()).then(|| name.to_owned())
    });

    let date = lower
        .rfind(" on ")
        .and_then(|pos| normalized.get(pos + " on ".len()..))
        .map(|s| s.trim().trim_end_matches('.'))
        .filter(|d| !d.is_empty())
        .map(str::to_owned);

    (author, date)
}

fn is_empty_element_next(tokens: &BorrowedTokens<'_>, start: usize, tag_lower: &str) -> bool {
    let mut i = start + 1;
    while let Some(tok) = tokens.tokens.get(i) {
        match &tok.kind {
            BorrowedTokenKind::Text(t) if t.trim().is_empty() => i += 1,
            BorrowedTokenKind::Close(n) if n.eq_ignore_ascii_case(tag_lower) => return true,
            _ => return false,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_core::CompatMode;

    fn collect_links(doc: &Pandoc) -> Vec<String> {
        let mut urls = Vec::new();
        let mut clone = doc.clone();
        walk_inlines_mut(&mut clone, |inline| {
            if let Inline::Link(b) = inline {
                urls.push(b.2.url.to_string());
            }
        });
        urls
    }

    #[test]
    fn confluence_storage_xml_preserves_empty_time_lozenges_and_user_mentions() {
        let xml = concat!(
            r#"<p>Ship date: <time datetime="2026-03-15"/> and <time datetime="2026-04-01">April 1</time>.</p>"#,
            r#"<p>Owners: <ac:link><ri:user ri:username="alice"/></ac:link>, "#,
            r#"<ac:link><ri:user ri:account-id="557058:abc"/></ac:link>, "#,
            r#"<ac:link><ri:user ri:userkey="ff808181"/></ac:link>, "#,
            r#"<ac:link><ri:user ri:account-id="999"/><ac:plain-text-link-body><![CDATA[Carol Jones]]></ac:plain-text-link-body></ac:link>, "#,
            r#"<ac:link><ri:user ri:username="bob"/><ac:link-body><strong>Bob</strong></ac:link-body></ac:link>.</p>"#,
        );
        let mut ctx = Context::pure().with_compat(CompatMode::Native);
        let doc = read_confluence(xml.as_bytes(), &ReaderOptions::default(), &mut ctx)
            .ok()
            .unwrap_or_default();

        let text = weavon_core::shared::stringify_blocks(&doc.blocks);
        assert!(text.contains("2026-03-15"), "missing date lozenge: {text}");
        assert!(
            text.contains("April 1"),
            "missing explicit time text: {text}"
        );
        assert!(
            !text.contains("2026-04-01"),
            "non-empty <time> should not duplicate datetime: {text}"
        );
        assert!(text.contains("@alice"), "missing @alice mention: {text}");
        assert!(
            text.contains("@557058:abc"),
            "missing @account-id mention: {text}"
        );
        assert!(
            text.contains("@ff808181"),
            "missing @userkey mention: {text}"
        );
        assert!(
            text.contains("Carol Jones"),
            "missing plain-text-link-body mention: {text}"
        );
        assert!(
            text.contains("Bob"),
            "missing rich link-body mention: {text}"
        );

        // No broken empty `[](#)` links produced for user mentions.
        let links = collect_links(&doc);
        assert!(links.is_empty(), "unexpected links for mentions: {links:?}");
    }

    #[test]
    fn confluence_html_preserves_empty_time_lozenge() {
        let html = r#"<html><body><div id="main-content"><p>Target: <time datetime="2026-03-15"></time></p></div></body></html>"#;
        let mut ctx = Context::pure().with_compat(CompatMode::Native);
        let doc = read_confluence(html.as_bytes(), &ReaderOptions::default(), &mut ctx)
            .ok()
            .unwrap_or_default();
        let text = weavon_core::shared::stringify_blocks(&doc.blocks);
        assert!(text.contains("2026-03-15"), "{text}");
    }
}
