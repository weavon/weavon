use std::fmt::{Result, Write};

use weavon_tex::{Area, DisplayItem, DisplayPage, Document, Graphic, Scaled, Target};

fn write_items(text: &mut String, items: &[DisplayItem]) -> Result {
    let mut line = None;
    for item in items {
        let start = match item {
            DisplayItem::Text(run) => {
                Some((run.font.name.to_string(), run.font.size, run.baseline))
            }
            DisplayItem::Graphic(Graphic::Character { size, at, .. }) => {
                Some(("unicode".to_owned(), *size, at.y))
            }
            DisplayItem::Graphic(
                Graphic::Ink(_) | Graphic::Clip { .. } | Graphic::Drawing(_) | Graphic::Shading(_),
            ) => continue,
            _ => None,
        };
        let continues = start.is_some() && start == line;
        if line.is_some() && !continues {
            writeln!(text)?;
        }
        if let (Some((name, Scaled(size), Scaled(y))), false) = (&start, continues) {
            write!(text, "{y} {name} {size}:")?;
        }
        line = start;
        match item {
            DisplayItem::Text(run) => {
                for glyph in &run.glyphs {
                    write!(text, " {}@{}", glyph.code, glyph.x.0)?;
                }
            }
            DisplayItem::Graphic(Graphic::Character { character, at, .. }) => {
                write!(text, " {:x}@{}", u32::from(*character), at.x.0)?;
            }
            DisplayItem::Graphic(Graphic::Rule { at, width, height }) => {
                let (x, y, width, height) = (at.x.0, at.y.0, width.0, height.0);
                writeln!(text, "{y} rule {x} {width} {height}")?;
            }
            DisplayItem::Special { at, text: special } => {
                writeln!(text, "{} special {} {special}", at.y.0, at.x.0)?;
            }
            DisplayItem::Graphic(Graphic::Save) => writeln!(text, "save")?,
            DisplayItem::Graphic(Graphic::Restore) => writeln!(text, "restore")?,
            DisplayItem::Graphic(Graphic::Transform(matrix)) => {
                writeln!(text, "transform {:?}", matrix.values)?;
            }
            DisplayItem::Literal { at, text: literal } => {
                writeln!(text, "{} literal {} {literal}", at.y.0, at.x.0)?;
            }
            DisplayItem::Image {
                image,
                at,
                width,
                height,
            } => {
                let (x, y, width, height) = (at.x.0, at.y.0, width.0, height.0);
                let (path, page) = (&image.path, image.page);
                writeln!(text, "{y} image {x} {width} {height} {path} {page}")?;
            }
            DisplayItem::Form { form, at } => {
                writeln!(text, "{} form {} {{", at.y.0, at.x.0)?;
                write_items(text, &form.items)?;
                writeln!(text, "}}")?;
            }
            DisplayItem::Graphic(_) => {}
        }
    }
    if line.is_some() {
        writeln!(text)?;
    }
    Ok(())
}

fn links(text: &mut String, page: &DisplayPage) -> Result {
    if let Some(paper) = page.paper {
        writeln!(text, "paper {} {}", paper.width.0, paper.height.0)?;
    }
    for link in &page.links {
        let (kind, target) = match &link.target {
            Target::Uri(address) => ("uri", format!("{address:?}")),
            Target::Destination(place) => ("to", format!("{place:?}")),
            other => ("other", format!("{other:?}")),
        };
        write!(text, "link {kind} {target}")?;
        for Area { at, width, height } in &link.areas {
            write!(text, " {},{},{},{}", at.y.0, at.x.0, width.0, height.0)?;
        }
        writeln!(text)?;
    }
    for destination in &page.destinations {
        let at = destination.at;
        writeln!(
            text,
            "destination {:?} {},{} {:?}",
            destination.name, at.y.0, at.x.0, destination.view
        )?;
    }
    for annotation in &page.annotations {
        let Area { at, width, height } = annotation.area;
        let entries = &annotation.entries;
        writeln!(
            text,
            "annotation {},{},{},{} {entries:?}",
            at.y.0, at.x.0, width.0, height.0
        )?;
    }
    Ok(())
}

pub(crate) fn display_text(page: &DisplayPage) -> String {
    let mut text = format!("page {:?} mag {}\n", page.counts, page.magnification);
    let _ = write_items(&mut text, &page.items).and_then(|()| links(&mut text, page));
    text
}

/// The outlines and the information of a document in the PDF mode.
#[allow(
    dead_code,
    reason = "the test of the display pages uses only the pages"
)]
pub(crate) fn document_text(document: &Document) -> String {
    let mut text = String::new();
    for outline in &document.outlines {
        let (level, title, target) = (outline.level, &outline.title, &outline.target);
        let _ = writeln!(text, "outline {level} {title:?} {target:?}");
    }
    if !document.info.is_empty() {
        let _ = writeln!(text, "info {:?}", document.info);
    }
    text
}
