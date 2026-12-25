//! Runs one case of `tests/cases` and prints its result.
//!
//! ```text
//! cargo run -p weavon-tex --example case -- FOLDER NAME
//! ```
//!
//! The result has the form that `tools/oracle.py` records from `etex`. When the
//! folder has a file `NAME.ini`, a format of this file comes first.

use std::fmt::Write;
use std::path::{Path, PathBuf};

use weavon_core::{Host, NativeHost, PureHost, Timestamp};
use weavon_tex::{Config, Encoding, Engine, FormatError, Graphic, Halt, Item, Page};

struct FolderHost(PathBuf);

impl Host for FolderHost {
    fn read_regular_file(
        &mut self,
        path: &str,
        max_bytes: Option<usize>,
    ) -> std::io::Result<Vec<u8>> {
        let mut path = self.0.join(path);
        // The cases of the PDF mode use the fonts of the other cases.
        if path.extension() == Some("tfm".as_ref()) {
            path = self
                .0
                .with_file_name("cases")
                .join(path.file_name().unwrap_or_default());
        }
        NativeHost.read_regular_file(&path.to_string_lossy(), max_bytes)
    }

    fn current_time(&mut self) -> Timestamp {
        PureHost::default().current_time()
    }
}

pub(crate) fn page_text(engine: &Engine, page: &Page) -> String {
    let mut text = format!("page {:?} mag {}\n", page.counts, page.magnification);
    let mut line = None;
    for item in page.items() {
        let start = match item {
            Item::Glyph { font, at, .. } => Some((i32::from(*font), at.y)),
            Item::Graphic(Graphic::Character { size, at, .. }) => Some((-size.0, at.y)),
            Item::Graphic(Graphic::Rule { .. }) | Item::Special { .. } => None,
            _ => continue,
        };
        if start.is_none() || start != line {
            if line.is_some() {
                text.push('\n');
            }
            line = start;
        } else {
            text.push(' ');
        }
        let result = match item {
            Item::Glyph { font, code, at } => {
                let info = engine.font_info(*font);
                match info {
                    Some(info) if text.ends_with('\n') => {
                        write!(text, "{} {} {}: ", at.y.0, info.name, info.size.0)
                    }
                    _ => Ok(()),
                }
                .and_then(|()| write!(text, "{code}@{}", at.x.0))
            }
            Item::Graphic(Graphic::Character {
                character,
                size,
                at,
            }) => match text.ends_with('\n') {
                true => write!(text, "{} unicode {}: ", at.y.0, size.0),
                false => Ok(()),
            }
            .and_then(|()| write!(text, "{:x}@{}", u32::from(*character), at.x.0)),
            Item::Graphic(Graphic::Rule { at, width, height }) => {
                writeln!(text, "{} rule {} {} {}", at.y.0, at.x.0, width.0, height.0)
            }
            Item::Special { at, text: special } => {
                writeln!(text, "{} special {} {special}", at.y.0, at.x.0)
            }
            _ => Ok(()),
        };
        if result.is_err() {
            break;
        }
    }
    if line.is_some() {
        text.push('\n');
    }
    text
}

fn said_text(message: &str) -> String {
    let is_box = message.contains("> \\box");
    message
        .split('\n')
        .filter(|line| line.starts_with(">>") || (is_box && !line.is_empty()))
        .fold(String::new(), |text, line| text + line + "\n")
}

fn config() -> Config {
    Config {
        encoding: Encoding::Bytes,
        ..Config::default()
    }
}

fn page_texts(engine: &mut Engine) -> Result<String, Halt> {
    let mut pages = String::new();
    while let Some(page) = engine.next_page()? {
        pages.push_str(&page_text(engine, &page));
    }
    Ok(pages)
}

pub(crate) fn result_of(folder: &Path, name: &str) -> Result<String, FormatError> {
    result_with(folder, name, page_texts)
}

/// Runs a case with a function that writes its pages.
pub(crate) fn result_with(
    folder: &Path,
    name: &str,
    pages: impl Fn(&mut Engine) -> Result<String, Halt>,
) -> Result<String, FormatError> {
    let mut host = FolderHost(folder.to_owned());
    let mut engine = Engine::new(&mut host, config())?;
    let Ok(text) = std::fs::read(folder.join(format!("{name}.ini"))) else {
        return run(&mut engine, folder, name, pages);
    };
    engine.start_job(name, &text)?;
    engine.run_text()?;
    let format = engine.save_format()?;
    let mut host = FolderHost(folder.to_owned());
    let mut engine = Engine::load_format(&mut host, config(), &format)?;
    run(&mut engine, folder, name, pages)
}

fn run(
    engine: &mut Engine,
    folder: &Path,
    name: &str,
    pages: impl Fn(&mut Engine) -> Result<String, Halt>,
) -> Result<String, FormatError> {
    let text = std::fs::read(folder.join(format!("{name}.tex"))).unwrap_or_default();
    engine.start_job(name, &text)?;
    let pages = pages(engine)?;
    let problems = engine.diagnostics().len();
    engine.finish()?;
    let mut result: String = engine
        .messages()
        .iter()
        .map(|text| said_text(text))
        .collect();
    // `etex` counts the lines of `\scantokens`, and the engine gives the line
    // of the file.
    let has_lines = !String::from_utf8_lossy(&text).contains("\\scantokens");
    for (index, diagnostic) in engine.diagnostics().iter().enumerate() {
        let line = match diagnostic.line {
            _ if !has_lines => String::new(),
            _ if index >= problems => " end".to_owned(),
            line => format!(" {line}"),
        };
        result.push_str(&format!("!{line}: {}\n", diagnostic.problem.text()));
    }
    Ok(result + &pages)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [folder, name] = &arguments[..] else {
        return Err("usage: case FOLDER NAME".into());
    };
    print!("{}", result_of(Path::new(folder), name)?);
    Ok(())
}
