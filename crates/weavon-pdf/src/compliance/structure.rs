use std::collections::HashMap;

use super::private_use::{FontId, PrivateUseFonts, TextState};
use super::tables::{MAX_STEPS, children};
use super::*;
use crate::reader::parser::Stream;

/// The structure types of PDF 1.7 (ISO 32000-1, 14.8.4).
const STANDARD_TYPES: &str = "Document Part Art Sect Div BlockQuote Caption TOC TOCI Index \
    NonStruct Private P H H1 H2 H3 H4 H5 H6 L LI Lbl LBody Table TR TH TD THead TBody TFoot \
    Span Quote Note Reference BibEntry Code Link Annot Ruby RB RT RP Warichu WT WP Figure \
    Formula Form";

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Rulebook {
    PdfA2a,
    #[default]
    PdfUa1,
}

impl Rulebook {
    /// An empty text is an unknown language, and PDF/UA-1 does not permit it.
    fn permits_language(self, lang: &str) -> bool {
        is_language(lang) || (self == Self::PdfA2a && lang.is_empty())
    }

    pub(super) fn has_wrong_language(self, doc: &mut Document<'_>, dict: &Dict) -> bool {
        // veraPDF 1.30.4 ignores a value that is no string.
        matches!(doc.lookup(dict, "Lang"), Ok(Object::Str(lang))
            if !self.permits_language(&text_string(&lang)))
    }
}

fn standard_type(tag: &str) -> Option<&'static str> {
    let mut types = STANDARD_TYPES.split(' ');
    types.find(|standard| *standard == tag)
}

/// The standard type of each structure type of the document (ISO 32000-1, 14.7.3).
pub(super) struct RoleMap {
    targets: HashMap<String, Rc<str>>,
    roles: HashMap<String, Option<&'static str>>,
    mapped_standard_types: Vec<String>,
    other_targets_of_standard_types: HashMap<&'static str, Rc<str>>,
}

impl RoleMap {
    pub(super) fn read(doc: &mut Document<'_>, root: &Dict) -> Self {
        let entries = doc.lookup_dict(root, "RoleMap").unwrap_or_default();
        let mut targets = HashMap::new();
        let mut mapped_standard_types = Vec::new();
        let mut other_targets_of_standard_types = HashMap::new();
        for (tag, target) in entries.iter() {
            let target = doc.resolve(target);
            if matches!(target, Ok(Object::Null)) {
                continue;
            }
            if let Some(tag) = standard_type(tag) {
                mapped_standard_types.push(tag.to_owned());
                if let Ok(Object::Name(target)) = target
                    && standard_type(&target).is_none()
                {
                    other_targets_of_standard_types.insert(tag, target);
                }
            } else if let Ok(Object::Name(target)) = target {
                targets.insert(tag.clone(), target);
            }
        }
        Self {
            targets,
            roles: HashMap::new(),
            mapped_standard_types,
            other_targets_of_standard_types,
        }
    }

    /// veraPDF 1.30.4 permits a role for a standard type when the role ends at a
    /// different standard type. It reads the role of `/P` only for an element of the
    /// type `/P`. This check is stricter: it also reads the role for a type that
    /// leads to `/P`.
    fn leads_to_standard_type(&mut self, tag: &str) -> bool {
        let Some(role) = self.role(tag) else {
            return false;
        };
        let Some(target) = self.other_targets_of_standard_types.get(role).cloned() else {
            return true;
        };
        self.role(&target).is_some_and(|other| other != role)
    }

    pub(super) fn role(&mut self, tag: &str) -> Option<&'static str> {
        let mut path = Vec::new();
        let mut current = tag;
        let role = loop {
            if let Some(standard) = standard_type(current) {
                break Some(standard);
            }
            if let Some(known) = self.roles.get(current) {
                break *known;
            }
            self.roles.insert(current.to_owned(), None);
            path.push(current);
            match self.targets.get(current) {
                Some(next) => current = next,
                None => break None,
            }
        };
        for tag in path {
            self.roles.insert(tag.to_owned(), role);
        }
        role
    }
}

fn each_element(
    doc: &mut Document<'_>,
    root: &Dict,
    mut visit: impl FnMut(&mut Document<'_>, &Dict, Option<&str>),
) -> bool {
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
                    visit(doc, &dict, Some(&tag));
                } else if !matches!(doc.lookup(&dict, "Type"), Ok(Object::Name(kind))
                    if matches!(&*kind, "MCR" | "OBJR"))
                {
                    visit(doc, &dict, None);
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
    let role_map = RoleMap::read(doc, root);
    if !role_map.mapped_standard_types.is_empty() {
        let message = weavon_ast::join_text!(
            "The /RoleMap maps these standard structure types: /",
            shown(&role_map.mapped_standard_types, ", /"),
            "."
        );
        return (false, message);
    }
    match element_defect(doc, root, role_map, Rulebook::PdfUa1) {
        Some(defect) => (false, defect),
        None => (
            true,
            "Catalog contains /StructTreeRoot with /ParentTree.".to_owned(),
        ),
    }
}

/// Checks the structure tree of a file of level A (ISO 19005-2, 6.7.3 and
/// 6.7.4). The tree can be empty.
pub(super) fn check_archive_structure(doc: &mut Document<'_>, catalog: &Dict) -> (bool, String) {
    let Ok(Object::Dict(root)) = doc.lookup(catalog, "StructTreeRoot") else {
        return (
            false,
            "Catalog is missing /StructTreeRoot dictionary.".to_owned(),
        );
    };
    let role_map = RoleMap::read(doc, &root);
    match element_defect(doc, &root, role_map, Rulebook::PdfA2a) {
        Some(defect) => (false, defect),
        None => (
            true,
            "Each structure type and each /Lang of the structure tree satisfies the rules."
                .to_owned(),
        ),
    }
}

fn element_defect(
    doc: &mut Document<'_>,
    root: &Dict,
    mut role_map: RoleMap,
    rulebook: Rulebook,
) -> Option<String> {
    let mut wrong: Vec<String> = Vec::new();
    let mut has_untyped = false;
    let mut languages_are_correct = true;
    let is_complete = each_element(doc, root, |doc, element, tag| {
        languages_are_correct &= !rulebook.has_wrong_language(doc, element);
        match tag {
            Some(tag)
                if !role_map.leads_to_standard_type(tag) && !wrong.iter().any(|old| old == tag) =>
            {
                list(&mut wrong, tag.to_owned());
            }
            Some(_) => {}
            None => has_untyped = true,
        }
    });
    if !is_complete {
        return Some("The structure tree has too many nodes.".to_owned());
    }
    if !wrong.is_empty() {
        let types = shown(&wrong, ", /");
        let message = weavon_ast::join_text!(
            "The /RoleMap does not map these structure types to one standard type: /",
            types,
            "."
        );
        return Some(message);
    }
    if has_untyped {
        let message = "The structure tree has an element with no structure type.";
        return Some(message.to_owned());
    }
    (!languages_are_correct)
        .then(|| "The structure tree has a /Lang that is not a language tag.".to_owned())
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

/// Calls `visit` with the standard type and the dictionary of each element of
/// the structure tree, in document order. An element with no standard type has
/// no call. The error is the message of a check that cannot see the whole
/// tree, where `audit` names the check.
pub(super) fn walk_struct_tree(
    doc: &mut Document<'_>,
    catalog: &Dict,
    audit: &str,
    mut visit: impl FnMut(&mut Document<'_>, &Dict, &mut RoleMap, &str, &Dict),
) -> std::result::Result<(), String> {
    let root = doc.lookup(catalog, "StructTreeRoot").ok();
    let Some(root) = root.as_ref().and_then(Object::as_dict) else {
        return Err(weavon_ast::join_text!(
            "Missing /StructTreeRoot; cannot verify ",
            audit,
            "."
        ));
    };
    let mut role_map = RoleMap::read(doc, root);
    let is_complete = each_element(doc, root, |doc, element, tag| {
        if let Some(role) = tag.and_then(|tag| role_map.role(tag)) {
            visit(doc, root, &mut role_map, role, element);
        }
    });
    if is_complete {
        Ok(())
    } else {
        Err(incomplete(doc, audit))
    }
}

pub(super) fn incomplete(doc: &mut Document<'_>, audit: &str) -> String {
    doc.limited = true;
    weavon_ast::join_text!(
        "Structure tree exceeded ",
        MAX_STRUCT_NODES,
        "-node limit; ",
        audit,
        " audit is incomplete."
    )
}

pub(super) fn check_heading_hierarchy(doc: &mut Document<'_>, catalog: &Dict) -> (bool, String) {
    let mut prev_level: Option<u8> = None;
    let mut heading_count = 0usize;
    let mut skips: Vec<String> = Vec::new();
    let walk = walk_struct_tree(doc, catalog, "heading hierarchy", |_, _, _, tag, _| {
        let Some(level) = numbered_heading_level(tag) else {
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
    if let Err(message) = walk {
        return (false, message);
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

/// Checks that a table of contents has only entries, lists of entries and a
/// caption (ISO 14289-1, 7.2).
pub(super) fn check_contents_lists(doc: &mut Document<'_>, catalog: &Dict) -> (bool, String) {
    const AUDIT: &str = "table of contents";
    let mut budget = MAX_STEPS;
    let mut issues: Vec<String> = Vec::new();
    let walk = walk_struct_tree(doc, catalog, AUDIT, |doc, _, role_map, tag, contents| {
        if tag != "TOC" {
            return;
        }
        for (tag, _) in children(doc, role_map, contents, &mut budget) {
            if !weavon_ast::is_name!(tag, "TOC" | "TOCI" | "Caption") {
                list(&mut issues, tag.to_owned());
            }
        }
    });
    if let Err(message) = walk {
        return (false, message);
    }
    if budget == 0 {
        return (false, incomplete(doc, AUDIT));
    }
    if issues.is_empty() {
        let message = "Each /TOC element has only /TOC, /TOCI and /Caption elements.";
        return (true, message.to_owned());
    }
    let message = weavon_ast::join_text!(
        "A /TOC element has other elements (ISO 14289-1, 7.2): ",
        shown(&issues, ", "),
        "."
    );
    (false, message)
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

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Rules {
    TagsAndLanguages,
    /// The stream needs no tag of its own.
    Languages,
}

#[derive(Clone, Copy)]
struct Scope {
    rules: Rules,
    font: Option<FontId>,
    level: usize,
    is_repeat: bool,
}

impl Scope {
    fn languages(level: usize) -> Self {
        Self {
            rules: Rules::Languages,
            font: None,
            level,
            is_repeat: false,
        }
    }
}

const MAX_REPEATED_FORM_BYTES: usize = 1 << 20;
const BYTES_FOR_EACH_REPEAT: usize = 256;

#[derive(Default)]
struct MarkedContent {
    rulebook: Rulebook,
    fonts: PrivateUseFonts,
    issues: Vec<String>,
    visited: HashSet<(u32, Rules, Option<FontId>)>,
    form_uses_inherited_font: HashMap<(u32, Rules), bool>,
    repeated_form_bytes: usize,
    /// A stream uses them when it and its font have none (ISO 32000-1, 7.8.3 and 9.6.5).
    page_resources: Rc<Dict>,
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
        Scope {
            rules, font, level, ..
        }: Scope,
    ) -> bool {
        if level > MAX_XOBJECT_DEPTH {
            doc.limited = true;
            self.issues.push(weavon_ast::join_text!(
                place,
                ": form XObject nesting exceeded limit"
            ));
            return false;
        }
        let mut depth: isize = 0;
        let mut untagged_op: Option<String> = None;
        let mut has_language_issue = false;
        let mut in_inline_dict = false;
        let mut name = String::new();
        let mut properties: Option<Rc<Dict>> = None;
        let mut selected = HashMap::new();
        let mut text = TextState::new(font);
        let mut parser = Parser::new(content, 0, doc.max_depth());
        parser.lexer.max_tokens = MAX_CONTENT_TOKENS;
        loop {
            let token = match parser.lexer.next() {
                Ok(Some(Token::DictOpen)) if !in_inline_dict => {
                    match parser.object_from(Token::DictOpen, 0) {
                        Ok(dict) => {
                            properties = dict.shared_dict().cloned();
                            continue;
                        }
                        Err(error) => Err(error),
                    }
                }
                token => token,
            };
            match token {
                Ok(Some(Token::Keyword(word))) => {
                    if in_inline_dict {
                        if word == b"ID" {
                            in_inline_dict = false;
                            skip_inline_image_data(&mut parser.lexer);
                        }
                        continue;
                    }
                    let is_untagged = depth == 0 && rules == Rules::TagsAndLanguages;
                    let inner = match is_untagged {
                        true => Rules::TagsAndLanguages,
                        false => Rules::Languages,
                    };
                    text.operator(word);
                    match word {
                        b"BMC" => {
                            depth += 1;
                            text.begin(false);
                        }
                        b"BDC" => {
                            depth += 1;
                            let named = || named_properties(doc, resources, &name);
                            let inline = properties.take().map(|list| direct_entries(&list));
                            let properties = inline.or_else(named).unwrap_or_default();
                            has_language_issue |=
                                self.rulebook.has_wrong_language(doc, &properties);
                            let actual_text = doc.lookup(&properties, "ActualText");
                            text.begin(matches!(actual_text, Ok(Object::Str(_))));
                        }
                        b"EMC" if rules == Rules::Languages => text.end(),
                        b"EMC" => {
                            depth -= 1;
                            if depth < 0 {
                                break;
                            }
                        }
                        b"BI" => {
                            if is_untagged && untagged_op.is_none() {
                                untagged_op = Some("BI".to_owned());
                            }
                            in_inline_dict = true;
                        }
                        b"Do" => match form_of(doc, resources, &name) {
                            Some((id, stream)) => {
                                let scope = Scope {
                                    rules: inner,
                                    font: text.font(),
                                    ..Scope::languages(level + 1)
                                };
                                let inherits =
                                    self.scan_form(doc, id, &stream, place, &name, scope);
                                text.uses_inherited_font |= inherits && text.selected.is_none();
                            }
                            None if is_untagged => {
                                untagged_op = untagged_op.or_else(|| Some("Do".to_owned()));
                            }
                            None => {}
                        },
                        b"scn" | b"SCN" => {
                            if let Some((id, stream)) =
                                named_stream(doc, resources, "Pattern", &name)
                                && self.visited.insert((id, Rules::Languages, None))
                            {
                                let place = weavon_ast::join_text!(place, " pattern /", name);
                                let scope = Scope::languages(level + 1);
                                self.scan_stream(doc, &stream, None, &place, scope);
                            }
                        }
                        b"Tf" | b"gs" => {
                            let selection =
                                selected.entry((word, name.clone())).or_insert_with(|| {
                                    let font = selected_font(doc, resources, word, &name)?;
                                    self.scan_glyphs(doc, &font, place, level + 1);
                                    let is_checked = self.rulebook == Rulebook::PdfA2a;
                                    Some(
                                        is_checked.then(|| self.fonts.select(doc, &font)).flatten(),
                                    )
                                });
                            text.selected = selection.or(text.selected);
                        }
                        b"Tj" | b"TJ" | b"'" | b"\"" | b"S" | b"s" | b"f" | b"F" | b"f*" | b"B"
                        | b"B*" | b"b" | b"b*" | b"sh"
                            if is_untagged && untagged_op.is_none() =>
                        {
                            untagged_op = Some(String::from_utf8_lossy(word).into_owned());
                        }
                        _ => {}
                    }
                    name.clear();
                    properties = None;
                }
                Ok(Some(Token::Name(operand))) => {
                    name = operand;
                    properties = None;
                }
                Ok(Some(Token::Str(bytes))) if !in_inline_dict => {
                    text.string(&self.fonts, &bytes);
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => {
                    doc.limited |= parser.lexer.at_token_limit();
                    self.issues.push(weavon_ast::join_text!(
                        place,
                        ": content stream tokenization exceeded limit"
                    ));
                    break;
                }
            }
        }
        if has_language_issue {
            self.issues.push(weavon_ast::join_text!(
                place,
                ": marked content with a /Lang that is not a language tag"
            ));
        }
        if text.has_unreplaced_private_use {
            self.issues.push(weavon_ast::join_text!(
                place,
                ": text with a private use character and no /ActualText"
            ));
        }
        if depth < 0 {
            self.issues.push(weavon_ast::join_text!(
                place,
                ": unmatched EMC (closed without matching BDC/BMC)"
            ));
        } else if depth != 0 && rules == Rules::TagsAndLanguages {
            self.issues
                .push(format!("{place}: {depth} unclosed BDC/BMC sequence(s)"));
        }
        if let Some(op) = untagged_op {
            self.issues.push(format!(
                "{place}: untagged content operator '{op}' outside BDC/BMC or /Artifact sequence"
            ));
        }
        text.uses_inherited_font
    }

    fn scan_form(
        &mut self,
        doc: &mut Document<'_>,
        id: u32,
        stream: &Stream,
        place: &str,
        name: &str,
        mut scope: Scope,
    ) -> bool {
        let form = (id, scope.rules);
        let is_new = self.visited.insert((id, scope.rules, scope.font));
        scope.is_repeat = match self.form_uses_inherited_font.get(&form) {
            None => false,
            Some(false) => return false,
            Some(true) if !is_new || self.repeated_form_bytes > MAX_REPEATED_FORM_BYTES => {
                return true;
            }
            Some(true) => true,
        };
        self.form_uses_inherited_font.insert(form, true);
        let place = weavon_ast::join_text!(place, " form /", name);
        let uses_inherited_font = self.scan_stream(doc, stream, None, &place, scope);
        self.form_uses_inherited_font
            .insert(form, uses_inherited_font);
        uses_inherited_font
    }

    fn scan_stream(
        &mut self,
        doc: &mut Document<'_>,
        stream: &Stream,
        font_resources: Option<&Rc<Dict>>,
        place: &str,
        scope: Scope,
    ) -> bool {
        match doc.decode_stream(stream) {
            Ok(Ok(content)) => {
                if scope.is_repeat {
                    self.repeated_form_bytes += content.len() + BYTES_FOR_EACH_REPEAT;
                    if self.repeated_form_bytes > MAX_REPEATED_FORM_BYTES {
                        doc.limited = true;
                        return true;
                    }
                }
                let own = own_resources(doc, &stream.dict);
                let page = Rc::clone(&self.page_resources);
                let resources = own.as_ref().or(font_resources).unwrap_or(&page);
                return self.scan(doc, &content, resources, place, scope);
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
        false
    }

    fn scan_each(
        &mut self,
        doc: &mut Document<'_>,
        entry: &Object,
        font_resources: Option<&Rc<Dict>>,
        place: &str,
        level: usize,
    ) {
        let entries = match doc.resolve(entry) {
            Ok(Object::Dict(entries)) => entries.values().cloned().collect(),
            _ => vec![entry.clone()],
        };
        for entry in entries {
            if let Some(id) = entry.ref_id()
                && doc.visit(1)
                && self.visited.insert((id, Rules::Languages, None))
                && let Ok(Object::Stream(stream)) = doc.resolve(&entry)
            {
                let scope = Scope::languages(level);
                self.scan_stream(doc, &stream, font_resources, place, scope);
            }
        }
    }

    fn scan_glyphs(&mut self, doc: &mut Document<'_>, font: &Object, place: &str, level: usize) {
        let id = font.ref_id();
        if id.is_some_and(|id| !self.visited.insert((id, Rules::Languages, None))) {
            return;
        }
        let font = doc.resolve(font).unwrap_or(Object::Null);
        if let Some(font) = font.as_dict()
            && let Some(glyphs) = font.get("CharProcs")
        {
            let own = own_resources(doc, font);
            let place = weavon_ast::join_text!(place, " glyph");
            self.scan_each(doc, glyphs, own.as_ref(), &place, level);
        }
    }

    fn scan_appearances(&mut self, doc: &mut Document<'_>, page: &Page, place: &str) {
        let annotations = doc.lookup(&page.dict, "Annots").unwrap_or(Object::Null);
        for annotation in annotations.as_array().unwrap_or_default() {
            let annotation = match doc.resolve(annotation) {
                Ok(Object::Null) => continue,
                Ok(Object::Dict(annotation)) => annotation,
                _ => {
                    self.issues.push(weavon_ast::join_text!(
                        place,
                        ": an annotation that is not a dictionary"
                    ));
                    return;
                }
            };
            let Ok(appearance) = doc.lookup_dict(&annotation, "AP") else {
                continue;
            };
            for key in ["N", "R", "D"] {
                if let Some(entry) = appearance.get(key) {
                    let place = weavon_ast::join_text!(place, " appearance /", key);
                    self.scan_each(doc, entry, None, &place, 1);
                }
            }
        }
    }
}

fn own_resources(doc: &mut Document<'_>, dict: &Dict) -> Option<Rc<Dict>> {
    let resources = doc.lookup(dict, "Resources").ok()?;
    resources.shared_dict().cloned()
}

fn selected_font(
    doc: &mut Document<'_>,
    resources: &Dict,
    operator: &[u8],
    name: &str,
) -> Option<Object> {
    if operator == b"Tf" {
        return doc.lookup_dict(resources, "Font").ok()?.get(name).cloned();
    }
    let states = doc.lookup_dict(resources, "ExtGState").ok()?;
    let state = doc.lookup_dict(&states, name).ok()?;
    let font = doc.lookup(&state, "Font").ok()?;
    font.as_array()?.first().cloned()
}

/// A property list with an indirect reference must be a named resource (ISO 32000-1, 14.6.2).
fn direct_entries(inline: &Dict) -> Rc<Dict> {
    let entries = inline.clone().into_iter();
    let mut direct = Dict::new();
    direct.extend(entries.filter(|(_, value)| value.ref_id().is_none()));
    Rc::new(direct)
}

fn named_properties(doc: &mut Document<'_>, resources: &Dict, name: &str) -> Option<Rc<Dict>> {
    let lists = doc.lookup_dict(resources, "Properties").ok()?;
    doc.lookup_dict(&lists, name).ok()
}

fn named_stream(
    doc: &mut Document<'_>,
    resources: &Dict,
    category: &str,
    name: &str,
) -> Option<(u32, Rc<Stream>)> {
    let entries = doc.lookup_dict(resources, category).ok()?;
    let entry = entries.get(name)?;
    let id = entry.ref_id()?;
    match doc.resolve(entry) {
        Ok(Object::Stream(stream)) => Some((id, stream)),
        _ => None,
    }
}

fn form_of(doc: &mut Document<'_>, resources: &Dict, name: &str) -> Option<(u32, Rc<Stream>)> {
    let (id, stream) = named_stream(doc, resources, "XObject", name)?;
    let subtype = doc.lookup(&stream.dict, "Subtype").ok()?;
    (subtype.as_name() == Some("Form")).then_some((id, stream))
}

impl MarkedContent {
    fn scan_pages(
        rulebook: Rulebook,
        rules: Rules,
        doc: &mut Document<'_>,
        pages: &[Page],
    ) -> Vec<String> {
        let mut marked = Self {
            rulebook,
            ..Self::default()
        };
        for (page_idx, page) in pages.iter().enumerate() {
            let place = weavon_ast::join_text!("page ", page_idx + 1);
            marked.page_resources = Rc::clone(&page.resources);
            let scope = Scope {
                rules,
                ..Scope::languages(0)
            };
            match page_content_bytes(doc, page) {
                Ok(content) => {
                    marked.scan(doc, &content, &page.resources, &place, scope);
                }
                Err(reason) => marked
                    .issues
                    .push(weavon_ast::join_text!(place, ": ", reason)),
            }
            marked.scan_appearances(doc, page, &place);
        }
        marked.issues
    }
}

pub(super) fn check_balanced_marked_content(
    doc: &mut Document<'_>,
    pages: &[Page],
) -> (bool, String) {
    let rules = Rules::TagsAndLanguages;
    let issues = MarkedContent::scan_pages(Rulebook::PdfUa1, rules, doc, pages);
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

/// Checks the languages of the marked content (ISO 19005-2, 6.7.4) and the
/// private use characters of the text (6.2.11.7.3).
pub(super) fn check_archive_content(doc: &mut Document<'_>, pages: &[Page]) -> (bool, String) {
    let issues = MarkedContent::scan_pages(Rulebook::PdfA2a, Rules::Languages, doc, pages);
    if issues.is_empty() {
        let message =
            "Each language and each private use character of the content satisfies the rules.";
        return (true, message.to_owned());
    }
    let issues = shown(&issues, "; ");
    (
        false,
        weavon_ast::join_text!("PDF/A-2 level A does not permit the content: ", issues, "."),
    )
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
