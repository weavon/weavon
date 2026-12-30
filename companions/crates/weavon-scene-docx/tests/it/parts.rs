//! The parts of the file: which ones there are, and what is always in them.

use std::collections::BTreeSet;

use crate::common::*;
use weavon_scene_docx::units::{ParaId, SignedTwips, Twips};
use weavon_scene_docx::*;

/// The order of the children that the schema of WordprocessingML asks for.
const ORDER: &[(&str, &[&str])] = &[
    (
        "w:pPr",
        &[
            "w:pStyle",
            "w:keepNext",
            "w:keepLines",
            "w:pageBreakBefore",
            "w:widowControl",
            "w:numPr",
            "w:pBdr",
            "w:shd",
            "w:tabs",
            "w:bidi",
            "w:spacing",
            "w:ind",
            "w:contextualSpacing",
            "w:jc",
            "w:outlineLvl",
            "w:rPr",
            "w:sectPr",
        ],
    ),
    (
        "w:rPr",
        &[
            "w:rStyle",
            "w:rFonts",
            "w:b",
            "w:bCs",
            "w:i",
            "w:iCs",
            "w:caps",
            "w:smallCaps",
            "w:strike",
            "w:dstrike",
            "w:vanish",
            "w:color",
            "w:spacing",
            "w:kern",
            "w:sz",
            "w:szCs",
            "w:highlight",
            "w:u",
            "w:shd",
            "w:vertAlign",
            "w:rtl",
            "w:lang",
        ],
    ),
    (
        "w:tblPr",
        &[
            "w:tblStyle",
            "w:tblStyleRowBandSize",
            "w:tblW",
            "w:jc",
            "w:tblInd",
            "w:tblBorders",
            "w:tblLayout",
            "w:tblCellMar",
            "w:tblLook",
            "w:tblDescription",
        ],
    ),
    (
        "w:tcPr",
        &[
            "w:tcW",
            "w:gridSpan",
            "w:vMerge",
            "w:tcBorders",
            "w:shd",
            "w:tcMar",
            "w:vAlign",
        ],
    ),
    ("w:tbl", &["w:tblPr", "w:tblGrid", "w:tr"]),
    (
        "w:sectPr",
        &[
            "w:headerReference",
            "w:footerReference",
            "w:type",
            "w:pgSz",
            "w:pgMar",
            "w:pgNumType",
            "w:cols",
            "w:vAlign",
            "w:titlePg",
            "w:docGrid",
        ],
    ),
    (
        "w:style",
        &[
            "w:name",
            "w:basedOn",
            "w:next",
            "w:qFormat",
            "w:pPr",
            "w:rPr",
            "w:tblPr",
            "w:tcPr",
            "w:tblStylePr",
        ],
    ),
    (
        "w:lvl",
        &[
            "w:start",
            "w:numFmt",
            "w:lvlRestart",
            "w:pStyle",
            "w:isLgl",
            "w:suff",
            "w:lvlText",
            "w:lvlJc",
            "w:pPr",
            "w:rPr",
        ],
    ),
    ("w:numbering", &["w:abstractNum", "w:num"]),
    (
        "w:settings",
        &[
            "w:zoom",
            "w:mirrorMargins",
            "w:gutterAtTop",
            "w:defaultTabStop",
            "w:autoHyphenation",
            "w:evenAndOddHeaders",
            "w:characterSpacingControl",
            "w:footnotePr",
            "w:endnotePr",
            "w:compat",
            "w:decimalSymbol",
            "w:listSeparator",
        ],
    ),
];

fn check_order(root: &Xml) {
    root.each(&mut |node| {
        let Some((_, order)) = ORDER.iter().find(|(name, _)| *name == node.name) else {
            return;
        };
        let places: Vec<usize> = node
            .names()
            .iter()
            .map(|child| {
                let place = order.iter().position(|name| name == child);
                place.unwrap_or_else(|| panic!("{child} is not in the list for {}", node.name))
            })
            .collect();
        assert!(places.is_sorted(), "{} has {:?}", node.name, node.names());
    });
}

#[test]
fn each_part_is_well_formed_and_in_the_order_of_the_schema() {
    for (name, bytes) in package(&sample()).files() {
        if name.ends_with(".xml") || name.ends_with(".rels") {
            check_order(&Xml::parse(&bytes));
        }
    }
}

#[test]
fn relationships_and_content_types_name_the_parts_of_the_file() {
    let files = package(&sample()).files();
    let names: BTreeSet<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names.len(), files.len(), "no file is there two times");
    assert_eq!(files[0].0, "[Content_Types].xml");
    let types = Xml::parse(&files[0].1);
    for entry in types.all("Override") {
        assert!(names.contains(&entry.attribute("PartName")[1..]));
    }
    let extensions: Vec<&str> = types
        .all("Default")
        .iter()
        .map(|entry| entry.attribute("Extension"))
        .collect();
    let overrides: Vec<&str> = types
        .all("Override")
        .iter()
        .map(|entry| entry.attribute("PartName"))
        .collect();
    let mut reached = BTreeSet::from(["[Content_Types].xml".to_owned()]);
    for (name, bytes) in &files {
        let is_typed = overrides.contains(&format!("/{name}").as_str())
            || extensions.contains(&name.rsplit_once('.').unwrap().1);
        assert!(
            is_typed || name == "[Content_Types].xml",
            "{name} has a content type"
        );
        let Some((folder, owner)) = name
            .strip_suffix(".rels")
            .and_then(|name| name.split_once("_rels/"))
        else {
            continue;
        };
        reached.insert(name.clone());
        assert!(owner.is_empty() || names.contains(format!("{folder}{owner}").as_str()));
        let root = Xml::parse(bytes);
        let ids: Vec<&str> = root
            .children
            .iter()
            .map(|node| node.attribute("Id"))
            .collect();
        assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());
        for node in &root.children {
            if !node.attributes.contains_key("TargetMode") {
                let target = format!("{folder}{}", node.attribute("Target"));
                assert!(names.contains(target.as_str()), "{target} is in the file");
                reached.insert(target);
            }
        }
        if !owner.is_empty() {
            let (_, xml) = files
                .iter()
                .find(|(other, _)| *other == format!("{folder}{owner}"))
                .unwrap();
            Xml::parse(xml).each(&mut |node| {
                for key in ["r:id", "r:embed"] {
                    if let Some(id) = node.attributes.get(key) {
                        assert!(
                            ids.contains(&id.as_str()),
                            "{id} is a relationship of {owner}"
                        );
                    }
                }
            });
        }
    }
    assert_eq!(
        reached.len(),
        files.len(),
        "a relationship goes to each part"
    );
}

/// The page setup of each `w:sectPr` of a document.
fn setups(document: &Xml) -> Vec<(String, String, String)> {
    let sections = document.all("w:sectPr");
    let setup = |section: &&Xml| {
        let size = section.at("w:pgSz");
        let margins = section.at("w:pgMar");
        for side in [
            "w:top", "w:right", "w:bottom", "w:left", "w:header", "w:footer", "w:gutter",
        ] {
            margins.attribute(side).parse::<i32>().unwrap();
        }
        let get = |name| size.attribute(name).to_owned();
        (
            get("w:w"),
            get("w:h"),
            margins.attribute("w:left").to_owned(),
        )
    };
    sections.iter().map(setup).collect()
}

#[test]
fn each_section_has_a_page_size_and_margins() {
    let letter = ("12240".to_owned(), "15840".to_owned(), "1440".to_owned());
    // A document with no section, an empty section, text, and a table at the end.
    let table = Block::Table(table(vec![row(vec![cell("a")])], 1));
    for blocks in [vec![], vec![body("text")], vec![table]] {
        assert_eq!(
            setups(&document(&scene(blocks))),
            std::slice::from_ref(&letter)
        );
    }
    let document = document(&SceneDoc::default());
    assert_eq!(setups(&document), [letter]);
    assert_eq!(document.at("w:body").names().last(), Some(&"w:sectPr"));

    let document = crate::common::document(&sample());
    let pages: Vec<_> = setups(&document)
        .into_iter()
        .map(|(width, height, _)| (width, height))
        .collect();
    let pages: Vec<_> = pages
        .iter()
        .map(|(width, height)| (width.as_str(), height.as_str()))
        .collect();
    assert_eq!(pages, [("12240", "15840"), ("16838", "11906")]);
    assert_eq!(
        document.all("w:sectPr")[1]
            .at("w:pgSz")
            .attribute("w:orient"),
        "landscape"
    );
}

#[test]
fn the_section_for_the_present_writer_has_the_page_too() {
    let scene = SceneDoc::default();
    let Route::Scene(job) = route(WriteMode::NativeScene, Some(&scene), false) else {
        panic!("the native mode writes a scene");
    };
    let xml = job.section_xml();
    let wrapped = format!(r#"<w:body xmlns:w="w">{xml}</w:body>"#);
    assert_eq!(setups(&Xml::parse(wrapped.as_bytes())).len(), 1);
}

#[test]
fn margins_that_leave_no_place_for_text_become_smaller() {
    let mut scene = scene(vec![body("text")]);
    scene.sections[0].props.margins = Margins {
        left: Twips::new(9000),
        right: Twips::new(9000),
        top: SignedTwips::new(-9000),
        bottom: SignedTwips::new(9000),
        ..Margins::default()
    };
    let document = document(&scene);
    let margins = document.all("w:pgMar")[0];
    let side = |name| margins.attribute(name).parse::<i32>().unwrap();
    assert!(side("w:left") + side("w:right") < 12_240);
    assert!(side("w:top").abs() + side("w:bottom") < 15_840);
}

#[test]
fn a_file_with_no_comments_has_no_part_for_them() {
    let mut plain = sample();
    plain.comments.clear();
    let package = package(&plain);
    assert!(package.part("word/comments.xml").is_none());
    for (name, bytes) in package.files() {
        let has = String::from_utf8_lossy(&bytes).contains("comments");
        assert!(!has, "{name} does not name a part for comments");
    }
    // The text stays, and it has no mark of the comment that is not there.
    let document = parsed(&package, "word/document.xml");
    assert!(document.words().contains(" with a comment"));
    assert!(!document.has("w:commentRangeStart") && !document.has("w:commentReference"));

    let comments = part(&sample(), "word/comments.xml");
    assert_eq!(comments.all("w:comment").len(), 1);
    assert!(comments.words().contains("Is this right?"));
}

#[test]
fn a_file_has_only_the_parts_that_it_needs() {
    let names: Vec<String> = package(&scene(vec![body("text")]))
        .files()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        names,
        [
            "[Content_Types].xml",
            "_rels/.rels",
            "word/document.xml",
            "word/styles.xml",
            "word/settings.xml",
            "word/fontTable.xml",
            "word/_rels/document.xml.rels",
        ]
    );
}

fn paragraph_ids(scene: &SceneDoc) -> Vec<String> {
    let mut ids = Vec::new();
    for (name, bytes) in package(scene).files() {
        if name.ends_with(".xml") && name.starts_with("word/") {
            for paragraph in Xml::parse(&bytes).all("w:p") {
                ids.push(paragraph.attribute("w14:paraId").to_owned());
            }
        }
    }
    ids
}

#[test]
fn paragraph_identifiers_are_unique_and_in_the_range_of_word() {
    let mut scene = sample();
    let same = Paragraph {
        id: ParaId::new(0x7FFF_FFFF),
        ..Paragraph::text(Role::Body, "same")
    };
    let blocks = &mut scene.sections[0].blocks;
    blocks.extend(std::iter::repeat_n(Block::Paragraph(same), 3));
    blocks.extend(std::iter::repeat_n(body("equal text"), 500));
    let ids = paragraph_ids(&scene);
    assert!(ids.len() > 510);
    assert_eq!(
        ids.iter().collect::<BTreeSet<_>>().len(),
        ids.len(),
        "no two are equal"
    );
    for id in &ids {
        assert_eq!(id.len(), 8);
        let number = u32::from_str_radix(id, 16).unwrap();
        assert!((1..=2_147_483_647).contains(&number), "{id}");
    }
    assert_eq!(
        ids.iter().filter(|id| *id == "7FFFFFFF").count(),
        1,
        "the first one keeps it"
    );
}

#[test]
fn a_new_paragraph_does_not_change_the_identifiers_of_the_others() {
    let before = paragraph_ids(&scene(vec![body("one"), body("two"), body("three")]));
    let after = paragraph_ids(&scene(vec![
        body("one"),
        body("new"),
        body("two"),
        body("three"),
    ]));
    assert!(before.iter().all(|id| after.contains(id)));
}

#[test]
fn paragraph_identifiers_are_an_option() {
    let scene = sample();
    let Route::Scene(job) = route(WriteMode::NativeScene, Some(&scene), false) else {
        panic!("the native mode writes a scene");
    };
    let options = EmitOptions {
        paragraph_ids: false,
        ..EmitOptions::default()
    };
    let package = job.write(&options).unwrap();
    let document = parsed(&package, "word/document.xml");
    assert!(
        document
            .all("w:p")
            .iter()
            .all(|paragraph| paragraph.attributes.is_empty())
    );
}

#[test]
fn the_same_scene_gives_the_same_bytes() {
    assert_eq!(package(&sample()).files(), package(&sample()).files());
}

#[test]
fn settings_ask_for_the_layout_of_word_2013() {
    let settings = part(&SceneDoc::default(), "word/settings.xml");
    let mode = settings
        .all("w:compatSetting")
        .into_iter()
        .find(|setting| setting.attribute("w:name") == "compatibilityMode")
        .unwrap();
    assert_eq!(mode.val(), "15");
    assert_eq!(
        mode.attribute("w:uri"),
        "http://schemas.microsoft.com/office/word"
    );
    assert!(!settings.has("w:footnotePr"));
    let settings = part(&sample(), "word/settings.xml");
    assert!(settings.has("w:footnotePr") && settings.has("w:endnotePr"));
    assert!(settings.has("w:evenAndOddHeaders"));
}

#[test]
fn styles_are_based_on_each_other_as_in_word() {
    let styles = part(&SceneDoc::default(), "word/styles.xml");
    let style = |id: &str| {
        let all = styles.all("w:style").into_iter();
        all.clone()
            .find(|style| style.attribute("w:styleId") == id)
            .unwrap()
    };
    assert_eq!(style("Heading1").at("w:name").val(), "heading 1");
    assert_eq!(style("Heading1").at("w:basedOn").val(), "Normal");
    assert_eq!(style("Heading1").at("w:next").val(), "Normal");
    assert_eq!(style("Heading1").at("w:pPr/w:outlineLvl").val(), "0");
    assert!(style("Heading1").at("w:pPr").child("w:keepNext").is_some());
    assert_eq!(style("Normal").attribute("w:default"), "1");
    assert_eq!(
        styles
            .at("w:docDefaults/w:rPrDefault/w:rPr/w:rFonts")
            .attribute("w:ascii"),
        "Aptos"
    );
}

#[test]
fn a_font_plan_names_the_compatible_font_as_the_alternative() {
    for (plan, name, alternative) in [
        (FontPlan::calibri(), "Calibri", "Celeborn CF"),
        (FontPlan::calibri().compatifont(), "Celeborn CF", "Calibri"),
        (FontPlan::times(), "Times New Roman", "Tinos CF"),
    ] {
        let scene = SceneDoc::new(&plan);
        let styles = part(&scene, "word/styles.xml");
        let fonts = styles.at("w:docDefaults/w:rPrDefault/w:rPr/w:rFonts");
        for script in ["w:ascii", "w:hAnsi", "w:eastAsia", "w:cs"] {
            assert_eq!(fonts.attribute(script), name);
        }
        let table = part(&scene, "word/fontTable.xml");
        let font = table
            .children
            .iter()
            .find(|font| font.attribute("w:name") == name)
            .unwrap();
        assert_eq!(font.at("w:altName").val(), alternative);
    }
}

#[test]
fn a_style_that_word_cannot_use_does_not_reach_the_file() {
    let mut scene = SceneDoc::default();
    let mut add = |id: &str, parent: &str| {
        let mut style = Style::new(id, id, StyleKind::PARAGRAPH);
        style.based_on = Some(StyleId::new(parent));
        scene.styles.styles.push(style);
    };
    add("LoopA", "LoopB");
    add("LoopB", "LoopA");
    add("Alone", "Missing");
    add("OtherKind", "Hyperlink");
    add("LoopA", "Normal");
    let styles = part(&scene, "word/styles.xml");
    let of = |id: &str| -> Vec<&Xml> {
        let all = styles.all("w:style").into_iter();
        all.filter(|style| style.attribute("w:styleId") == id)
            .collect()
    };
    for id in ["LoopA", "LoopB", "Alone", "OtherKind"] {
        assert_eq!(of(id).len(), 1, "{id} is there one time");
        assert!(of(id)[0].child("w:basedOn").is_none(), "{id} has no parent");
    }
}

#[test]
fn a_part_larger_than_the_limit_is_an_error() {
    let scene = scene(vec![body(&"long ".repeat(1000))]);
    let Route::Scene(job) = route(WriteMode::NativeScene, Some(&scene), false) else {
        panic!("the native mode writes a scene");
    };
    let options = EmitOptions {
        max_part_bytes: 4_000,
        ..EmitOptions::default()
    };
    assert!(matches!(
        job.write(&options),
        Err(EmitError::PartTooLarge { .. })
    ));
}

#[test]
fn a_header_table_uses_the_width_of_its_section() {
    let mut input = scene(vec![]);
    input.sections[0].props.headers.default =
        Some(vec![Block::Table(table(vec![row(vec![cell("x")])], 1))]);
    let mut second = input.sections[0].clone();
    second.props.page = PageSize::LETTER.turned();
    input.sections.push(second);
    let doc = package(&input);
    for (index, section) in input.sections.iter().enumerate() {
        let header = parsed(&doc, &format!("word/header{}.xml", index + 1));
        assert_eq!(
            header.at("w:tbl/w:tblPr/w:tblW").attribute("w:w"),
            section.props.text_width().to_string()
        );
    }
}

#[test]
fn limits_cover_the_theme_and_relationships() {
    let mut input = scene(vec![]);
    let options = EmitOptions {
        max_part_bytes: 32768,
        ..EmitOptions::default()
    };
    let write = |input: &SceneDoc| {
        let Route::Scene(job) = route(WriteMode::NativeScene, Some(input), false) else {
            unreachable!()
        };
        job.write(&options).map(|_| ())
    };
    let long = "x".repeat(options.max_part_bytes);
    input.theme = Some(ThemePart::new(format!(r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="{long}"/>"#)).unwrap());
    assert_eq!(
        write(&input),
        Err(EmitError::PartTooLarge {
            part: "word/theme/theme1.xml".into()
        })
    );
    input.theme = None;
    input.sections[0].blocks.push(paragraph(vec![Inline::Link {
        target: LinkTarget::Url(format!("https://example.org/{long}")),
        content: vec![Inline::text("x")],
    }]));
    assert_eq!(
        write(&input),
        Err(EmitError::PartTooLarge {
            part: "word/_rels/document.xml.rels".into()
        })
    );
}

#[test]
fn a_missing_column_width_cannot_collapse_the_text() {
    let mut doc = scene(vec![]);
    let props = &mut doc.sections[0].props;
    props.columns.layout = ColumnLayout::Equal {
        count: u16::MAX,
        gap: Twips::MIN,
    };
    assert_eq!(props.text_width().get(), 9360 / 45);
    props.columns.layout = ColumnLayout::Widths(vec![Column {
        width: Twips::MIN,
        gap: Twips::MIN,
    }]);
    assert!(props.text_width().get() > 0);
    assert_ne!(document(&doc).all("w:col")[0].attribute("w:w"), "0");
}

#[test]
fn cleaned_style_ids_stay_unique() {
    let mut input = scene(vec![]);
    input
        .styles
        .styles
        .push(Style::new("Nor\0mal", "bad", StyleKind::PARAGRAPH));
    let styles = part(&input, "word/styles.xml");
    let ids = styles
        .all("w:style")
        .iter()
        .map(|s| s.attribute("w:styleId"))
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), ids.iter().collect::<BTreeSet<_>>().len());
}

#[test]
fn the_manifest_obeys_the_xml_size_limit() {
    let mut doc = SceneDoc::default();
    doc.styles.styles.clear();
    for index in 0..6 {
        let mut section = Section::default();
        section.blocks.push(body("a"));
        for set in [&mut section.props.headers, &mut section.props.footers] {
            set.default = Some(vec![body(&format!("d{index}"))]);
            set.first = Some(vec![body(&format!("f{index}"))]);
            set.even = Some(vec![body(&format!("e{index}"))]);
        }
        doc.sections.push(section);
    }
    let Route::Scene(job) = route(WriteMode::NativeScene, Some(&doc), false) else {
        unreachable!()
    };
    let files = job.write(&EmitOptions::default()).unwrap().files();
    let limit = files[0].1.len() - 1;
    assert!(
        files[1..].iter().all(|(_, data)| data.len() <= limit),
        "{:?}",
        files
            .iter()
            .map(|(k, data)| (k, data.len()))
            .max_by_key(|(_, n)| *n)
    );
    let options = EmitOptions {
        max_part_bytes: limit,
        ..EmitOptions::default()
    };
    assert_eq!(
        job.write(&options).map(|_| ()),
        Err(EmitError::PartTooLarge {
            part: "[Content_Types].xml".into()
        })
    );
}
