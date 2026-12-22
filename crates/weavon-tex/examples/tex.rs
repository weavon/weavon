//! Runs TeX files and prints the messages, the problems and the cost.
//!
//! ```text
//! cargo run -p weavon-tex --example tex -- [--texmf DIR] [--pages OUT] [--quiet] FILE...
//! ```
//!
//! Each file continues with the macros of the file before it, so a format can
//! come first. `--texmf` finds the files of `\input` by name in a directory
//! tree, as the file search of a TeX installation does. `--pages` writes the
//! positions of each page in the form of `tools/dvi.py`.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use weavon_core::{Host, NativeHost, Timestamp};
use weavon_tex::{Config, Encoding, Engine, Limits};

#[allow(dead_code, reason = "this example uses only the text of a page")]
#[path = "case.rs"]
mod case;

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
                self.files.entry(name.to_owned()).or_insert(path);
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
        self.native.current_time()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut host = TreeHost {
        native: NativeHost,
        files: HashMap::new(),
    };
    let mut quiet = false;
    let mut page_file = None;
    let mut files = Vec::new();
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--texmf" => host.index(Path::new(&arguments.next().unwrap_or_default()))?,
            "--pages" => page_file = arguments.next(),
            "--quiet" => quiet = true,
            _ => files.push(argument),
        }
    }
    let config = Config {
        encoding: Encoding::Bytes,
        limits: Limits {
            steps: 2_000_000_000,
            ..Limits::default()
        },
        ..Config::default()
    };
    let mut engine = Engine::new(&mut host, config)?;
    let (mut messages, mut problems) = (0, 0);
    let mut pages = String::new();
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
    if let Some(file) = page_file {
        std::fs::write(file, pages)?;
    }
    Ok(())
}
