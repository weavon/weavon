use std::collections::HashMap;

use weavon_archive::xml::{XmlBudget, XmlElement, XmlLimits, XmlNode, XmlOptions};
use weavon_archive::zip::{Archive, ArchiveLimits};

use crate::shield::markup::{self, TextKind, Words, check_url};
use crate::shield::rules::{self, Rule};
use crate::shield::unicode::has_text;
use crate::shield::{ShieldSeverity, Sink, Site, decode_lossy, is_binary};

use super::{docx, epub, odf, pptx, xlsx};

/// A ZIP package. The part names of an OPC package are not case sensitive
/// (ECMA-376 Part 2, clause 6.2.2.3, rule `[M1.12]`), so each lookup
/// ignores ASCII case. ODF and EPUB packages use the same lookup, so the
/// scan also reads a part whose name differs only in case.
pub(super) struct Package<'a> {
    archive: Archive<'a>,
    names: &'a [String],
    by_key: HashMap<String, usize>,
    state: Vec<PartState>,
}

#[derive(Clone, Default)]
struct PartState {
    read: bool,
    queued: bool,
}

impl<'a> Package<'a> {
    fn index(&self, name: &str) -> Option<usize> {
        self.by_key.get(&name.to_ascii_lowercase()).copied()
    }

    pub(super) fn entry(&self, name: &str) -> Option<&'a str> {
        self.names.get(self.index(name)?).map(String::as_str)
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.entry(name).is_some()
    }

    pub(super) fn names(&self, prefix: &str, suffix: &str) -> Vec<String> {
        let prefix = prefix.to_ascii_lowercase();
        let suffix = suffix.to_ascii_lowercase();
        let mut names = Vec::new();
        for name in self.names {
            let key = name.to_ascii_lowercase();
            if key.starts_with(&prefix) && key.ends_with(&suffix) {
                names.push(name.clone());
            }
        }
        names
    }

    pub(super) fn read(&mut self, sink: &mut Sink<'_>, name: &str) -> Option<Vec<u8>> {
        let index = self.index(name)?;
        let name = self.names.get(index)?;
        self.state.get_mut(index)?.read = true;
        match self.archive.read(name) {
            Ok(bytes) => bytes,
            Err(error) => {
                sink.incomplete(
                    &Site::part(name),
                    weavon_ast::join_text!(
                        "The scan could not read the part, because ",
                        error,
                        "."
                    ),
                );
                None
            }
        }
    }

    pub(super) fn text(&mut self, sink: &mut Sink<'_>, name: &str) -> Option<String> {
        self.read(sink, name).map(|bytes| decode_lossy(&bytes))
    }

    pub(super) fn xml(&mut self, sink: &mut Sink<'_>, name: &str) -> Option<XmlElement> {
        let text = self.text(sink, name)?;
        scan_xml_comments(sink, name, &text);
        let budget = XmlBudget::new(XmlLimits::from_limits(&sink.options.limits));
        match budget.parse(text.trim_start_matches('\u{FEFF}'), XmlOptions::default()) {
            Ok(doc) => Some(doc.root),
            Err(error) => {
                sink.incomplete(
                    &Site::part(name),
                    weavon_ast::join_text!(
                        "The scan could not parse the XML of the part, because ",
                        error,
                        "."
                    ),
                );
                None
            }
        }
    }

    pub(super) fn relationships(&mut self, sink: &mut Sink<'_>, part: &str) -> Vec<Relationship> {
        let (folder, file) = part.rsplit_once('/').unwrap_or(("", part));
        let rels = if folder.is_empty() {
            weavon_ast::join_text!("_rels/", file, ".rels")
        } else {
            weavon_ast::join_text!(folder, "/_rels/", file, ".rels")
        };
        self.relationship_part(sink, &rels, folder)
    }

    fn relationship_part(
        &mut self,
        sink: &mut Sink<'_>,
        name: &str,
        folder: &str,
    ) -> Vec<Relationship> {
        let mut relationships = Vec::new();
        let Some(root) = self.xml(sink, name) else {
            return relationships;
        };
        for relationship in root.children_local("Relationship") {
            let attribute = |name| relationship.attr_unqualified(name).unwrap_or("");
            let external = attribute("TargetMode").eq_ignore_ascii_case("External");
            relationships.push(Relationship {
                id: attribute("Id").to_owned(),
                external,
                kind: attribute("Type").to_owned(),
                target: if external {
                    attribute("Target").to_owned()
                } else {
                    resolve(folder, attribute("Target"))
                },
            });
        }
        relationships
    }
}

pub(super) struct Relationship {
    pub(super) id: String,
    pub(super) external: bool,
    pub(super) kind: String,
    pub(super) target: String,
}

impl Relationship {
    /// Tells if the relationship type ends with `/{kind}`, which holds for
    /// both the transitional and the strict namespace.
    pub(super) fn is(&self, kind: &str) -> bool {
        !self.external
            && self
                .kind
                .rsplit_once('/')
                .is_some_and(|(_, last)| last.eq_ignore_ascii_case(kind))
    }
}

/// Returns the internal targets of the relationships of `part` that have one
/// of the types in `kinds`.
pub(super) fn related(
    sink: &mut Sink<'_>,
    package: &mut Package<'_>,
    part: &str,
    kinds: &[&str],
) -> Vec<String> {
    let mut targets = Vec::new();
    for relationship in package.relationships(sink, part) {
        if kinds.iter().any(|kind| relationship.is(kind)) {
            targets.push(relationship.target);
        }
    }
    targets
}

/// Returns the stored name of the first part of type `kind` that `main`
/// relates, or of the part `usual` when no such relationship exists.
pub(super) fn first_part(
    sink: &mut Sink<'_>,
    package: &mut Package<'_>,
    main: &str,
    kind: &str,
    usual: &str,
) -> Option<String> {
    let mut names = related(sink, package, main, &[kind]);
    names.push(usual.to_owned());
    names
        .iter()
        .find_map(|name| package.entry(name).map(str::to_owned))
}

/// Adds each name of `more` that `parts` does not hold yet, without regard to
/// ASCII case.
pub(super) fn union(parts: &mut Vec<String>, more: Vec<String>) {
    for name in more {
        if !parts.iter().any(|part| part.eq_ignore_ascii_case(&name)) {
            parts.push(name);
        }
    }
}

pub(super) struct PartKind {
    pub(super) relationship: &'static str,
    pub(super) prefix: &'static str,
    pub(super) rule: Option<Rule>,
}

pub(super) fn parts(
    sink: &mut Sink<'_>,
    package: &mut Package<'_>,
    sources: &[String],
    kinds: &[PartKind],
) -> Vec<(String, Option<Rule>)> {
    let mut parts: Vec<(String, Option<Rule>)> = Vec::new();
    let mut add = |name: String, rule| {
        if !parts
            .iter()
            .any(|(part, _)| part.eq_ignore_ascii_case(&name))
        {
            parts.push((name, rule));
        }
    };
    for source in sources {
        for relationship in package.relationships(sink, source) {
            if let Some(kind) = kinds.iter().find(|kind| relationship.is(kind.relationship)) {
                add(relationship.target, kind.rule);
            }
        }
    }
    for kind in kinds {
        for name in package.names(kind.prefix, ".xml") {
            if !name.to_ascii_lowercase().contains("/_rels/") {
                add(name, kind.rule);
            }
        }
    }
    parts
}

pub(super) fn children<'a>(
    root: &'a XmlElement,
    group: &str,
    name: &'static str,
) -> impl Iterator<Item = &'a XmlElement> {
    root.child_local(group)
        .map(|parent| parent.children_local(name))
        .into_iter()
        .flatten()
}

pub(super) fn branches(element: &XmlElement) -> impl Iterator<Item = (&XmlElement, usize)> {
    let shown = element
        .child_local("Choice")
        .or_else(|| element.child_local("Fallback"));
    element.elements().map(move |branch| {
        let hidden = !shown.is_some_and(|shown| std::ptr::eq(shown, branch));
        (branch, usize::from(hidden))
    })
}

pub(super) fn target_of(relationships: &[Relationship], element: &XmlElement) -> Option<String> {
    let (_, id) = element
        .attrs
        .iter()
        .find(|(name, _)| name.local == "id" && name.ns.is_some())?;
    relationships
        .iter()
        .find(|relationship| relationship.id == *id)
        .map(|relationship| relationship.target.clone())
}

pub(super) fn resolve(folder: &str, target: &str) -> String {
    let mut parts: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        folder.split('/').filter(|part| !part.is_empty()).collect()
    };
    for piece in target.split('/') {
        match piece {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            piece => parts.push(piece),
        }
    }
    parts.join("/")
}

const MAIN_PARTS: [&str; 3] = [
    "word/document.xml",
    "ppt/presentation.xml",
    "xl/workbook.xml",
];

pub(crate) fn scan(sink: &mut Sink<'_>, bytes: &[u8]) {
    let archive = match Archive::open(bytes, ArchiveLimits::from_limits(&sink.options.limits)) {
        Ok(archive) => archive,
        Err(error) => {
            sink.incomplete(
                &Site::default(),
                weavon_ast::join_text!(
                    "The scan could not open the ZIP package, because ",
                    error,
                    "."
                ),
            );
            return;
        }
    };
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    if names.len() < archive.len() {
        sink.incomplete(
            &Site::default(),
            "The ZIP package has entries with non-UTF-8 names, so the scan could not read them."
                .to_owned(),
        );
    }
    if let Some(comment) = zip_eocd_comment(bytes) {
        let site = Site::part("zip comment");
        if is_binary(comment) {
            sink.incomplete(
                &site,
                "The ZIP package has a binary comment that the scan cannot read.".to_owned(),
            );
        } else {
            let text = decode_lossy(comment);
            report(sink, Some(rules::OFFICE_COMMENT), &site, &text);
        }
    }
    let mut by_key = HashMap::with_capacity(names.len());
    for (index, name) in names.iter().enumerate() {
        if by_key.insert(name.to_ascii_lowercase(), index).is_some() {
            sink.incomplete(
                &Site::part(name.as_str()),
                "The package has two parts whose names differ only in case, so a program can read either part.".to_owned(),
            );
        }
    }
    let mut package = Package {
        archive,
        names: &names,
        by_key,
        state: vec![PartState::default(); names.len()],
    };
    let mimetype = package.text(sink, "mimetype").unwrap_or_default();
    let mimetype = mimetype.trim();
    let mut known = office_open_xml(sink, &mut package);
    if mimetype.starts_with("application/epub") || package.has("META-INF/container.xml") {
        known = true;
        epub::scan(sink, &mut package);
    }
    if mimetype.starts_with("application/vnd.oasis.opendocument") || package.has("content.xml") {
        known = true;
        odf::scan(sink, &mut package);
    }
    if known {
        scan_unlisted_parts(sink, &mut package);
    } else {
        other(sink, &mut package);
    }
}

/// Scans each main part of an Office Open XML package. The package
/// relationship `officeDocument` names the main part, and the root element of
/// the part tells its format. The scan also reads the usual main part names,
/// so one package that holds the parts of more than one format gets each scan.
fn office_open_xml(sink: &mut Sink<'_>, package: &mut Package<'_>) -> bool {
    let mut mains = related(sink, package, "", &["officeDocument"]);
    union(&mut mains, MAIN_PARTS.map(str::to_owned).to_vec());
    let mut stored = Vec::new();
    for main in &mains {
        if let Some(name) = package.entry(main) {
            stored.push(name);
        }
    }
    if stored.is_empty() {
        return false;
    }
    properties(sink, package);
    for &main in &stored {
        let Some(root) = package.xml(sink, main) else {
            continue;
        };
        weavon_ast::match_name! { root.name.local.as_str(),
            "document" => docx::scan(sink, package, main, &root),
            "presentation" => pptx::scan(sink, package, main, &root),
            "workbook" => xlsx::scan(sink, package, main, &root),
            _ => part_text(sink, main, &root),
        }
    }
    unread_parts(sink, package, stored);
    true
}

fn part_text(sink: &mut Sink<'_>, name: &str, root: &XmlElement) {
    report(
        sink,
        Some(rules::OFFICE_META),
        &Site::part(name),
        &paragraph_text(root),
    );
}

pub(super) fn check_part(
    sink: &mut Sink<'_>,
    package: &mut Package<'_>,
    name: &str,
    rule: Option<Rule>,
) {
    if let Some(root) = package.xml(sink, name) {
        report(sink, rule, &Site::part(name), &paragraph_text(&root));
    }
}

pub(super) fn alternative_text(sink: &mut Sink<'_>, site: &Site, element: &XmlElement) {
    for name in ["descr", "title"] {
        for (attribute, value) in &element.attrs {
            if attribute.local == name {
                sink.hidden(rules::OFFICE_ATTR, site, value);
            }
        }
    }
}

pub(super) fn report(sink: &mut Sink<'_>, rule: Option<Rule>, site: &Site, text: &str) {
    if has_text(text) {
        match rule {
            Some(rule) => sink.hidden(rule, site, text),
            None => sink.visible(site, text),
        }
    }
}

/// Reads each XML part that a relationship of the package or of a main
/// part reaches and that no format scan read.
fn unread_parts<'a>(sink: &mut Sink<'_>, package: &mut Package<'a>, mut queue: Vec<&'a str>) {
    for main in &queue {
        if let Some(state) = package.index(main).and_then(|i| package.state.get_mut(i)) {
            state.queued = true;
        }
    }
    queue.push("");
    while let Some(part) = queue.pop() {
        for relationship in package.relationships(sink, part) {
            if relationship.external {
                continue;
            }
            let Some(index) = package.index(&relationship.target) else {
                continue;
            };
            let Some(state) = package.state.get_mut(index) else {
                continue;
            };
            if state.queued {
                continue;
            }
            state.queued = true;
            let Some(target) = package.names.get(index) else {
                continue;
            };
            if !state.read
                && target.to_ascii_lowercase().ends_with(".xml")
                && let Some(root) = package.xml(sink, target)
            {
                part_text(sink, target, &root);
            }
            queue.push(target);
        }
    }
}

fn properties(sink: &mut Sink<'_>, package: &mut Package<'_>) {
    let mut parts = related(
        sink,
        package,
        "",
        &[
            "core-properties",
            "extended-properties",
            "custom-properties",
        ],
    );
    let mut more = [
        "docProps/core.xml",
        "docProps/app.xml",
        "docProps/custom.xml",
    ]
    .map(str::to_owned)
    .to_vec();
    for name in package.names("customXml/", ".xml") {
        let key = name.to_ascii_lowercase();
        if !key.contains("/itemprops") && !key.contains("/_rels/") {
            more.push(name);
        }
    }
    union(&mut parts, more);
    for name in parts {
        let Some(name) = package.entry(&name) else {
            continue;
        };
        if let Some(root) = package.xml(sink, name) {
            leaves(sink, rules::OFFICE_META, &Site::part(name), &root);
        }
    }
    for name in package.names {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with("vbaproject.bin") || lower.ends_with("vbadata.xml") {
            macro_part(sink, name, "a VBA macro project", ShieldSeverity::High);
        } else if lower.contains("/activex/") && lower.ends_with(".bin") {
            macro_part(sink, name, "an ActiveX control", ShieldSeverity::Medium);
        } else if lower.contains("/embeddings/") {
            sink.incomplete(
                &Site::part(name.as_str()),
                "The part is an embedded object, and the scan does not read embedded objects."
                    .to_owned(),
            );
        } else if lower.ends_with(".rels") {
            let folder = name.rsplit_once("/_rels/").map_or("", |(prefix, _)| prefix);
            for relationship in package.relationship_part(sink, name, folder) {
                if relationship.external {
                    let loads = relationship.kind.ends_with("/image")
                        || relationship.kind.ends_with("/frame");
                    check_url(
                        sink,
                        &Site::part(name.as_str()),
                        &relationship.target,
                        "target of a package relationship",
                        loads,
                    );
                } else {
                    let rel_kind = relationship
                        .kind
                        .rsplit_once('/')
                        .map_or(relationship.kind.as_str(), |(_, last)| last)
                        .to_ascii_lowercase();
                    match rel_kind.as_str() {
                        "vbaproject" | "vbadata" | "wordvbadata" | "xlmacrosheet"
                        | "xlintlmacrosheet" => {
                            macro_part(
                                sink,
                                &relationship.target,
                                "a VBA macro project",
                                ShieldSeverity::High,
                            );
                        }
                        "control" => {
                            macro_part(
                                sink,
                                &relationship.target,
                                "an ActiveX control",
                                ShieldSeverity::Medium,
                            );
                        }
                        "oleobject" | "package" => {
                            sink.incomplete(
                                &Site::part(relationship.target.as_str()),
                                "The part is an embedded object, and the scan does not read embedded objects.".to_owned(),
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

pub(super) fn macro_part(sink: &mut Sink<'_>, name: &str, what: &str, severity: ShieldSeverity) {
    sink.push(
        rules::OFFICE_MACRO,
        severity,
        &Site::part(name),
        name,
        weavon_ast::join_text!(
            "The package holds ",
            what,
            ", which can run code when a program opens it."
        ),
    );
}

fn other(sink: &mut Sink<'_>, package: &mut Package<'_>) {
    const TEXT: Words = Words("xml html xhtml htm txt md json csv");
    for name in package.names {
        let lower = name.to_ascii_lowercase();
        if !lower
            .rsplit_once('.')
            .is_some_and(|(_, extension)| TEXT.contains(extension))
        {
            continue;
        }
        if let Some(text) = package.text(sink, name) {
            let kind = markup::sniff(&text);
            markup::scan(sink, &text, kind, &Site::part(name.as_str()));
        }
    }
    sink.incomplete(
        &Site::default(),
        "The ZIP package is of no kind that the scan knows, so the scan read only its text entries.".to_owned(),
    );
}

fn scan_xml_comments(sink: &mut Sink<'_>, part: &str, text: &str) {
    if !text.contains("<!--") {
        return;
    }
    let site = Site::part(part);
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        let after = rest.get(open..).unwrap_or("");
        if let Some(cdata) = after.strip_prefix("<![CDATA[") {
            rest = cdata.split_once("]]>").map_or("", |(_, tail)| tail);
        } else if let Some(comment) = after.strip_prefix("<!--") {
            let (body, tail) = comment.split_once("-->").unwrap_or((comment, ""));
            report(sink, Some(rules::OFFICE_COMMENT), &site, body);
            rest = tail;
        } else {
            rest = after.get(1..).unwrap_or("");
        }
    }
}

fn zip_eocd_comment(bytes: &[u8]) -> Option<&[u8]> {
    let min_start = bytes.len().saturating_sub(65_557);
    let mut pos = bytes.len().checked_sub(22)?;
    loop {
        if bytes.get(pos..pos + 4) == Some(b"PK\x05\x06") {
            let comment_len = usize::from(u16::from_le_bytes([bytes[pos + 20], bytes[pos + 21]]));
            if pos + 22 + comment_len == bytes.len() {
                return (comment_len > 0).then(|| &bytes[pos + 22..]);
            }
        }
        if pos <= min_start {
            return None;
        }
        pos -= 1;
    }
}

fn scan_unlisted_parts(sink: &mut Sink<'_>, package: &mut Package<'_>) {
    const HTML: &[&str] = &[".html", ".xhtml", ".htm", ".svg"];
    const TEXT: &[&str] = &[".txt", ".md", ".json", ".csv"];
    for (index, name) in package.names.iter().enumerate() {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with('/') || package.state.get(index).is_some_and(|part| part.read) {
            continue;
        }
        let site = Site {
            hidden_part: Some(rules::OFFICE_META),
            ..Site::part(name.as_str())
        };
        if lower.ends_with(".js") {
            macro_part(sink, name, "a script", ShieldSeverity::High);
        } else if HTML.iter().any(|suffix| lower.ends_with(suffix)) {
            if let Some(text) = package.text(sink, name) {
                markup::scan(sink, &text, TextKind::Html, &site);
            }
        } else if TEXT.iter().any(|suffix| lower.ends_with(suffix)) {
            if let Some(text) = package.text(sink, name) {
                let kind = markup::sniff(&text);
                markup::scan(sink, &text, kind, &site);
            }
        } else if lower.ends_with(".xml")
            && !matches!(
                lower.as_str(),
                "[content_types].xml" | "meta-inf/manifest.xml" | "settings.xml"
            )
            && let Some(root) = package.xml(sink, name)
        {
            part_text(sink, name, &root);
        }
    }
}

pub(super) fn leaves(sink: &mut Sink<'_>, rule: Rule, site: &Site, element: &XmlElement) {
    for (_, value) in &element.attrs {
        if has_text(value) {
            sink.hidden(rule, site, value);
        }
    }
    report(sink, Some(rule), site, &element.text());
    for child in element.elements() {
        leaves(sink, rule, site, child);
    }
}

const INLINE: Words = Words(
    "r t rPr pPr endParaRPr span a hyperlink ins fld fldSimple smartTag bookmark bookmarkStart bookmarkEnd soft-page-break",
);

pub(super) fn paragraph_text(root: &XmlElement) -> String {
    let mut out = String::new();
    let mut stack: Vec<(&XmlNode, bool)> = root
        .children
        .iter()
        .rev()
        .map(|node| (node, false))
        .collect();
    while let Some((node, closing)) = stack.pop() {
        match node {
            XmlNode::Text(text) => out.push_str(text),
            XmlNode::Element(element) if closing => {
                if !INLINE.contains(&element.name.local) && !out.is_empty() && !out.ends_with('\n')
                {
                    out.push('\n');
                }
            }
            XmlNode::Element(element) => match &*element.name.local {
                "tab" => out.push('\t'),
                "s" => out.push(' '),
                _ => {
                    stack.push((node, true));
                    stack.extend(element.children.iter().rev().map(|node| (node, false)));
                }
            },
        }
    }
    out
}
