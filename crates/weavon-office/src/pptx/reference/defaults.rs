use weavon_core::PathKind;

use crate::package::internal_target;

use super::*;

impl Reference {
    pub(super) fn default_package(context: &Context) -> Result<Self> {
        let main_path = "ppt/presentation.xml".to_owned();
        let width = 9_144_000;
        let height = 6_858_000;
        let main = weavon_data::concat_slices(&[
            "<p:presentation ",
            namespaces(),
            cold!(
                "><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\" /></p:sldMasterIdLst><p:sldSz cx=\""
            ),
            &weavon_data::i64_str(width),
            "\" cy=\"",
            &weavon_data::i64_str(height),
            cold!("\" type=\"screen4x3\" /><p:notesSz cx=\""),
            &weavon_data::i64_str(height),
            "\" cy=\"",
            &weavon_data::i64_str(width),
            "\" />",
            weavon_data::cold::get(weavon_data::cold::PPTX_PRESENTATION_END),
        ]);
        let main = PartXml::parse(&main, &XmlBudget::for_document(context))
            .map_err(|error| Error::App(error.format_pandoc()))?;
        let mut reference = Self {
            parts: HashMap::new(),
            overrides: HashMap::from([(
                main_path.clone(),
                weavon_data::concat2(MIME, cold!("presentationml.presentation.main+xml")),
            )]),
            defaults: HashMap::from([
                (
                    "rels".into(),
                    cold!("application/vnd.openxmlformats-package.relationships+xml").into(),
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
            table_style: "{B7A1D3C4-52E6-4F0B-9C8D-3A6E1F2D4B70}".to_owned(),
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
            other_style_mar_l: [
                Some(0),
                Some(342_900),
                Some(685_800),
                Some(1_028_700),
                Some(1_371_600),
                Some(1_714_500),
                Some(2_057_400),
                Some(2_400_300),
                Some(2_743_200),
            ],
            width,
            height,
        };
        reference.layouts = reference.add_master(
            "ppt/slideMasters/slideMaster1.xml",
            "ppt/theme/theme1.xml",
            &Layout::ALL,
            "slideLayout",
        );
        for (kind, name, root, rest) in [
            (
                "presProps",
                "presentationml.presProps",
                "p:presentationPr",
                " />",
            ),
            ("viewProps", "presentationml.viewProps", "p:viewPr", " />"),
            (
                "tableStyles",
                "presentationml.tableStyles",
                "a:tblStyleLst",
                weavon_data::cold::get(weavon_data::cold::PPTX_TABLE_STYLES),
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
                weavon_data::concat_slices(&["<", root, " ", namespaces(), rest]),
            );
        }
        Ok(reference)
    }
}

pub(super) fn data_dir_reference(context: &mut Context) -> Option<String> {
    let dirs: Vec<String> = context
        .state
        .all_data_dirs()
        .map(ToOwned::to_owned)
        .gather();
    dirs.into_iter()
        .map(|dir| weavon_data::concat2(&dir, "/reference.pptx"))
        .find(|name| context.host().path_kind(name, true).ok() == Some(PathKind::File))
}

pub(super) fn read_reference(path: &str, context: &mut Context) -> Result<Vec<u8>> {
    let max = usize::try_from(context.limits.max_resource_size).unwrap_or(usize::MAX);
    Ok(context.read_file_limited(path, max)?)
}

pub(super) fn open_reference<'a>(
    data: &'a [u8],
    name: &str,
    context: &Context,
) -> Result<Package<'a>> {
    let mut limits = context.limits;
    limits.max_input_size = limits.max_resource_size;
    let mode = context.compat_mode();
    Package::open_with_error(data, &limits, context, "PPTX reference", |error| {
        error.reference_doc_error("PPTX", name, mode)
    })
}

/// Tests that the officeDocument relationship of the package names an entry.
pub(super) fn has_main_part(package: &mut Package<'_>) -> Result<bool> {
    let main = package
        .relationships("")?
        .iter()
        .find(|rel| rel_kind(rel, "officeDocument"))
        .and_then(|rel| internal_target("", rel));
    Ok(main.is_some_and(|path| package.contains(&path)))
}

pub(super) fn default_bounds(
    layout: Layout,
    slot: usize,
    width: i64,
    height: i64,
    native: bool,
) -> Bounds {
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

pub(super) fn theme_xml(native: bool) -> String {
    weavon_data::cold::get(if native {
        weavon_data::cold::PPTX_THEME_NATIVE
    } else {
        weavon_data::cold::PPTX_THEME_COMPAT
    })
    .to_owned()
}
