//! Runs one case of `tests/cases` and prints its result.
//!
//! ```text
//! cargo run -p weavon-tex --example case -- FOLDER NAME
//! ```
//!
//! The result has the form that `tools/oracle.py` records from `etex`.

use std::path::{Path, PathBuf};

use weavon_core::{Host, NativeHost, PureHost, Timestamp};
use weavon_tex::{Command, Config, Encoding, Engine, Event, GroupKind, Halt};

struct FolderHost(PathBuf);

impl Host for FolderHost {
    fn read_regular_file(
        &mut self,
        path: &str,
        max_bytes: Option<usize>,
    ) -> std::io::Result<Vec<u8>> {
        let path = self.0.join(path);
        NativeHost.read_regular_file(&path.to_string_lossy(), max_bytes)
    }

    fn current_time(&mut self) -> Timestamp {
        PureHost::default().current_time()
    }
}

/// Returns `true` for a group that is not on the page. `etex` deletes each
/// formula, because it finds no math fonts.
fn is_off_page(kind: GroupKind) -> bool {
    use GroupKind::*;
    matches!(kind, HBox | VBox | VTop | MathShift)
}

/// Runs the engine to the end. Then it runs each `\write` of the page, as the
/// page builder of `etex` does at `\end`. Returns the number of problems
/// before the end.
fn run_page(engine: &mut Engine) -> Result<usize, Halt> {
    let mut page = Vec::new();
    let mut depth = 0;
    while let Some(event) = engine.next_event()? {
        match event {
            Event::Begin(kind) if is_off_page(kind) => depth += 1,
            Event::End(kind) if is_off_page(kind) => depth -= 1,
            Event::Command(command @ Command::Write, text) if depth == 0 => {
                page.push((command, text));
            }
            _ => {}
        }
    }
    page.into_iter()
        .try_for_each(|(command, text)| engine.run_deferred(command, text))?;
    let problems = engine.diagnostics().len();
    engine.finish()?;
    Ok(problems)
}

pub(crate) fn result_of(folder: &Path, name: &str) -> Result<String, Halt> {
    let text = std::fs::read(folder.join(format!("{name}.tex"))).unwrap_or_default();
    let mut host = FolderHost(folder.to_owned());
    let config = Config {
        encoding: Encoding::Bytes,
        ..Config::default()
    };
    let mut engine = Engine::new(&mut host, config)?;
    engine.start_job(name, &text)?;
    let problems = run_page(&mut engine)?;
    let mut result = String::new();
    for message in engine.messages() {
        for line in message.split('\n').filter(|line| line.starts_with(">>")) {
            result.push_str(line);
            result.push('\n');
        }
    }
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
    Ok(result)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [folder, name] = &arguments[..] else {
        return Err("usage: case FOLDER NAME".into());
    };
    print!("{}", result_of(Path::new(folder), name)?);
    Ok(())
}
