//! Writes a display page as text. The part before the links has the form of
//! `case::page_text`.

use std::fmt::{Result, Write};

use weavon_tex::{Area, DisplayItem, DisplayPage, Graphic, Scaled, Target};

fn items(text: &mut String, page: &DisplayPage) -> Result {
    let mut line = None;
    for item in &page.items {
        let start = match item {
            DisplayItem::Text(run) => {
                Some((run.font.name.to_string(), run.font.size, run.baseline))
            }
            DisplayItem::Graphic(Graphic::Character { size, at, .. }) => {
                Some(("unicode".to_owned(), *size, at.y))
            }
            DisplayItem::Special { .. } | DisplayItem::Graphic(Graphic::Rule { .. }) => None,
            DisplayItem::Graphic(_) => continue,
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
            Target::Uri(address) => ("uri", address),
            Target::Destination(name) => ("to", name),
        };
        write!(text, "link {kind} {target:?}")?;
        for Area { at, width, height } in &link.areas {
            write!(text, " {},{},{},{}", at.y.0, at.x.0, width.0, height.0)?;
        }
        writeln!(text)?;
    }
    for destination in &page.destinations {
        let at = destination.at;
        writeln!(
            text,
            "destination {:?} {},{}",
            destination.name, at.y.0, at.x.0
        )?;
    }
    Ok(())
}

pub(crate) fn display_text(page: &DisplayPage) -> String {
    let mut text = format!("page {:?} mag {}\n", page.counts, page.magnification);
    let _ = items(&mut text, page).and_then(|()| links(&mut text, page));
    text
}
