use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use weavon_ast::SortCold as _;

use crate::CrateResult as Result;
use weavon_archive::media::is_safe_media_path;
use weavon_archive::opc::{self, Relationship};
use weavon_archive::xml::{XmlElement, XmlLimits, XmlNode, escape_xml_attr, escape_xml_text};
use weavon_ast::Text;
use weavon_core::{Context, Error, LogMessage, PathKind, WriterOptions};

use crate::package::{A, P, Package, PartXml, R, RELS, internal_target, rel_kind, resource_path};

pub(super) const NAMESPACES: &str = concat!(
    r#"xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" "#,
    r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
    r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" "#,
    r#"xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math" "#,
    r#"xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main" "#,
    r#"xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" "#,
    r#"xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" "#,
    r#"xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram""#
);
pub(super) const TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const MIME: &str = "application/vnd.openxmlformats-officedocument.";
pub(super) const DEFAULT_TABLE_STYLE: &str = "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}";
pub(super) const TREE: &str = concat!(
    r#"<p:nvGrpSpPr><p:cNvPr id="1" name="" /><p:cNvGrpSpPr /><p:nvPr /></p:nvGrpSpPr>"#,
    r#"<p:grpSpPr><a:xfrm><a:off x="0" y="0" /><a:ext cx="0" cy="0" />"#,
    r#"<a:chOff x="0" y="0" /><a:chExt cx="0" cy="0" /></a:xfrm></p:grpSpPr>"#
);
const COLORS: &str = r#"<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink" />"#;
pub(super) const COLOR_OVERRIDE: &str = "<p:clrMapOvr><a:masterClrMapping /></p:clrMapOvr>";

#[derive(Clone, Copy)]
pub(super) enum Layout {
    Title,
    Content,
    Section,
    Columns,
    Comparison,
    Caption,
    Blank,
}

impl Layout {
    const ALL: [Self; 7] = [
        Self::Title,
        Self::Content,
        Self::Section,
        Self::Columns,
        Self::Comparison,
        Self::Caption,
        Self::Blank,
    ];

    /// The order in which Pandoc looks up the layouts, and so the order of
    /// the warnings for the layouts that a reference lacks.
    const LOOKUP: [Self; 7] = [
        Self::Title,
        Self::Section,
        Self::Content,
        Self::Columns,
        Self::Comparison,
        Self::Caption,
        Self::Blank,
    ];

    fn index(self) -> usize {
        self as usize
    }

    /// Reports each layout of `missing` in the order of [`Layout::LOOKUP`].
    fn report_missing(missing: &[Self], context: &mut Context) {
        for layout in Self::LOOKUP {
            if missing.iter().any(|other| other.index() == layout.index()) {
                context.report(LogMessage::PowerpointTemplateWarning(
                    weavon_core::shared::text_owned(weavon_data::wrap_debug_str(
                        "Couldn't find layout named ",
                        layout.name(),
                        " in provided reference doc. Falling back to the default included with pandoc.",
                    )),
                ));
            }
        }
    }

    fn name(self) -> &'static str {
        [
            "Title Slide",
            "Title and Content",
            "Section Header",
            "Two Content",
            "Comparison",
            "Content with Caption",
            "Blank",
        ][self.index()]
    }

    fn kind(self) -> &'static str {
        [
            "title",
            "obj",
            "secHead",
            "twoObj",
            "twoTxTwoObj",
            "objTx",
            "blank",
        ][self.index()]
    }

    fn placeholders(self) -> &'static [(&'static str, usize)] {
        match self {
            Self::Title => &[("ctrTitle", 0), ("subTitle", 1), ("dt", 10)],
            Self::Content => &[("title", 0), ("obj", 1)],
            Self::Section => &[("title", 0), ("body", 1)],
            Self::Columns | Self::Comparison => &[("title", 0), ("obj", 1), ("obj", 2)],
            Self::Caption => &[("title", 0), ("obj", 1), ("body", 2)],
            Self::Blank => &[],
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Bounds {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

impl Bounds {
    pub fn transform(self, prefix: &str) -> String {
        let Self { x, y, w, h } = self;
        weavon_data::concat_slices(&[
            "<",
            prefix,
            ":xfrm><a:off x=\"",
            &weavon_data::i64_str(x),
            "\" y=\"",
            &weavon_data::i64_str(y),
            "\" /><a:ext cx=\"",
            &weavon_data::i64_str(w),
            "\" cy=\"",
            &weavon_data::i64_str(h),
            "\" /></",
            prefix,
            ":xfrm>",
        ])
    }

    fn read(shape: &XmlElement) -> Option<Self> {
        let transform = shape.child(P, "spPr")?.child(A, "xfrm")?;
        let pos = transform.child(A, "off")?;
        let size = transform.child(A, "ext")?;
        Some(Self {
            x: i64::from(weavon_data::parse_i32(pos.attr_unqualified("x")?)?),
            y: i64::from(weavon_data::parse_i32(pos.attr_unqualified("y")?)?),
            w: i64::from(weavon_data::parse_i32(size.attr_unqualified("cx")?)?).max(1),
            h: i64::from(weavon_data::parse_i32(size.attr_unqualified("cy")?)?).max(1),
        })
    }
}

struct LayoutPart {
    path: String,
    name: String,
    body_slots: Vec<usize>,
    slots: Vec<(usize, Bounds)>,
    placeholders: Vec<(usize, Placeholder)>,
    shape_ids: Vec<usize>,
    group: String,
    namespaces: Vec<(Arc<str>, Arc<str>)>,
}

impl LayoutPart {
    fn read(path: String, root: &XmlElement, slide: &XmlElement) -> Self {
        let mut part = Self {
            path,
            name: slide
                .attr_unqualified("name")
                .unwrap_or_default()
                .to_owned(),
            body_slots: Vec::new(),
            slots: Vec::new(),
            placeholders: Vec::new(),
            shape_ids: Vec::new(),
            group: String::new(),
            namespaces: Vec::new(),
        };
        let Some(tree) = slide.child(P, "spTree") else {
            return part;
        };
        if let (Some(non_visual), Some(properties)) =
            (tree.child(P, "nvGrpSpPr"), tree.child(P, "grpSpPr"))
            && can_copy(non_visual, false)
            && can_copy(properties, false)
        {
            // Keep the whitespace from the layout.
            for node in &tree.children {
                if matches!(node, XmlNode::Text(_))
                    || matches!(node, XmlNode::Element(el) if is_presentation(el, "nvGrpSpPr") || is_presentation(el, "grpSpPr"))
                {
                    write_node(node, &mut part.group);
                }
            }
        }
        let mut seen_slots: Vec<usize> = Vec::new();
        let mut has_title = false;
        for shape in tree.children_ns(P, "sp") {
            let Some(props) = shape.child(P, "nvSpPr") else {
                continue;
            };
            let Some(ph) = props
                .child(P, "nvPr")
                .and_then(|props| props.child(P, "ph"))
            else {
                continue;
            };
            let slot = ph
                .attr_unqualified("idx")
                .and_then(|number| number.parse().ok())
                .unwrap_or_else(|| {
                    if ph.attr_unqualified("type") == Some("dt") {
                        10
                    } else {
                        0
                    }
                });
            let is_title =
                slot == 0 && matches!(ph.attr_unqualified("type"), Some("title" | "ctrTitle"));
            if seen_slots.contains(&slot) {
                if !is_title || has_title {
                    continue;
                }
                part.slots.retain(|&(k, _)| k != slot);
                part.placeholders.retain(|&(k, _)| k != slot);
            } else {
                seen_slots.push(slot);
            }
            has_title |= is_title;
            if slot != 0
                && matches!(
                    ph.attr_unqualified("type"),
                    None | Some("obj" | "body" | "pic" | "tbl")
                )
            {
                part.body_slots.push(slot);
            }
            if let Some(bounds) = Bounds::read(shape) {
                part.slots.push((slot, bounds));
            }
            if let Some(id) = props
                .child(P, "cNvPr")
                .and_then(|el| el.attr_unqualified("id"))
                .and_then(weavon_data::parse_u32)
                && can_copy(shape, true)
            {
                part.placeholders
                    .push((slot, Placeholder::read(shape, id as usize)));
            }
        }
        for (_, placeholder) in &part.placeholders {
            if !part.shape_ids.contains(&placeholder.id) {
                part.shape_ids.push(placeholder.id);
            }
        }
        let mut declared = HashSet::new();
        for (prefix, uri) in tree
            .ns_decls
            .iter()
            .chain(&slide.ns_decls)
            .chain(&root.ns_decls)
        {
            if let Some(prefix) = prefix
                && !matches!(prefix.as_ref(), "a" | "r" | "p")
                && declared.insert(prefix.as_ref())
            {
                part.namespaces.push((prefix.clone(), uri.clone()));
            }
        }
        part
    }
}

pub(super) struct Placeholder {
    pub id: usize,
    before_properties: String,
    properties: String,
    before_body: String,
    after_body: String,
}

impl Placeholder {
    fn read(shape: &XmlElement, id: usize) -> Self {
        let prefix = shape
            .name
            .prefix
            .as_deref()
            .map_or(String::new(), |p| weavon_data::concat2(p, ":"));
        let tag = weavon_data::concat2(&prefix, &(shape.name.local));
        let mut before_properties = String::new();
        let mut properties = String::new();
        let mut before_body = String::new();
        let mut after_body = String::new();
        XmlElement {
            name: shape.name.clone(),
            attrs: shape.attrs.clone(),
            ns_decls: shape.ns_decls.clone(),
            children: Vec::new(),
        }
        .write_to(&mut before_properties);
        before_properties.truncate(before_properties.len() - " />".len());
        before_properties.push('>');

        let mut target = &mut before_properties;
        for node in &shape.children {
            match node {
                XmlNode::Element(el) if is_presentation(el, "spPr") => {
                    el.write_to(&mut properties);
                    target = &mut before_body;
                }
                XmlNode::Element(el) if is_presentation(el, "txBody") => {
                    target = &mut after_body;
                }
                _ => write_node(node, target),
            }
        }
        weavon_data::push3(&mut after_body, "</", &tag, ">");
        Self {
            id,
            before_properties,
            properties,
            before_body,
            after_body,
        }
    }

    pub fn draw(&self, text: &str, bounds: Option<Bounds>, inherit_bounds: bool) -> String {
        let properties = match bounds {
            Some(bounds) => weavon_data::concat3("<p:spPr>", &(bounds.transform("a")), "</p:spPr>"),
            None if inherit_bounds || self.properties.is_empty() => "<p:spPr />".to_owned(),
            None => self.properties.clone(),
        };
        weavon_data::concat_slices(&[
            &self.before_properties,
            &properties,
            &self.before_body,
            "<p:txBody><a:bodyPr /><a:lstStyle />",
            text,
            "</p:txBody>",
            &self.after_body,
        ])
    }
}

fn is_presentation(element: &XmlElement, local: &str) -> bool {
    element.name.ns.as_deref() == Some(P) && element.name.local == local
}

fn can_copy(element: &XmlElement, replace_body: bool) -> bool {
    // The slide does not inherit the layout's default namespace or relationships.
    let mut pending = vec![(element, None, replace_body)];
    while let Some((element, default_ns, replace_body)) = pending.pop() {
        let default_ns = element
            .ns_decls
            .iter()
            .find(|(prefix, _)| prefix.is_none())
            .map_or(default_ns, |(_, uri)| {
                (!uri.is_empty()).then_some(uri.as_ref())
            });
        if (element.name.prefix.is_none() && element.name.ns.as_deref() != default_ns)
            || element
                .attrs
                .iter()
                .any(|(name, _)| name.ns.as_deref() == Some(R))
        {
            return false;
        }
        pending.extend(
            element
                .elements()
                .filter(|child| !replace_body || !is_presentation(child, "txBody"))
                .map(|child| (child, default_ns, false)),
        );
    }
    true
}

fn write_node(node: &XmlNode, out: &mut String) {
    match node {
        XmlNode::Element(el) => el.write_to(out),
        XmlNode::Text(text) => escape_xml_text(text, out),
    }
}

fn collect_namespace_prefixes<'a>(mut xml: &'a str, prefixes: &mut HashSet<&'a str>) {
    while let Some((_, mut tag)) = xml.split_once('<') {
        let end = if tag.starts_with("!--") {
            Some("-->")
        } else if tag.starts_with("![CDATA[") {
            Some("]]>")
        } else if tag.starts_with('?') {
            Some("?>")
        } else if tag.starts_with('/') {
            Some(">")
        } else {
            None
        };
        if let Some(end) = end {
            let Some((_, rest)) = tag.split_once(end) else {
                return;
            };
            xml = rest;
            continue;
        }

        let choice = tag
            .split(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))
            .next()
            .is_some_and(|name| name.ends_with(":Choice"));
        // Read names and the values that list markup compatibility prefixes.
        loop {
            let Some(offset) = tag.find(['>', '"', '\'']) else {
                return;
            };
            let (names, rest) = tag.split_at(offset);
            for name in names.split_ascii_whitespace() {
                if let Some((prefix, _)) = name.split_once(':')
                    && prefix != "xmlns"
                {
                    prefixes.insert(prefix);
                }
            }
            if let Some(rest) = rest.strip_prefix('>') {
                xml = rest;
                break;
            }
            let Some(quote) = rest.chars().next() else {
                return;
            };
            let Some((value, rest)) =
                weavon_core::shared::str_from(rest, quote.len_utf8()).split_once(quote)
            else {
                return;
            };
            if let Some(name) = names
                .trim_end()
                .strip_suffix('=')
                .and_then(|names| names.split_ascii_whitespace().next_back())
                && (name.ends_with(":Ignorable") || (choice && name == "Requires"))
            {
                prefixes.extend(value.split_ascii_whitespace());
            }
            tag = rest;
        }
    }
}

#[test]
fn collects_only_prefixes_in_xml_names() {
    let mut prefixes = HashSet::new();
    collect_namespace_prefixes(
        r#"<shape:sp xmlns:unused="urn:unused" label='value: > "more"' attr:id="1">
             text:content
             <!-- <comment:tag /> -->
             <![CDATA[<cdata:tag />]]>
             <?target <instruction:tag ?>
             <nested:sp />
           </shape:sp>"#,
        &mut prefixes,
    );
    assert_eq!(prefixes, HashSet::from(["shape", "attr", "nested"]));
}

#[test]
fn collects_prefixes_in_markup_compatibility_values() {
    let mut prefixes = HashSet::new();
    collect_namespace_prefixes(
        r#"<mc:AlternateContent mc:Ignorable="custom other">
             <mc:Choice Requires="p14 a14" title="text:only" />
           </mc:AlternateContent>"#,
        &mut prefixes,
    );
    assert_eq!(
        prefixes,
        HashSet::from(["mc", "custom", "other", "p14", "a14"])
    );
}

#[test]
fn reads_the_title_slot_and_supplies_missing_shape_properties() {
    let source = weavon_data::concat_slices(&[
        "<p:sldLayout xmlns=\"",
        P,
        "\" xmlns:p=\"",
        P,
        "\" xmlns:a=\"",
        A,
        "\" xmlns:r=\"",
        R,
        "\">\n             <p:cSld><p:spTree>\n               <p:sp><p:nvSpPr><p:cNvPr id=\"3\"/><p:nvPr><p:ph type=\"body\"/></p:nvPr></p:nvSpPr></p:sp>\n               <p:sp><p:nvSpPr><p:cNvPr id=\"2\"/><p:nvPr><p:ph type=\"title\"/></p:nvPr></p:nvSpPr></p:sp>\n               <p:sp><p:nvSpPr><p:cNvPr id=\"4\"><a:hlinkClick r:id=\"rId9\"/></p:cNvPr><p:nvPr><p:ph idx=\"1\"/></p:nvPr></p:nvSpPr></p:sp>\n               <sp><nvSpPr><cNvPr id=\"5\"/><nvPr><ph idx=\"2\"/></nvPr></nvSpPr></sp>\n               <sp xmlns=\"",
        P,
        "\"><nvSpPr><cNvPr id=\"6\"/><nvPr><ph idx=\"3\"/></nvPr></nvSpPr></sp>\n             </p:spTree></p:cSld>\n           </p:sldLayout>",
    ]);
    let parsed = PartXml::from_bytes(source.as_bytes(), &XmlLimits::default()).unwrap();
    let slide = parsed.root.child(P, "cSld").unwrap();
    let layout = LayoutPart::read("layout.xml".into(), &parsed.root, slide);
    let title = &layout
        .placeholders
        .iter()
        .find(|&&(k, _)| k == 0)
        .unwrap()
        .1;
    assert_eq!(title.id, 2);
    assert!(title.draw("", None, false).contains("<p:spPr />"));
    assert!(layout.group.is_empty());
    let mut ids = layout.shape_ids;
    ids.sort_cold();
    assert_eq!(ids, vec![2, 6]);
}

pub(super) struct Reference {
    pub parts: BTreeMap<String, Vec<u8>>,
    pub overrides: HashMap<String, String>,
    pub defaults: HashMap<String, String>,
    pub main: PartXml,
    pub main_path: String,
    pub main_rels: Vec<Relationship>,
    pub root_rels: Vec<Relationship>,
    pub notes_master: String,
    pub imported: bool,
    pub notes_master_used: bool,
    pub table_style: String,
    entry_order: HashMap<String, usize>,
    pub(super) image_defaults: Vec<(String, String)>,
    entry_defaults: Vec<(String, String)>,
    next_part_number: Vec<((String, String), usize)>,
    layouts: Vec<LayoutPart>,
    selected_layout: Option<usize>,
    pub(super) native: bool,
    pub(super) source_slides: Vec<String>,
    pub(super) from_shadow: bool,
    reserved_notes: HashSet<String>,
    width: i64,
    height: i64,
}

impl Reference {
    pub fn load(options: &WriterOptions, context: &mut Context) -> Result<Self> {
        if let Some(shadow) = super::writer::source_shadow(options, context) {
            let source = Arc::clone(&shadow.package);
            let mut package = Package::from_shadow(&source, context);
            let mut reference = Self::import(&mut package, context, true)?;
            reference.reserved_notes = source
                .entries
                .keys()
                .filter(|path| path.starts_with("ppt/notesSlides/"))
                .cloned()
                .collect();
            return Ok(reference);
        }
        let path = if let Some(name) = options.reference_doc.as_deref() {
            Some(
                resource_path(context, name)
                    .ok_or_else(|| Error::ResourceNotFound(weavon_core::shared::text_from(name)))?,
            )
        } else {
            data_dir_reference(context)
        };
        let Some(path) = path else {
            return Self::default_package(context);
        };
        let data = read_reference(&path, context)?;
        let name = options.reference_doc.as_deref().unwrap_or(&path);
        let mut package = open_reference(&data, name, context)?;
        if has_main_part(&mut package)? {
            let mut reference = Self::import(&mut package, context, false)?;
            // Pandoc takes the application properties of its default deck when
            // the reference has none.
            if !reference.parts.contains_key(APP_PART)
                && let Some(path) = data_dir_reference(context)
            {
                let data = read_reference(&path, context)?;
                let mut default = open_reference(&data, &path, context)?;
                if default.contains(APP_PART) {
                    reference
                        .parts
                        .insert(APP_PART.into(), default.read(APP_PART)?);
                }
            }
            Ok(reference)
        } else {
            Self::join_with_default(&mut package, context)
        }
    }

    /// Pandoc joins a reference that has no presentation part with its
    /// default deck: a part of the reference replaces the default part with
    /// the same path. The reference has no layouts, so each layout comes
    /// from the default deck with a warning.
    fn join_with_default(reference: &mut Package<'_>, context: &mut Context) -> Result<Self> {
        let parts = reference.entries()?;
        let joined = match data_dir_reference(context) {
            Some(path) => {
                let data = read_reference(&path, context)?;
                let mut entries = open_reference(&data, &path, context)?.entries()?;
                entries.extend(parts);
                let source = weavon_core::SourcePackage { entries };
                Self::import(
                    &mut Package::from_entries(&source, context, "PPTX reference"),
                    context,
                    false,
                )?
            }
            None => {
                let mut deck = Self::default_package(context)?;
                for (path, bytes) in parts {
                    if let Some(part) = deck.parts.get_mut(&path) {
                        *part = bytes;
                    }
                }
                deck
            }
        };
        Layout::report_missing(&Layout::ALL, context);
        Ok(joined)
    }

    fn layout(&self, layout: Layout) -> &LayoutPart {
        &self.layouts[self.selected_layout.unwrap_or_else(|| layout.index())]
    }

    pub(super) fn select_layout(&mut self, name: Option<&str>) {
        self.selected_layout = name.filter(|_| self.native).and_then(|name| {
            self.layouts
                .iter()
                .position(|layout| layout.name == name)
                .or_else(|| {
                    self.layouts
                        .iter()
                        .position(|layout| layout.name.eq_ignore_ascii_case(name))
                })
        });
    }

    pub(super) fn body_slots(&self, layout: Layout) -> &[usize] {
        &self.layout(layout).body_slots
    }

    pub fn layout_path(&self, layout: Layout) -> &str {
        &self.layout(layout).path
    }

    pub fn placeholder(&self, layout: Layout, slot: usize) -> Option<&Placeholder> {
        self.layout(layout)
            .placeholders
            .iter()
            .find(|&&(k, _)| k == slot)
            .map(|(_, v)| v)
    }

    pub fn layout_has_shape_id(&self, layout: Layout, id: usize) -> bool {
        self.layout(layout).shape_ids.contains(&id)
    }

    pub fn slide_group(&self, layout: Layout) -> &str {
        let group = &self.layout(layout).group;
        if group.is_empty() { TREE } else { group }
    }

    pub fn slide_namespaces(&self, layout: Layout, shapes: &str) -> String {
        let mut result = weavon_data::concat_slices(&[
            "xmlns:a=\"",
            A,
            "\" xmlns:r=\"",
            R,
            "\" xmlns:p=\"",
            P,
            "\"",
        ]);
        let mut used = HashSet::new();
        collect_namespace_prefixes(shapes, &mut used);
        collect_namespace_prefixes(self.slide_group(layout), &mut used);
        let mut declared = HashSet::new();
        for (prefix, uri) in &self.layout(layout).namespaces {
            if used.contains(prefix.as_ref()) {
                declared.insert(prefix.as_ref());
                weavon_data::push3(&mut result, " xmlns:", prefix, "=\"");
                escape_xml_attr(uri, &mut result);
                result.push('"');
            }
        }
        for declaration in NAMESPACES.split(' ').skip(3) {
            if let Some((prefix, _)) = declaration
                .strip_prefix("xmlns:")
                .and_then(|decl| decl.split_once('='))
                && !declared.contains(prefix)
                && used.contains(prefix)
            {
                result.push(' ');
                result.push_str(declaration);
            }
        }
        result
    }

    /// The extension types in the order that Pandoc writes them: the XML
    /// and relationship types, then each other extension once, first for
    /// the document images and then for the media and fonts that the
    /// reference keeps.
    pub fn pandoc_defaults(&self) -> Vec<(&str, &str)> {
        let mut defaults = vec![
            ("xml", "application/xml"),
            (
                "rels",
                "application/vnd.openxmlformats-package.relationships+xml",
            ),
        ];
        let mut seen = HashSet::new();
        for (extension, mime) in self.image_defaults.iter().chain(&self.entry_defaults) {
            if seen.insert(extension.as_str()) {
                defaults.push((extension.as_str(), mime.as_str()));
            }
        }
        defaults
    }

    pub fn manifest_order(&self, path: &str, mime: &str) -> (u8, usize) {
        let kind = mime
            .strip_prefix(MIME)
            .and_then(|name| name.strip_suffix("+xml"));
        let rank = match kind {
            Some("extended-properties") => 0,
            Some("presentationml.slideLayout") => 1,
            Some("presentationml.slideMaster") => 2,
            Some("theme") => 3,
            Some("presentationml.presProps") => 4,
            Some("presentationml.tableStyles") => 5,
            Some("presentationml.notesMaster") => 6,
            _ if path == "docProps/core.xml" => 7,
            Some("custom-properties") => 8,
            Some("presentationml.presentation.main") => 9,
            Some("presentationml.viewProps") => 10,
            Some("presentationml.slide") => 11,
            Some("presentationml.notesSlide") => 12,
            _ => 13,
        };
        let order = match rank {
            11 | 12 => path
                .rsplit('/')
                .next()
                .and_then(|name| name.strip_suffix(".xml"))
                .and_then(|name| {
                    name.trim_start_matches(|c: char| !c.is_ascii_digit())
                        .parse()
                        .ok()
                })
                .unwrap_or(usize::MAX),
            _ => self.entry_order.get(path).copied().unwrap_or(usize::MAX),
        };
        (rank, order)
    }

    pub fn bounds(&self, layout: Layout, slot: usize) -> Bounds {
        self.layout(layout)
            .slots
            .iter()
            .find(|&&(k, _)| k == slot)
            .map(|&(_, b)| b)
            .unwrap_or_else(|| default_bounds(layout, slot, self.width, self.height, self.native))
    }

    pub(super) fn content_frame(&self) -> Bounds {
        default_bounds(Layout::Content, 1, self.width, self.height, self.native)
    }

    pub fn add_xml(&mut self, path: String, kind: &str, xml: String) {
        self.overrides
            .insert(path.clone(), weavon_data::concat3(MIME, kind, "+xml"));
        self.parts.insert(path, with_declaration(xml).into_bytes());
    }

    pub fn add_rels(&mut self, owner: &str, relationships: &[Relationship]) {
        self.parts.insert(
            opc::rels_part_for(owner),
            relationship_xml(relationships).into_bytes(),
        );
    }

    pub fn add_notes_master(&mut self) {
        self.notes_master_used = true;
        if !self.notes_master.is_empty() {
            return;
        }
        let path = self.unused_path("ppt/notesMasters/notesMaster", "xml");
        let theme = self.unused_path("ppt/theme/theme", "xml");
        self.add_xml(theme.clone(), "theme", theme_xml(self.native));
        self.add_xml(
            path.clone(),
            "presentationml.notesMaster",
            weavon_data::concat_slices(&[
                "<p:notesMaster ",
                NAMESPACES,
                "><p:cSld><p:spTree>",
                TREE,
                "</p:spTree></p:cSld>",
                COLORS,
                "</p:notesMaster>",
            ]),
        );
        self.add_rels(
            &path,
            &[relationship(
                1,
                "theme",
                relative_target(&path, &theme),
                false,
            )],
        );
        self.notes_master = path;
    }

    pub fn prepare_notes_master(&mut self) {
        if !self.imported || self.from_shadow {
            return;
        }
        self.main_rels.retain(|rel| !rel_kind(rel, "notesMaster"));
        if !self.notes_master_used && !self.notes_master.is_empty() {
            self.overrides.remove(&self.notes_master);
            self.parts.remove(&self.notes_master);
            let rels = opc::rels_part_for(&self.notes_master);
            self.overrides.remove(&rels);
            self.parts.remove(&rels);
            self.notes_master.clear();
        }
    }

    pub(super) fn replay_part(
        &mut self,
        package: &weavon_core::SourcePackage,
        path: &str,
        kind: &str,
    ) {
        if let Some(bytes) = package.get(path) {
            self.overrides.insert(
                path.into(),
                weavon_data::concat3(
                    "application/vnd.openxmlformats-officedocument.",
                    kind,
                    "+xml",
                ),
            );
            self.parts.insert(path.into(), bytes.to_vec());
        }
        let rels = opc::rels_part_for(path);
        if let Some(bytes) = package.get(&rels) {
            self.parts.insert(rels, bytes.to_vec());
        }
    }

    pub(super) fn unused_notes_path(&mut self) -> String {
        loop {
            let path = self.unused_path("ppt/notesSlides/notesSlide", "xml");
            if !self.reserved_notes.contains(&path) {
                return path;
            }
        }
    }

    pub fn unused_path(&mut self, prefix: &str, ext: &str) -> String {
        let idx = if let Some(idx) = self
            .next_part_number
            .iter()
            .position(|((p, e), _)| p == prefix && e == ext)
        {
            idx
        } else {
            self.next_part_number
                .push(((prefix.to_owned(), ext.to_owned()), 1));
            self.next_part_number.len() - 1
        };
        loop {
            let number = self.next_part_number[idx].1;
            self.next_part_number[idx].1 += 1;
            let path = weavon_data::concat4(prefix, &weavon_data::usize_str(number), ".", ext);
            if !self.parts.contains_key(&path) {
                return path;
            }
        }
    }

    fn import(package: &mut Package<'_>, context: &mut Context, from_shadow: bool) -> Result<Self> {
        let native = context.compat_mode().is_native();
        let mut roots = package.relationships("")?;
        let main_path = roots
            .iter()
            .find(|rel| rel_kind(rel, "officeDocument"))
            .and_then(|rel| internal_target("", rel))
            .filter(|path| is_safe_media_path(path))
            .ok_or_else(|| package.error("Missing presentation relationship"))?;
        let main = package.xml(&main_path)?;
        let mut main_rels = package.relationships(&main_path)?;
        let source_slides = if from_shadow {
            let rels = crate::package::rel_index(main_rels.clone());
            main.root
                .child(P, "sldIdLst")
                .into_iter()
                .flat_map(|list| list.children_ns(P, "sldId"))
                .filter_map(|slide| {
                    crate::package::rel_attr(slide, "id")
                        .and_then(|id| rels.get(id))
                        .and_then(|rel| internal_target(&main_path, rel))
                })
                .collect()
        } else {
            Vec::new()
        };
        main_rels.retain(|rel| !rel_kind(rel, "slide"));
        roots.retain(|rel| !rel_kind(rel, "thumbnail"));
        let mut width = 9_144_000;
        let mut height = 6_858_000;
        if let Some(size) = main.root.child(P, "sldSz") {
            width = positive_size(size, "cx", width);
            height = positive_size(size, "cy", height);
        }
        let types = package.xml("[Content_Types].xml")?;
        let mut defaults = HashMap::new();
        let mut overrides = HashMap::<String, String>::new();
        for child in types
            .root
            .elements()
            .filter(|el| el.name.ns.as_deref() == Some(TYPES))
        {
            let Some(mime) = child.attr_unqualified("ContentType") else {
                continue;
            };
            if let Some(ext) = child.attr_unqualified("Extension") {
                defaults.insert(ext.into(), mime.into());
            } else if let Some(path) = child
                .attr_unqualified("PartName")
                .and_then(|name| name.strip_prefix('/'))
            {
                overrides.insert(path.into(), mime.into());
            }
        }
        let mut parts = BTreeMap::new();
        let mut seen = HashSet::from([main_path.clone()]);
        let mut queue: Vec<_> = roots
            .iter()
            .filter_map(|rel| internal_target("", rel))
            .collect();
        queue.extend(
            main_rels
                .iter()
                .filter_map(|rel| internal_target(&main_path, rel)),
        );
        let mut layouts: Vec<(String, LayoutPart)> = Vec::new();
        let mut table_style = DEFAULT_TABLE_STYLE.to_owned();
        let table_styles_path = main_rels
            .iter()
            .find(|rel| rel_kind(rel, "tableStyles"))
            .and_then(|rel| internal_target(&main_path, rel));
        let notes_master = main_rels
            .iter()
            .find(|rel| rel_kind(rel, "notesMaster"))
            .and_then(|rel| internal_target(&main_path, rel))
            .unwrap_or_default();
        while let Some(path) = queue.pop() {
            // Pandoc skips a part that a relationship names and the package
            // does not hold.
            if !is_safe_media_path(&path) || !package.contains(&path) || !seen.insert(path.clone())
            {
                continue;
            }
            let relations = package.relationships(&path)?;
            queue.extend(
                relations
                    .iter()
                    .filter_map(|rel| internal_target(&path, rel)),
            );
            if !relations.is_empty() {
                let rels_path = opc::rels_part_for(&path);
                let bytes = if !from_shadow
                    && overrides
                        .get(&path)
                        .is_some_and(|mime| mime.ends_with(".slideMaster+xml"))
                {
                    canonical_xml(&package.xml(&rels_path)?)
                } else {
                    package.read(&rels_path)?
                };
                parts.insert(rels_path, bytes);
            }
            let bytes = package.read(&path)?;
            if overrides
                .get(&path)
                .is_some_and(|mime| mime.ends_with(".slideLayout+xml"))
            {
                let document = PartXml::from_bytes(&bytes, &package.xml_limits)
                    .map_err(|error| package.error(error.format_pandoc()))?;
                if let Some(slide) = document.root.child(P, "cSld") {
                    let name = slide.attr_unqualified("name").unwrap_or_default();
                    if !layouts.iter().any(|(k, _)| k == name) {
                        layouts.push((
                            name.to_owned(),
                            LayoutPart::read(path.clone(), &document.root, slide),
                        ));
                    }
                }
            }
            if table_styles_path.as_deref() == Some(&path)
                && let Ok(document) = PartXml::from_bytes(&bytes, &package.xml_limits)
                && let Some(style) = document.root.attr_unqualified("def")
            {
                table_style = style.to_owned();
            }
            let bytes = if !from_shadow
                && overrides.get(&path).is_some_and(|mime| {
                    mime.ends_with(".slideMaster+xml") || mime.ends_with(".viewProps+xml")
                }) {
                let mut document = PartXml::from_bytes(&bytes, &package.xml_limits)
                    .map_err(|error| package.error(error.format_pandoc()))?;
                if document.root.name.local == "viewPr" {
                    document
                        .root
                        .attrs
                        .retain(|(name, _)| name.ns.is_some() || name.local != "lastView");
                }
                canonical_xml(&document)
            } else {
                bytes
            };
            parts.insert(path, bytes);
        }
        // Pandoc keeps the other entries of a reference only when their names
        // match its patterns, such as a theme that no part uses. A source deck
        // keeps all of them, apart from its slides and their notes.
        let names: Vec<String> = package
            .entry_names()
            .into_iter()
            .map(str::to_owned)
            .collect();
        let mut media_defaults = Vec::new();
        let mut font_defaults = Vec::new();
        let entry_order = names
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, name)| (name, index))
            .collect();
        for name in names {
            if seen.contains(&name)
                || parts.contains_key(&name)
                || !is_safe_media_path(&name)
                || name.starts_with("ppt/slides/")
                || name.starts_with("ppt/notesSlides/")
                || matches!(
                    name.as_str(),
                    "[Content_Types].xml" | "_rels/.rels" | "docProps/custom.xml"
                )
                || (!from_shadow && (name == "docProps/core.xml" || !kept_unreached(&name)))
            {
                continue;
            }
            seen.insert(name.clone());
            let bytes = package.read(&name)?;
            if !from_shadow {
                add_content_type(
                    &name,
                    &mut overrides,
                    &mut media_defaults,
                    &mut font_defaults,
                );
            }
            parts.insert(name, bytes);
        }
        overrides.retain(|path, _| seen.contains(path));
        let mut entry_defaults = media_defaults;
        entry_defaults.append(&mut font_defaults);
        let mut reference = Self {
            parts,
            overrides,
            defaults,
            main,
            main_path,
            main_rels,
            root_rels: roots,
            notes_master,
            imported: true,
            notes_master_used: false,
            table_style,
            entry_order,
            image_defaults: Vec::new(),
            entry_defaults,
            next_part_number: Vec::new(),
            layouts: Vec::new(),
            selected_layout: None,
            native,
            source_slides,
            from_shadow,
            reserved_notes: HashSet::new(),
            width,
            height,
        };
        let mut missing = Vec::new();
        for layout in Layout::ALL {
            if !layouts.iter().any(|(k, _)| k == layout.name()) {
                missing.push(layout);
            }
        }
        if !missing.is_empty() {
            let master = reference.unused_path("ppt/slideMasters/weavonMaster", "xml");
            let theme = reference.unused_path("ppt/theme/weavonTheme", "xml");
            let fallback = reference.add_master(&master, &theme, &missing, "weavonLayout");
            reference.register_master(&master, &package.xml_limits)?;
            Layout::report_missing(&missing, context);
            for (layout, part) in missing.into_iter().zip(fallback) {
                let key = layout.name();
                if let Some((_, existing)) = layouts.iter_mut().find(|(k, _)| k == key) {
                    *existing = part;
                } else {
                    layouts.push((key.into(), part));
                }
            }
        }
        for layout in Layout::ALL {
            if let Some(idx) = layouts.iter().position(|(k, _)| k == layout.name()) {
                reference.layouts.push(layouts.remove(idx).1);
            }
        }
        if native {
            let mut custom = Vec::with_capacity(layouts.len());
            for (_, v) in layouts {
                custom.push(v);
            }
            custom.sort_cold_by(|a, b| a.name.cmp(&b.name).then(a.path.cmp(&b.path)));
            reference.layouts.extend(custom);
        }
        Ok(reference)
    }

    fn register_master(
        &mut self,
        master: &str,
        limits: &weavon_archive::xml::XmlLimits,
    ) -> Result<()> {
        let root = &mut self.main.root;
        let mut ids: HashSet<u32> = HashSet::new();
        if let Some(list) = root.child(P, "sldMasterIdLst") {
            for node in list.children_ns(P, "sldMasterId") {
                if let Some(id) = node.attr_unqualified("id").and_then(weavon_data::parse_u32) {
                    ids.insert(id);
                }
            }
        }
        let mut id = u32::MAX;
        while ids.contains(&id) {
            if id <= 2_147_483_648 {
                return Err(crate::BoxError::from(crate::app_err(
                    "No slide master ID is available",
                )));
            }
            id -= 1;
        }
        let used: HashSet<&str> = self.main_rels.iter().map(|rel| rel.id.as_str()).collect();
        let mut number = 1usize;
        while used.contains(weavon_data::prefix_u64("rId", number as u64).as_str()) {
            number = number.checked_add(1).ok_or_else(|| {
                crate::BoxError::from(crate::app_err(
                    "No slide master relationship ID is available",
                ))
            })?;
        }
        let target = relative_target(&self.main_path, master);
        let rel = relationship(number, "slideMaster", target, false);
        let rel_id = &rel.id;
        let entry = weavon_data::concat_slices(&[
            "<p:sldMasterId xmlns:p=\"",
            P,
            "\" xmlns:r=\"",
            R,
            "\" id=\"",
            &weavon_data::u64_str(u64::from(id)),
            "\" r:id=\"",
            rel_id,
            "\" />",
        ]);
        let parse = |text| {
            weavon_archive::xml::parse(text, limits, weavon_archive::xml::XmlOptions::default())
                .map(|doc| XmlNode::Element(doc.root))
                .map_err(|error| Error::App(error.format_pandoc()))
        };
        if let Some(XmlNode::Element(list)) = root.children.iter_mut().find(|node| {
            matches!(node, XmlNode::Element(el) if el.name.local == "sldMasterIdLst" && el.name.ns.as_deref() == Some(P))
        }) {
            list.children.push(parse(&entry)?);
        } else {
            let list = weavon_data::concat5("<p:sldMasterIdLst xmlns:p=\"", P, "\">", &entry, "</p:sldMasterIdLst>");
            root.children.insert(0, parse(&list)?);
        }
        self.main_rels.push(rel);
        Ok(())
    }

    fn default_package(context: &Context) -> Result<Self> {
        let main_path = "ppt/presentation.xml".to_owned();
        let width = 9_144_000;
        let height = 6_858_000;
        let main = weavon_data::concat_slices(&[
            "<p:presentation ",
            NAMESPACES,
            "><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\" /></p:sldMasterIdLst><p:sldSz cx=\"",
            &weavon_data::i64_str(width),
            "\" cy=\"",
            &weavon_data::i64_str(height),
            "\" type=\"screen4x3\" /><p:notesSz cx=\"",
            &weavon_data::i64_str(height),
            "\" cy=\"",
            &weavon_data::i64_str(width),
            "\" /></p:presentation>",
        ]);
        let main = PartXml::parse(&main, &XmlLimits::for_document(context))
            .map_err(|error| Error::App(error.format_pandoc()))?;
        let mut reference = Self {
            parts: BTreeMap::new(),
            overrides: HashMap::from([(
                main_path.clone(),
                weavon_data::concat2(MIME, "presentationml.presentation.main+xml"),
            )]),
            defaults: HashMap::from([
                (
                    "rels".into(),
                    "application/vnd.openxmlformats-package.relationships+xml".into(),
                ),
                ("xml".into(), "application/xml".into()),
            ]),
            main,
            main_path,
            main_rels: vec![relationship(
                1,
                "slideMaster",
                "slideMasters/slideMaster1.xml",
                false,
            )],
            root_rels: vec![relationship(
                1,
                "officeDocument",
                "ppt/presentation.xml",
                false,
            )],
            notes_master: String::new(),
            imported: false,
            notes_master_used: false,
            table_style: DEFAULT_TABLE_STYLE.to_owned(),
            entry_order: HashMap::new(),
            image_defaults: Vec::new(),
            entry_defaults: Vec::new(),
            next_part_number: Vec::new(),
            layouts: Vec::new(),
            selected_layout: None,
            native: context.compat_mode().is_native(),
            source_slides: Vec::new(),
            from_shadow: false,
            reserved_notes: HashSet::new(),
            width,
            height,
        };
        reference.layouts = reference.add_master(
            "ppt/slideMasters/slideMaster1.xml",
            "ppt/theme/theme1.xml",
            &Layout::ALL,
            "slideLayout",
        );
        for (kind, name, root, attributes) in [
            (
                "presProps",
                "presentationml.presProps",
                "p:presentationPr",
                "",
            ),
            ("viewProps", "presentationml.viewProps", "p:viewPr", ""),
            (
                "tableStyles",
                "presentationml.tableStyles",
                "a:tblStyleLst",
                r#" def="{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}""#,
            ),
        ] {
            let file = weavon_data::concat2(kind, ".xml");
            reference.main_rels.push(relationship(
                reference.main_rels.len() + 1,
                kind,
                &file,
                false,
            ));
            reference.add_xml(
                weavon_data::concat2("ppt/", &file),
                name,
                weavon_data::concat_slices(&["<", root, " ", NAMESPACES, attributes, " />"]),
            );
        }
        Ok(reference)
    }

    fn add_master(
        &mut self,
        master: &str,
        theme: &str,
        kinds: &[Layout],
        prefix: &str,
    ) -> Vec<LayoutPart> {
        let mut master_rels = vec![relationship(
            1,
            "theme",
            relative_target(master, theme),
            false,
        )];
        let mut layouts = Vec::new();
        let mut layout_ids = String::new();
        for (index, &layout) in kinds.iter().enumerate() {
            let number = index + 1;
            let path = self.unused_path(&weavon_data::concat2("ppt/slideLayouts/", prefix), "xml");
            let target = relative_target(master, &path);
            master_rels.push(relationship(number + 1, "slideLayout", target, false));
            {
                weavon_data::push_wrap_u64(
                    &mut layout_ids,
                    "<p:sldLayoutId id=\"",
                    (2_147_483_649usize + index) as u64,
                    "\" r:id=\"rId",
                );
                weavon_data::push_usize(&mut layout_ids, number + 1);
                layout_ids.push_str("\" />");
            }
            let name = layout.name();
            let kind = layout.kind();
            let mut shapes = String::new();
            for (index, (kind, slot)) in layout.placeholders().iter().copied().enumerate() {
                let position = default_bounds(layout, slot, self.width, self.height, self.native)
                    .transform("a");
                {
                    weavon_data::push_wrap_u64(
                        &mut shapes,
                        "<p:sp><p:nvSpPr><p:cNvPr id=\"",
                        (index + 2) as u64,
                        "\" name=\"",
                    );
                    shapes.push_str(kind);
                    shapes.push_str("\" /><p:cNvSpPr /><p:nvPr><p:ph type=\"");
                    shapes.push_str(kind);
                    weavon_data::push_wrap_u64(
                        &mut shapes,
                        "\" idx=\"",
                        (slot) as u64,
                        "\" /></p:nvPr></p:nvSpPr><p:spPr>",
                    );
                    shapes.push_str(&position);
                    shapes.push_str(
                        "</p:spPr><p:txBody><a:bodyPr /><a:lstStyle /><a:p /></p:txBody></p:sp>",
                    );
                }
            }
            self.add_xml(
                path.clone(),
                "presentationml.slideLayout",
                weavon_data::concat_slices(&[
                    "<p:sldLayout ",
                    NAMESPACES,
                    " type=\"",
                    kind,
                    "\" preserve=\"1\"><p:cSld name=\"",
                    name,
                    "\"><p:spTree>",
                    TREE,
                    &shapes,
                    "</p:spTree></p:cSld>",
                    COLOR_OVERRIDE,
                    "</p:sldLayout>",
                ]),
            );
            self.add_rels(
                &path,
                &[relationship(
                    1,
                    "slideMaster",
                    relative_target(&path, master),
                    false,
                )],
            );
            layouts.push(LayoutPart {
                path,
                name: name.to_owned(),
                body_slots: layout
                    .placeholders()
                    .iter()
                    .filter(|(kind, slot)| {
                        *slot != 0 && matches!(*kind, "" | "obj" | "body" | "pic" | "tbl")
                    })
                    .map(|(_, slot)| *slot)
                    .collect(),
                slots: Vec::new(),
                placeholders: Vec::new(),
                shape_ids: Vec::new(),
                group: String::new(),
                namespaces: Vec::new(),
            });
        }
        let styles = master_styles();
        self.add_xml(
            master.into(),
            "presentationml.slideMaster",
            weavon_data::concat_slices(&[
                "<p:sldMaster ",
                NAMESPACES,
                "><p:cSld><p:spTree>",
                TREE,
                "</p:spTree></p:cSld>",
                COLORS,
                "<p:sldLayoutIdLst>",
                &layout_ids,
                "</p:sldLayoutIdLst>",
                styles,
                "</p:sldMaster>",
            ]),
        );
        self.add_rels(master, &master_rels);
        self.add_xml(theme.into(), "theme", theme_xml(self.native));
        layouts
    }
}

fn data_dir_reference(context: &mut Context) -> Option<String> {
    let dirs: Vec<String> = context
        .state
        .all_data_dirs()
        .map(ToOwned::to_owned)
        .collect();
    dirs.into_iter()
        .map(|dir| weavon_data::concat2(&dir, "/reference.pptx"))
        .find(|name| context.host().path_kind(name, true).ok() == Some(PathKind::File))
}

fn read_reference(path: &str, context: &mut Context) -> Result<Vec<u8>> {
    let max = usize::try_from(context.limits.max_resource_size).unwrap_or(usize::MAX);
    Ok(context.read_file_limited(path, max)?)
}

fn open_reference<'a>(data: &'a [u8], name: &str, context: &Context) -> Result<Package<'a>> {
    let mut limits = context.limits;
    limits.max_input_size = limits.max_resource_size;
    let mode = context.compat_mode();
    Package::open_with_error(data, &limits, context, "PPTX reference", |error| {
        error.reference_doc_error("PPTX", name, mode)
    })
}

/// Tests that the officeDocument relationship of the package names an entry.
fn has_main_part(package: &mut Package<'_>) -> Result<bool> {
    let main = package
        .relationships("")?
        .iter()
        .find(|rel| rel_kind(rel, "officeDocument"))
        .and_then(|rel| internal_target("", rel));
    Ok(main.is_some_and(|path| package.contains(&path)))
}

fn master_styles() -> &'static str {
    weavon_data::cold::get(weavon_data::cold::PPTX_MASTER_STYLES)
}

fn positive_size(size: &XmlElement, name: &str, default: i64) -> i64 {
    size.attr_unqualified(name)
        .and_then(weavon_data::parse_i32)
        .filter(|value| *value > 0)
        .map_or(default, i64::from)
}

fn default_bounds(layout: Layout, slot: usize, width: i64, height: i64, native: bool) -> Bounds {
    let (x, y, w, h) = match (layout, slot) {
        (Layout::Title, 0) if native => (7, 25, 86, 24),
        (Layout::Section, 0) if native => (7, 37, 86, 24),
        (_, 0) if native => (7, 5, 86, 13),
        (Layout::Columns | Layout::Comparison, 1) if native => (7, 22, 40, 69),
        (Layout::Columns | Layout::Comparison, 2) if native => (53, 22, 40, 69),
        (Layout::Content, _) if native => (7, 22, 86, 69),
        (Layout::Title, 0) => (5, 28, 90, 22),
        (Layout::Title, 10) => (10, 79, 80, 8),
        (Layout::Title, _) => (10, 53, 80, 24),
        (Layout::Section, 0) => (5, 40, 90, 20),
        (_, 0) => (5, 4, 90, 12),
        (Layout::Columns | Layout::Comparison, 1) => (5, 18, 43, 67),
        (Layout::Columns | Layout::Comparison, 2) => (52, 18, 43, 67),
        (Layout::Caption, 1) => (38, 18, 57, 67),
        (Layout::Caption, 2) => (5, 18, 30, 67),
        (_, _) => (5, 18, 90, 67),
    };
    Bounds {
        x: x * width / 100,
        y: y * height / 100,
        w: (w * width / 100).max(1),
        h: (h * height / 100).max(1),
    }
}

fn theme_xml(native: bool) -> String {
    weavon_data::cold::get(if native {
        weavon_data::cold::PPTX_THEME_NATIVE
    } else {
        weavon_data::cold::PPTX_THEME_COMPAT
    })
    .to_owned()
}

pub(super) fn relative_target(owner: &str, target: &str) -> String {
    let mut from = owner
        .rsplit_once('/')
        .map_or("", |(dir, _)| dir)
        .split('/')
        .filter(|s| !s.is_empty())
        .peekable();
    let mut to = target.split('/').peekable();
    while from.peek().is_some() && from.peek() == to.peek() {
        from.next();
        to.next();
    }
    let mut path = "../".repeat(from.count());
    path.push_str(&to.collect::<Vec<_>>().join("/"));
    path
}

pub(super) fn relationship(
    id: usize,
    kind: &str,
    target: impl Into<Text>,
    external: bool,
) -> Relationship {
    relationship_inner(id, kind, target.into(), external)
}

#[inline(never)]
fn relationship_inner(id: usize, kind: &str, target: Text, external: bool) -> Relationship {
    Relationship {
        id: weavon_core::shared::text_owned(weavon_data::prefix_u64("rId", (id) as u64)),
        kind: weavon_core::shared::text_owned(weavon_data::concat3(R, "/", kind)),
        target,
        external,
    }
}

/// Starts a part that Weavon writes with the XML declaration, as Pandoc does.
pub(super) fn with_declaration(xml: String) -> String {
    if xml.starts_with("<?xml") {
        xml
    } else {
        weavon_data::concat2(DECLARATION, &xml)
    }
}

pub(super) const DECLARATION: &str = r#"<?xml version="1.0" encoding="UTF-8"?>"#;

pub(super) fn relationship_xml(relationships: &[Relationship]) -> String {
    let mut xml = weavon_data::concat4(DECLARATION, "<Relationships xmlns=\"", RELS, "\"");
    if relationships.is_empty() {
        xml.push_str(" />");
        return xml;
    }
    xml.push('>');
    for rel in relationships {
        xml.push_str("<Relationship Id=\"");
        escape_xml_attr(&rel.id, &mut xml);
        xml.push_str("\" Type=\"");
        escape_xml_attr(&rel.kind, &mut xml);
        xml.push_str("\" Target=\"");
        escape_xml_attr(&rel.target, &mut xml);
        if rel.external {
            xml.push_str("\" TargetMode=\"External");
        }
        xml.push_str("\" />");
    }
    xml.push_str("</Relationships>");
    xml
}

fn canonical_xml(document: &PartXml) -> Vec<u8> {
    let mut xml = DECLARATION.to_owned();
    document.root.write_to(&mut xml);
    xml.into_bytes()
}

pub(super) fn prune_section_slides(root: &mut XmlElement, retained_ids: &[u32]) {
    const P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";
    fn elem_match<'a>(node: &'a mut XmlNode, ns: &str, local: &str) -> Option<&'a mut XmlElement> {
        match node {
            XmlNode::Element(el) if el.name.ns.as_deref() == Some(ns) && el.name.local == local => {
                Some(el)
            }
            _ => None,
        }
    }
    for n1 in &mut root.children {
        let Some(ext_lst) = elem_match(n1, P, "extLst") else {
            continue;
        };
        for n2 in &mut ext_lst.children {
            let Some(ext) = elem_match(n2, P, "ext") else {
                continue;
            };
            for n3 in &mut ext.children {
                let Some(sec_lst) = elem_match(n3, P14, "sectionLst") else {
                    continue;
                };
                for n4 in &mut sec_lst.children {
                    let Some(sec) = elem_match(n4, P14, "section") else {
                        continue;
                    };
                    for n5 in &mut sec.children {
                        let Some(list) = elem_match(n5, P14, "sldIdLst") else {
                            continue;
                        };
                        list.children.retain(|node| {
                            !matches!(node, XmlNode::Element(el)
                                if el.name.ns.as_deref() == Some(P14) && el.name.local == "sldId"
                                    && el.attr_unqualified("id").and_then(|id| id.parse().ok())
                                        .is_none_or(|id| !retained_ids.contains(&id)))
                        });
                    }
                }
            }
        }
    }
}

pub(super) fn append_main_children(
    reference: &mut Reference,
    slides: &str,
    notes: &str,
    limits: &weavon_archive::xml::XmlLimits,
) -> Result<()> {
    use weavon_archive::xml::{XmlOptions, parse};
    let declarations = reference.main.root.ns_decls.clone();
    let imported = reference.imported;
    let parse_child = |xml| {
        parse(xml, limits, XmlOptions::default())
            .map(|mut doc| {
                if imported {
                    doc.root
                        .ns_decls
                        .retain(|decl| !declarations.contains(decl));
                }
                XmlNode::Element(doc.root)
            })
            .map_err(|error| Error::App(error.format_pandoc()))
    };
    let children = &mut reference.main.root.children;
    children.retain(|node| {
        !matches!(node, XmlNode::Element(el)
        if el.name.ns.as_deref() == Some(P)
            && matches!(el.name.local.as_str(), "sldIdLst" | "notesMasterIdLst" | "custShowLst"))
    });
    if !notes.is_empty() {
        let note_index = children
            .iter()
            .position(|node| {
                matches!(node, XmlNode::Element(el)
            if el.name.ns.as_deref() == Some(P) && el.name.local != "sldMasterIdLst")
            })
            .unwrap_or(children.len());
        children.insert(note_index, parse_child(notes)?);
    }
    let slide_index = children.iter().position(|node| matches!(node, XmlNode::Element(el)
        if el.name.ns.as_deref() == Some(P)
            && !matches!(el.name.local.as_str(), "sldMasterIdLst" | "notesMasterIdLst" | "handoutMasterIdLst")))
        .unwrap_or(children.len());
    children.insert(slide_index, parse_child(slides)?);
    let bytes = if reference.imported {
        canonical_xml(&reference.main)
    } else {
        let mut xml = String::new();
        reference.main.root.write_to(&mut xml);
        xml.into_bytes()
    };
    reference.parts.insert(reference.main_path.clone(), bytes);
    Ok(())
}

#[test]
fn register_master_uses_set_membership_for_many_occupied_ids() {
    let context = Context::pure();
    let mut reference = Reference::default_package(&context).unwrap();
    let count = 5_000u32;
    let mut master_entries = String::new();
    for offset in 0..count {
        let id = u32::MAX - offset;
        master_entries.push_str(&format!(
            r#"<p:sldMasterId id="{id}" r:id="rId{}" />"#,
            offset + 1
        ));
    }
    let xml = format!(
        r#"<p:presentation {NAMESPACES}><p:sldMasterIdLst>{master_entries}</p:sldMasterIdLst></p:presentation>"#
    );
    let limits = weavon_archive::xml::XmlLimits::default();
    *reference.main =
        weavon_archive::xml::parse(&xml, &limits, weavon_archive::xml::XmlOptions::default())
            .unwrap();
    reference.main_rels = (1..=usize::try_from(count).unwrap())
        .map(|n| {
            relationship(
                n,
                "slideMaster",
                format!("slideMasters/slideMaster{n}.xml"),
                false,
            )
        })
        .collect();

    reference
        .register_master("ppt/slideMasters/weavonMaster1.xml", &limits)
        .unwrap();

    let added_rel = reference.main_rels.last().unwrap();
    assert_eq!(added_rel.id.as_str(), format!("rId{}", count + 1));
    let list = reference.main.root.child(P, "sldMasterIdLst").unwrap();
    let added_el = list.children_ns(P, "sldMasterId").last().unwrap();
    assert_eq!(
        added_el.attr_unqualified("id"),
        Some((u32::MAX - count).to_string().as_str())
    );
    assert_eq!(added_el.attr(R, "id"), Some(added_rel.id.as_str()));
}

/// The entry name patterns of a reference that Pandoc keeps when no
/// relationship reaches the entry. In each pattern, `*` matches a run of
/// characters with no `/`, and it does not match a leading `.` at the start
/// of a name.
const KEPT_UNREACHED: [(&str, &str); 6] = [
    ("ppt/theme/theme", ".xml"),
    ("ppt/theme/_rels/theme", ".xml.rels"),
    ("ppt/slideLayouts/slideLayout", ".xml"),
    ("ppt/slideLayouts/_rels/slideLayout", ".xml.rels"),
    ("ppt/media/image", ""),
    ("ppt/fonts/", ""),
];

const APP_PART: &str = "docProps/app.xml";

fn kept_unreached(name: &str) -> bool {
    name == APP_PART
        || KEPT_UNREACHED.iter().any(|(prefix, suffix)| {
            name.strip_prefix(prefix)
                .and_then(|rest| rest.strip_suffix(suffix))
                .is_some_and(|star| {
                    !star.contains('/') && !(prefix.ends_with('/') && star.starts_with('.'))
                })
        })
}

/// Gives a kept entry the content type that Pandoc gives its name: a theme or
/// a layout gets its part type, a media file gets the type of its extension,
/// and a font gets a type only for the extension `fntdata`.
fn add_content_type(
    name: &str,
    overrides: &mut HashMap<String, String>,
    media: &mut Vec<(String, String)>,
    fonts: &mut Vec<(String, String)>,
) {
    let file = name.rsplit('/').next().unwrap_or(name);
    let kind = if !file.ends_with(".xml") {
        None
    } else if name.starts_with("ppt/theme/theme") {
        Some("theme+xml")
    } else if name.starts_with("ppt/slideLayouts/slideLayout") {
        Some("presentationml.slideLayout+xml")
    } else {
        None
    };
    if let Some(kind) = kind {
        overrides
            .entry(name.to_owned())
            .or_insert_with(|| weavon_data::concat2(MIME, kind));
        return;
    }
    let Some((_, extension)) = file.rsplit_once('.') else {
        return;
    };
    let (list, mime) = if name.starts_with("ppt/media/") {
        let mime =
            weavon_archive::mime::by_path(file).unwrap_or(weavon_archive::media::OCTET_STREAM);
        (media, mime)
    } else if extension == "fntdata" {
        (fonts, "application/x-fontdata")
    } else {
        return;
    };
    add_default(list, extension, mime);
}

pub(super) fn add_default(list: &mut Vec<(String, String)>, extension: &str, mime: &str) {
    if !list.iter().any(|(known, _)| known == extension) {
        list.push((extension.to_owned(), mime.to_owned()));
    }
}
