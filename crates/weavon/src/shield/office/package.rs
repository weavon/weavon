use weavon_archive::xml::{XmlBudget, XmlElement, XmlLimits, XmlNode, XmlOptions};
use weavon_archive::zip::{Archive, ArchiveLimits};

use crate::shield::markup::{self, check_url};
use crate::shield::rules;
use crate::shield::{ShieldSeverity, Sink, Site, decode_text};

use super::{docx, epub, odf, pptx, xlsx};

pub(super) struct Package<'a> {
    archive: Archive<'a>,
    names: Vec<String>,
}

impl Package<'_> {
    pub(super) fn has(&self, name: &str) -> bool {
        self.names.iter().any(|entry| entry == name)
    }

    pub(super) fn names(&self, prefix: &str, suffix: &str) -> Vec<String> {
        self.names
            .iter()
            .filter(|name| name.starts_with(prefix) && name.ends_with(suffix))
            .cloned()
            .collect()
    }

    pub(super) fn read(&mut self, sink: &mut Sink<'_>, name: &str) -> Option<Vec<u8>> {
        match self.archive.read(name) {
            Ok(bytes) => bytes,
            Err(error) => {
                sink.incomplete(
                    &Site::part(name),
                    format!("The scan could not read the part, because {error}."),
                );
                None
            }
        }
    }

    pub(super) fn text(&mut self, sink: &mut Sink<'_>, name: &str) -> Option<String> {
        self.read(sink, name).map(|bytes| decode_text(&bytes))
    }

    pub(super) fn xml(&mut self, sink: &mut Sink<'_>, name: &str) -> Option<XmlElement> {
        let text = self.text(sink, name)?;
        let budget = XmlBudget::new(XmlLimits::from_limits(&sink.options.limits));
        match budget.parse(text.trim_start_matches('\u{FEFF}'), XmlOptions::default()) {
            Ok(doc) => Some(doc.root),
            Err(error) => {
                sink.incomplete(
                    &Site::part(name),
                    format!("The scan could not parse the XML of the part, because {error}."),
                );
                None
            }
        }
    }

    pub(super) fn relationships(&mut self, sink: &mut Sink<'_>, part: &str) -> Vec<Relationship> {
        let (folder, file) = part.rsplit_once('/').unwrap_or(("", part));
        let rels = if folder.is_empty() {
            format!("_rels/{file}.rels")
        } else {
            format!("{folder}/_rels/{file}.rels")
        };
        if !self.has(&rels) {
            return Vec::new();
        }
        let Some(root) = self.xml(sink, &rels) else {
            return Vec::new();
        };
        root.children_local("Relationship")
            .map(|relationship| {
                let target = relationship.attr_unqualified("Target").unwrap_or("");
                let external = relationship
                    .attr_unqualified("TargetMode")
                    .is_some_and(|mode| mode.eq_ignore_ascii_case("External"));
                Relationship {
                    id: relationship.attr_unqualified("Id").unwrap_or("").to_owned(),
                    kind: relationship
                        .attr_unqualified("Type")
                        .unwrap_or("")
                        .to_owned(),
                    target: if external {
                        target.to_owned()
                    } else {
                        resolve(folder, target)
                    },
                }
            })
            .collect()
    }
}

pub(super) struct Relationship {
    pub(super) id: String,
    pub(super) kind: String,
    pub(super) target: String,
}

/// Returns the `r:id` attribute of an element, which is an attribute `id`
/// in the relationships namespace.
pub(super) fn relationship_id(element: &XmlElement) -> Option<&str> {
    element
        .attrs
        .iter()
        .find(|(name, _)| name.local == "id" && name.ns.is_some())
        .map(|(_, value)| value.as_str())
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

enum Kind {
    Docx,
    Pptx,
    Xlsx,
    OpenDocument,
    Epub,
    Other,
}

pub(crate) fn scan(sink: &mut Sink<'_>, bytes: &[u8]) {
    let archive = match Archive::open(bytes, ArchiveLimits::from_limits(&sink.options.limits)) {
        Ok(archive) => archive,
        Err(error) => {
            sink.incomplete(
                &Site::default(),
                format!("The scan could not open the ZIP package, because {error}."),
            );
            return;
        }
    };
    let names = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut package = Package { archive, names };
    let mimetype = if package.has("mimetype") {
        package.text(sink, "mimetype").unwrap_or_default()
    } else {
        String::new()
    };
    let kind = if package.has("word/document.xml") {
        Kind::Docx
    } else if package.has("ppt/presentation.xml") {
        Kind::Pptx
    } else if package.has("xl/workbook.xml") {
        Kind::Xlsx
    } else if mimetype.trim().starts_with("application/epub")
        || package.has("META-INF/container.xml") && !package.has("content.xml")
    {
        Kind::Epub
    } else if mimetype
        .trim()
        .starts_with("application/vnd.oasis.opendocument")
        || package.has("content.xml")
    {
        Kind::OpenDocument
    } else {
        Kind::Other
    };
    match kind {
        Kind::Docx => {
            office_open_xml(sink, &mut package);
            docx::scan(sink, &mut package);
        }
        Kind::Pptx => {
            office_open_xml(sink, &mut package);
            pptx::scan(sink, &mut package);
        }
        Kind::Xlsx => {
            office_open_xml(sink, &mut package);
            xlsx::scan(sink, &mut package);
        }
        Kind::OpenDocument => odf::scan(sink, &mut package),
        Kind::Epub => epub::scan(sink, &mut package),
        Kind::Other => other(sink, &mut package),
    }
}

fn office_open_xml(sink: &mut Sink<'_>, package: &mut Package<'_>) {
    for name in [
        "docProps/core.xml",
        "docProps/app.xml",
        "docProps/custom.xml",
    ] {
        if package.has(name)
            && let Some(root) = package.xml(sink, name)
        {
            leaves(sink, &rules::OFFICE_META, &Site::part(name), &root);
        }
    }
    for name in package.names("customXml/", ".xml") {
        if name.contains("/itemProps") || name.contains("/_rels/") {
            continue;
        }
        if let Some(root) = package.xml(sink, &name) {
            leaves(sink, &rules::OFFICE_META, &Site::part(name.as_str()), &root);
        }
    }
    let names = package.names.clone();
    for name in &names {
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
            outside_links(sink, package, name);
        }
    }
}

pub(super) fn macro_part(sink: &mut Sink<'_>, name: &str, what: &str, severity: ShieldSeverity) {
    sink.push(
        &rules::OFFICE_MACRO,
        severity,
        &Site::part(name),
        name,
        format!("The package holds {what}, which can run code when a program opens it."),
    );
}

fn outside_links(sink: &mut Sink<'_>, package: &mut Package<'_>, name: &str) {
    let Some(root) = package.xml(sink, name) else {
        return;
    };
    for relationship in root.children_local("Relationship") {
        let external = relationship
            .attr_unqualified("TargetMode")
            .is_some_and(|mode| mode.eq_ignore_ascii_case("External"));
        let kind = relationship.attr_unqualified("Type").unwrap_or("");
        if let (true, Some(target)) = (external, relationship.attr_unqualified("Target")) {
            let loads = kind.ends_with("/image") || kind.ends_with("/frame");
            check_url(
                sink,
                &Site::part(name),
                target,
                "target of a package relationship",
                loads,
            );
        }
    }
}

fn other(sink: &mut Sink<'_>, package: &mut Package<'_>) {
    const TEXT: &[&str] = &[
        ".xml", ".html", ".xhtml", ".htm", ".txt", ".md", ".json", ".csv",
    ];
    let names = package.names.clone();
    for name in &names {
        let lower = name.to_ascii_lowercase();
        if !TEXT.iter().any(|suffix| lower.ends_with(suffix)) {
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

pub(super) fn leaves(
    sink: &mut Sink<'_>,
    rule: &'static rules::Rule,
    site: &Site,
    root: &XmlElement,
) {
    let mut stack = vec![root];
    while let Some(element) = stack.pop() {
        for (_, value) in &element.attrs {
            if value.chars().any(char::is_alphabetic) {
                sink.hidden(rule, site, value);
            }
        }
        let text = element.text();
        if text.chars().any(char::is_alphanumeric) {
            sink.hidden(rule, site, &text);
        }
        stack.extend(element.elements().collect::<Vec<_>>().into_iter().rev());
    }
}

const INLINE: &[&str] = &[
    "r",
    "t",
    "rPr",
    "pPr",
    "endParaRPr",
    "span",
    "a",
    "hyperlink",
    "ins",
    "fld",
    "fldSimple",
    "smartTag",
    "bookmark",
    "bookmarkStart",
    "bookmarkEnd",
    "soft-page-break",
];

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
                if !INLINE.contains(&&*element.name.local)
                    && !out.is_empty()
                    && !out.ends_with('\n')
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
