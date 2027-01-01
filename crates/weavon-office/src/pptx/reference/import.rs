use weavon_archive::media::is_safe_media_path;
use weavon_ast::SortColdFn as _;

use crate::package::internal_target;

use super::*;

impl Reference {
    pub(super) fn import(
        package: &mut Package<'_>,
        context: &mut Context,
        from_shadow: bool,
    ) -> Result<Self> {
        let native = context.compat_mode().is_native();
        let mut roots = package.relationships("")?;
        let main_path = roots
            .iter()
            .find(|rel| rel_kind(rel, "officeDocument"))
            .and_then(|rel| internal_target("", rel))
            .filter(|path| is_safe_media_path(path))
            .ok_or_else(|| package.error(cold!("Missing presentation relationship")))?;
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
                .gather()
        } else {
            Vec::new()
        };
        main_rels.keep(|rel| !rel_kind(rel, "slide"));
        roots.keep(|rel| !rel_kind(rel, "thumbnail"));
        let mut width = 9_144_000;
        let mut height = 6_858_000;
        if let Some(size) = main.root.child(P, "sldSz") {
            width = positive_size(size, "cx", width);
            height = positive_size(size, "cy", height);
        }
        let (defaults, mut overrides) = content_types(package)?;
        let mut seen = HashSet::from([main_path.clone()]);
        let PartWalk {
            mut parts,
            mut layouts,
            table_style,
            other_style_mar_l,
        } = collect_parts(
            package,
            from_shadow,
            &overrides,
            &roots,
            &main_rels,
            &main_path,
            &mut seen,
        )?;
        let notes_master = main_rels
            .iter()
            .find(|rel| rel_kind(rel, "notesMaster"))
            .and_then(|rel| internal_target(&main_path, rel))
            .unwrap_or_default();
        // Pandoc keeps the other entries of a reference only when their names
        // match its patterns, such as a theme that no part uses. A source deck
        // keeps all of them, apart from its slides and their notes.
        let names: Vec<String> = package
            .entry_names()
            .into_iter()
            .map(str::to_owned)
            .gather();
        let entry_order = names
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, name)| (name, index))
            .collect();
        let entry_defaults = unreached_entries(
            package,
            names,
            from_shadow,
            &mut seen,
            &mut parts,
            &mut overrides,
        )?;
        overrides.retain(|path, _| seen.contains(path));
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
            other_style_mar_l,
            width,
            height,
        };
        reference.add_missing_layouts(&mut layouts, &package.xml_budget, context)?;
        for layout in Layout::ALL {
            if let Some(idx) = layouts.iter().position(|(k, _)| k == layout.name()) {
                reference.layouts.push(layouts.remove_at(idx).1);
            }
        }
        if native {
            let mut custom = Vec::with_capacity(layouts.len());
            for (_, v) in layouts {
                custom.push(v);
            }
            custom.sort_cold_fn(|a, b| a.name.cmp(&b.name).then(a.path.cmp(&b.path)));
            reference.layouts.extend(custom);
        }
        Ok(reference)
    }

    fn add_missing_layouts(
        &mut self,
        layouts: &mut Vec<(String, LayoutPart)>,
        budget: &XmlBudget,
        context: &mut Context,
    ) -> Result<()> {
        let mut missing = Vec::new();
        for layout in Layout::ALL {
            if !layouts.iter().any(|(k, _)| k == layout.name()) {
                missing.push(layout);
            }
        }
        if !missing.is_empty() {
            let master = self.unused_path("ppt/slideMasters/weavonMaster", "xml");
            let theme = self.unused_path("ppt/theme/weavonTheme", "xml");
            let fallback = self.add_master(&master, &theme, &missing, "weavonLayout");
            self.register_master(&master, budget)?;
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
        Ok(())
    }

    pub(super) fn register_master(&mut self, master: &str, budget: &XmlBudget) -> Result<()> {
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
                return Err(crate::BoxError::from(crate::app_err(cold!(
                    "No slide master ID is available"
                ))));
            }
            id -= 1;
        }
        let used: HashSet<&str> = self.main_rels.iter().map(|rel| rel.id.as_str()).collect();
        let mut number = 1usize;
        while used.contains(weavon_data::prefix_u64("rId", number as u64).as_str()) {
            number = number.checked_add(1).ok_or_else(|| {
                crate::BoxError::from(crate::app_err(cold!(
                    "No slide master relationship ID is available"
                )))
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
            budget
                .parse(text, weavon_archive::xml::XmlOptions::default())
                .map(|doc| XmlNode::Element(doc.root))
                .map_err(|error| Error::App(error.format_pandoc()))
        };
        if let Some(XmlNode::Element(list)) = root.children.iter_mut().find(|node| {
            matches!(node, XmlNode::Element(el) if el.name.local == "sldMasterIdLst" && el.name.ns.as_deref() == Some(P))
        }) {
            list.children.push(parse(&entry)?);
        } else {
            let list = weavon_data::concat5("<p:sldMasterIdLst xmlns:p=\"", P, "\">", &entry, "</p:sldMasterIdLst>");
            root.children.insert_at(0, parse(&list)?);
        }
        self.main_rels.push(rel);
        Ok(())
    }

    pub(super) fn add_master(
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
                let bounds = default_bounds(layout, slot, self.width, self.height, self.native);
                let body = match (layout, slot) {
                    (Layout::Title | Layout::Section, 0) => r#"<a:bodyPr anchor="b" />"#,
                    _ => "<a:bodyPr />",
                };
                push_placeholder(&mut shapes, index + 2, kind, slot, bounds, body);
            }
            self.add_xml(
                path.clone(),
                "presentationml.slideLayout",
                weavon_data::concat_slices(&[
                    "<p:sldLayout ",
                    namespaces(),
                    " type=\"",
                    kind,
                    cold!("\" preserve=\"1\"><p:cSld name=\""),
                    name,
                    "\"><p:spTree>",
                    tree(),
                    &shapes,
                    "</p:spTree></p:cSld>",
                    color_override(),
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
                        *slot != 0
                            && weavon_ast::is_name!(*kind, "" | "obj" | "body" | "pic" | "tbl")
                    })
                    .map(|(_, slot)| *slot)
                    .gather(),
                slots: Vec::new(),
                placeholders: Vec::new(),
                shape_ids: Vec::new(),
                group: String::new(),
                namespaces: Vec::new(),
            });
        }
        let mut shapes = String::new();
        for (slot, kind, body) in [
            (
                0,
                "title",
                r#"<a:bodyPr anchor="ctr"><a:normAutofit /></a:bodyPr>"#,
            ),
            (1, "body", cold!("<a:bodyPr><a:normAutofit /></a:bodyPr>")),
        ] {
            let bounds =
                default_bounds(Layout::Content, slot, self.width, self.height, self.native);
            push_placeholder(&mut shapes, slot + 2, kind, slot, bounds, body);
        }
        let styles = master_styles();
        self.add_xml(
            master.into(),
            "presentationml.slideMaster",
            weavon_data::concat_slices(&[
                "<p:sldMaster ",
                namespaces(),
                r#"><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1" /></p:bgRef></p:bg><p:spTree>"#,
                tree(),
                &shapes,
                "</p:spTree></p:cSld>",
                colors(),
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

fn push_placeholder(
    shapes: &mut String,
    id: usize,
    kind: &str,
    slot: usize,
    bounds: Bounds,
    body: &str,
) {
    weavon_data::push_slices(
        shapes,
        &[
            "<p:sp><p:nvSpPr><p:cNvPr id=\"",
            &weavon_data::usize_str(id),
            "\" name=\"",
            kind,
            cold!("\" /><p:cNvSpPr /><p:nvPr><p:ph type=\""),
            kind,
            "\" idx=\"",
            &weavon_data::usize_str(slot),
            "\" /></p:nvPr></p:nvSpPr><p:spPr>",
            &bounds.transform("a"),
            "</p:spPr><p:txBody>",
            body,
            cold!("<a:lstStyle /><a:p /></p:txBody></p:sp>"),
        ],
    );
}

fn content_types(
    package: &mut Package<'_>,
) -> Result<(HashMap<String, String>, HashMap<String, String>)> {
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
    Ok((defaults, overrides))
}

struct PartWalk {
    parts: HashMap<String, Vec<u8>>,
    layouts: Vec<(String, LayoutPart)>,
    table_style: String,
    other_style_mar_l: [Option<i64>; 9],
}

fn collect_parts(
    package: &mut Package<'_>,
    from_shadow: bool,
    overrides: &HashMap<String, String>,
    roots: &[Relationship],
    main_rels: &[Relationship],
    main_path: &str,
    seen: &mut HashSet<String>,
) -> Result<PartWalk> {
    let mut parts = HashMap::new();
    let mut queue: Vec<_> = roots
        .iter()
        .filter_map(|rel| internal_target("", rel))
        .gather();
    queue.extend(
        main_rels
            .iter()
            .filter_map(|rel| internal_target(main_path, rel)),
    );
    let mut layouts: Vec<(String, LayoutPart)> = Vec::new();
    let mut table_style = DEFAULT_TABLE_STYLE.to_owned();
    let mut other_style_mar_l = [None; 9];
    let table_styles_path = main_rels
        .iter()
        .find(|rel| rel_kind(rel, "tableStyles"))
        .and_then(|rel| internal_target(main_path, rel));
    while let Some(path) = queue.pop() {
        // Pandoc skips a part that a relationship names and the package
        // does not hold.
        if !is_safe_media_path(&path) || !package.contains(&path) || !seen.insert(path.clone()) {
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
            let document = PartXml::from_bytes(&bytes, &package.xml_budget)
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
            && let Ok(document) = PartXml::from_bytes(&bytes, &package.xml_budget)
            && let Some(style) = document.root.attr_unqualified("def")
        {
            table_style = style.to_owned();
        }
        let is_slide_master = overrides
            .get(&path)
            .is_some_and(|mime| mime.ends_with(".slideMaster+xml"));
        let is_view_props = overrides
            .get(&path)
            .is_some_and(|mime| mime.ends_with(".viewProps+xml"));
        let bytes = if is_slide_master || (!from_shadow && is_view_props) {
            let mut document = PartXml::from_bytes(&bytes, &package.xml_budget)
                .map_err(|error| package.error(error.format_pandoc()))?;
            if is_slide_master && other_style_mar_l.iter().all(Option::is_none) {
                other_style_mar_l = read_other_style_mar_l(&document.root);
            }
            if !from_shadow {
                if document.root.name.local == "viewPr" {
                    document
                        .root
                        .attrs
                        .keep(|(name, _)| name.ns.is_some() || name.local != "lastView");
                }
                canonical_xml(&document)
            } else {
                bytes
            }
        } else {
            bytes
        };
        parts.insert(path, bytes);
    }
    Ok(PartWalk {
        parts,
        layouts,
        table_style,
        other_style_mar_l,
    })
}

const DEFAULT_OTHER_STYLE_MAR_L: i64 = 347_663;
const LVL_PPR_NAMES: &str =
    "lvl1pPr lvl2pPr lvl3pPr lvl4pPr lvl5pPr lvl6pPr lvl7pPr lvl8pPr lvl9pPr";

fn read_other_style_mar_l(root: &XmlElement) -> [Option<i64>; 9] {
    let mut margins = [None; 9];
    let Some(other) = root
        .child(P, "txStyles")
        .and_then(|styles| styles.child(P, "otherStyle"))
    else {
        return margins;
    };
    for (slot, name) in margins.iter_mut().zip(LVL_PPR_NAMES.split(' ')) {
        if let Some(level) = other.child(A, name) {
            *slot = Some(
                level
                    .attr_unqualified("marL")
                    .and_then(weavon_data::parse_i64)
                    .unwrap_or(DEFAULT_OTHER_STYLE_MAR_L),
            );
        }
    }
    margins
}

fn unreached_entries(
    package: &mut Package<'_>,
    names: Vec<String>,
    from_shadow: bool,
    seen: &mut HashSet<String>,
    parts: &mut HashMap<String, Vec<u8>>,
    overrides: &mut HashMap<String, String>,
) -> Result<Vec<(String, String)>> {
    let mut media_defaults = Vec::new();
    let mut font_defaults = Vec::new();
    for name in names {
        if seen.contains(&name)
            || parts.contains_key(&name)
            || !is_safe_media_path(&name)
            || name.starts_with("ppt/slides/")
            || name.starts_with("ppt/notesSlides/")
            || weavon_ast::is_name!(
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
            add_content_type(&name, overrides, &mut media_defaults, &mut font_defaults);
        }
        parts.insert(name, bytes);
    }
    let mut entry_defaults = media_defaults;
    entry_defaults.append(&mut font_defaults);
    Ok(entry_defaults)
}

/// The entry name patterns of a reference that Pandoc keeps when no
/// relationship reaches the entry. In each pattern, `*` matches a run of
/// characters with no `/`, and it does not match a leading `.` at the start
/// of a name.
const KEPT_UNREACHED: &str = "\
ppt/theme/theme\t.xml\n\
ppt/theme/_rels/theme\t.xml.rels\n\
ppt/slideLayouts/slideLayout\t.xml\n\
ppt/slideLayouts/_rels/slideLayout\t.xml.rels\n\
ppt/media/image\t\n\
ppt/fonts/\t";

pub(super) const APP_PART: &str = "docProps/app.xml";

fn kept_unreached(name: &str) -> bool {
    name == APP_PART
        || KEPT_UNREACHED
            .split('\n')
            .filter_map(|line| line.split_once('\t'))
            .any(|(prefix, suffix)| {
                name.strip_prefix(prefix)
                    .and_then(|rest| rest.strip_suffix(suffix))
                    .is_some_and(|star| {
                        !(star.contains('/') || prefix.ends_with('/') && star.starts_with('.'))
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

fn master_styles() -> &'static str {
    weavon_data::cold::get(weavon_data::cold::PPTX_MASTER_STYLES)
}

fn positive_size(size: &XmlElement, name: &str, default: i64) -> i64 {
    size.attr_unqualified(name)
        .and_then(weavon_data::parse_i32)
        .filter(|value| *value > 0)
        .map_or(default, i64::from)
}
