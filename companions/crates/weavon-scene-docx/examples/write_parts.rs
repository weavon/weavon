//! Writes a DOCX file or its parts. Use a path that ends in .docx for one file.
//!
//! `write_parts <folder>` writes a small report. `write_parts <folder> <like>` reads
//! the parts of a reference file from the folder `<like>`, for example from an
//! unpacked DOCX file, and gives the report its look.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use weavon_scene_docx::units::HeadingLevel;
use weavon_scene_docx::{
    Block, Cell, EmitOptions, Grid, Inline, LikeSource, ListDef, ListRef, NumberFormat, Paragraph,
    Role, Route, Row, SceneDoc, Section, StoryPart, StyleProfile, Table, WriteMode, route,
};

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args_os().skip(1).map(PathBuf::from);
    let folder = arguments.next().ok_or("give a path for the output")?;
    let mut scene = report();
    if let Some(like) = arguments.next() {
        let profile = read_like(&like)?;
        for loss in &profile.losses {
            eprintln!("{loss}");
        }
        profile.apply(&mut scene);
    }
    let Route::Scene(job) = route(WriteMode::NativeScene, Some(&scene), false) else {
        return Err("the native mode writes a scene".into());
    };
    let package = job.write(&EmitOptions::default())?;
    if folder
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("docx"))
    {
        fs::write(folder, package.to_docx()?)?;
        return Ok(());
    }
    for (name, bytes) in package.files() {
        let path = folder.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, bytes)?;
    }
    Ok(())
}

/// Each relationship of a part, with its target. The files of Word have the
/// attributes in a different order from one program to the next.
fn relationships(file: &Path) -> BTreeMap<String, String> {
    let xml = fs::read_to_string(file).unwrap_or_default();
    let value = |tag: &str, name: &str| {
        let (_, rest) = tag.split_once(&format!(" {name}=\""))?;
        Some(rest.split_once('"')?.0.to_owned())
    };
    let tags = xml
        .split("<Relationship ")
        .skip(1)
        .map(|tag| format!(" {tag}"));
    tags.filter_map(|tag| Some((value(&tag, "Id")?, value(&tag, "Target")?)))
        .collect()
}

fn read_like(folder: &Path) -> Result<StyleProfile, Box<dyn Error>> {
    let word = folder.join("word");
    let read = |name: &str| fs::read_to_string(word.join(name));
    let (styles, document) = (read("styles.xml")?, read("document.xml")?);
    let (theme, numbering, settings) = (
        read("theme/theme1.xml").ok(),
        read("numbering.xml").ok(),
        read("settings.xml").ok(),
    );
    let mut headers = Vec::new();
    for (id, target) in relationships(&word.join("_rels/document.xml.rels")) {
        if target.starts_with("header") || target.starts_with("footer") {
            let rels = word.join(format!("_rels/{target}.rels"));
            let images: Vec<(String, Vec<u8>)> = relationships(&rels)
                .into_iter()
                .filter_map(|(id, target)| Some((id, fs::read(word.join(target)).ok()?)))
                .collect();
            headers.push((id, read(&target)?, images));
        }
    }
    let headers = headers.iter().map(|(id, xml, images)| StoryPart {
        relationship: id,
        xml,
        images: images
            .iter()
            .map(|(id, bytes)| (id.as_str(), bytes.as_slice()))
            .collect(),
    });
    let source = LikeSource {
        styles: &styles,
        document: &document,
        theme: theme.as_deref(),
        numbering: numbering.as_deref(),
        settings: settings.as_deref(),
        headers: headers.collect(),
    };
    Ok(StyleProfile::read(&source)?)
}

fn report() -> SceneDoc {
    let mut scene = SceneDoc::default();
    let bullets = scene.add_list(ListDef::bullets());
    let numbers = scene.add_list(ListDef::numbered(NumberFormat::Decimal, "", "."));
    let paragraph = |role, text: &str| Block::Paragraph(Paragraph::text(role, text));
    let heading = |level, text| paragraph(Role::Heading(HeadingLevel::new(level)), text);
    let item = |list, text| {
        Block::Paragraph(Paragraph {
            list: Some(ListRef {
                list,
                level: weavon_scene_docx::units::ListLevel::MIN,
            }),
            ..Paragraph::text(Role::ListItem, text)
        })
    };
    let row = |header, cells: [&str; 2]| Row {
        header,
        cells: cells
            .map(|text| Cell::new(vec![paragraph(Role::TableText, text)]))
            .into(),
        ..Row::default()
    };
    let table = Table {
        grid: Grid::Equal(2),
        rows: vec![
            row(true, ["River", "Length"]),
            row(false, ["Rhine", "1,230 km"]),
            row(false, ["Elbe", "1,094 km"]),
        ],
        ..Table::default()
    };
    scene.sections = vec![Section {
        blocks: vec![
            paragraph(Role::Title, "Two rivers"),
            heading(1, "The rivers"),
            Block::Paragraph(Paragraph {
                content: vec![
                    Inline::text("The Rhine starts in the Alps and goes to the North Sea. "),
                    Inline::formatted(
                        "The Elbe",
                        weavon_scene_docx::RunProps {
                            bold: Some(true),
                            ..Default::default()
                        },
                    ),
                    Inline::text(" starts in the Giant Mountains."),
                ],
                ..Paragraph::default()
            }),
            heading(2, "Their length"),
            Block::Table(table),
            paragraph(Role::Caption, "Table 1. The length of each river"),
            heading(2, "Their cities"),
            item(bullets, "Cologne"),
            item(bullets, "Hamburg"),
            item(numbers, "First the source."),
            item(numbers, "Then the mouth."),
        ],
        ..Section::default()
    }];
    scene
}
