//! Runs TeX files and prints the messages, the problems and the cost.
//!
//! ```text
//! cargo run -p weavon-tex --example tex -- [--texmf DIR] [--pages OUT] [--quiet]
//!     [--display OUT] [--svg OUT] [--written DIR] [--load FORMAT] [--dump FORMAT] FILE...
//! ```
//!
//! Each file continues with the macros of the file before it, so a format can
//! come first. `--texmf` finds the files of `\input` by name, or by name and
//! folder, in a directory tree. `--pages` writes the positions of each page in
//! the form of `tools/dvi.py`. `--display` writes the display pages in a
//! similar form, with their links. `--svg` writes the first page as SVG, or
//! each page when the sign `%` in the name takes the number of the page. With
//! `--display` or `--svg`, the option `--pages` gets no pages. `--written` puts
//! the files of `\write` in a directory, so a second run can read them.
//! `--dump` saves the state after the last file, and `--load` starts with a
//! saved state. `SOURCE_DATE_EPOCH` gives the time of the run, in seconds.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use weavon_core::{Host, NativeHost, Timestamp};
use weavon_tex::{Config, Encoding, Engine};

#[allow(dead_code, reason = "this example uses only the text of a page")]
#[path = "case.rs"]
mod case;
#[path = "support/display.rs"]
mod display;
#[path = "support/svg.rs"]
mod svg;

/// The width and the height of US letter paper in points.
const US_LETTER: (f64, f64) = (614.295, 794.97);

struct TreeHost {
    native: NativeHost,
    files: HashMap<String, PathBuf>,
}

impl TreeHost {
    fn index(&mut self, folder: &Path) -> io::Result<()> {
        for entry in std::fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                self.index(&path)?;
            } else if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                let in_folder = Path::new(folder.file_name().unwrap_or_default()).join(name);
                let in_folder = in_folder.to_string_lossy().into_owned();
                for name in [name.to_owned(), in_folder] {
                    self.files.entry(name).or_insert_with(|| path.clone());
                }
            }
        }
        Ok(())
    }
}

impl Host for TreeHost {
    fn read_regular_file(&mut self, path: &str, max_bytes: Option<usize>) -> io::Result<Vec<u8>> {
        let own = self.native.read_regular_file(path, max_bytes);
        match self.files.get(path) {
            Some(found) if own.is_err() => self
                .native
                .read_regular_file(&found.to_string_lossy(), max_bytes),
            _ => own,
        }
    }

    fn current_time(&mut self) -> Timestamp {
        let fixed = std::env::var("SOURCE_DATE_EPOCH");
        match fixed.ok().and_then(|text| text.parse().ok()) {
            Some(unix_seconds) => Timestamp {
                unix_seconds,
                ..Timestamp::default()
            },
            None => self.native.current_time(),
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut host = TreeHost {
        native: NativeHost,
        files: HashMap::new(),
    };
    let mut quiet = false;
    let (mut page_file, mut dump_file, mut format_file) = (None, None, None);
    let (mut display_file, mut svg_file, mut written_folder) = (None, None, None);
    let mut files = Vec::new();
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--texmf" => host.index(Path::new(&arguments.next().unwrap_or_default()))?,
            "--pages" => page_file = arguments.next(),
            "--display" => display_file = arguments.next(),
            "--svg" => svg_file = arguments.next(),
            "--written" => written_folder = arguments.next(),
            "--dump" => dump_file = arguments.next(),
            "--load" => format_file = arguments.next(),
            "--quiet" => quiet = true,
            _ => files.push(argument),
        }
    }
    let config = Config {
        encoding: Encoding::Bytes,
        ..Config::default()
    };
    let mut engine = match format_file {
        Some(file) => {
            let format = std::fs::read(&file)?;
            let start = std::time::Instant::now();
            let engine = Engine::load_format(&mut host, config, &format)?;
            eprintln!(
                "{file}: {} steps, {:?}, {} bytes, {} live bytes",
                engine.steps(),
                start.elapsed(),
                format.len(),
                engine.live_bytes(),
            );
            engine
        }
        None => Engine::new(&mut host, config)?,
    };
    let (mut messages, mut problems) = (0, 0);
    let (mut pages, mut display_pages) = (String::new(), String::new());
    for file in files {
        let text = std::fs::read(&file)?;
        let stem = Path::new(&file)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let start = std::time::Instant::now();
        let steps = engine.steps();
        engine.start_job(&stem, &text)?;
        let result = loop {
            if display_file.is_some() || svg_file.is_some() {
                let mut svg_pages = Vec::new();
                let result = engine.display_pages().try_for_each(|page| {
                    let page = page?;
                    display_pages.push_str(&display::display_text(&page));
                    svg_pages.push(svg::page_svg(&page, US_LETTER.0, US_LETTER.1));
                    Ok(())
                });
                display_pages.push_str(&display::document_text(engine.document()));
                if let Some(name) = &svg_file {
                    let count = if name.contains('%') {
                        svg_pages.len()
                    } else {
                        1
                    };
                    for (index, page) in svg_pages.iter().enumerate().take(count) {
                        std::fs::write(name.replace('%', &(index + 1).to_string()), page)?;
                    }
                }
                break result.and_then(|()| engine.finish());
            }
            match engine.next_page() {
                Ok(Some(page)) => pages.push_str(&case::page_text(&engine, &page)),
                Ok(None) => break engine.finish(),
                Err(halt) => break Err(halt),
            }
        };
        if !quiet {
            for message in &engine.messages()[messages..] {
                println!("{message}");
            }
        }
        for diagnostic in &engine.diagnostics()[problems..] {
            eprintln!("{diagnostic}");
        }
        messages = engine.messages().len();
        problems = engine.diagnostics().len();
        eprintln!(
            "{file}: {} steps, {:?}, nesting {}, {} live bytes, {}",
            engine.steps() - steps,
            start.elapsed(),
            engine.deepest_nesting(),
            engine.live_bytes(),
            match result {
                Ok(()) => "complete".to_owned(),
                Err(halt) => halt.to_string(),
            }
        );
    }
    if let Some(file) = dump_file {
        let start = std::time::Instant::now();
        let format = engine.save_format()?;
        eprintln!("{file}: {:?}, {} bytes", start.elapsed(), format.len());
        std::fs::write(file, format)?;
    }
    if let Some(folder) = written_folder {
        for (name, content) in engine.written() {
            if let Some(name) = Path::new(name).file_name() {
                std::fs::write(Path::new(&folder).join(name), content)?;
            }
        }
    }
    if let Some(file) = display_file {
        std::fs::write(file, display_pages)?;
    }
    if let Some(file) = page_file {
        std::fs::write(file, pages)?;
    }
    Ok(())
}
